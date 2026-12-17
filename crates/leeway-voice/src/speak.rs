//! Speaking: replies said out loud in talking mode, a sentence at a time, on the default speaker.
//!
//! The window hands [`say`] a reply's text as it streams in. Each finished sentence is cut off, cleaned of what reads
//! badly out loud (Markdown marks, links, tables and code blocks), and queued. A thread of its own turns each one into
//! sound with Kokoro and plays it, so the first sentence plays while the rest of the reply is still coming. [`hush`]
//! drops what is queued and stops the sound at once, and the rest of that reply isn't said. While anything plays, and
//! for a moment after, [`speaking`] says so. What the speaker played is kept for listening ([`played`]), which takes
//! it out of what the microphone hears, so the person can talk over a reply.
//!
//! [`chime`] plays a short, soft, low tone when a spoken turn is heard to its end and goes to the model. Listening
//! hears it like a reply (taken out by the echo canceller, too short to count as the person), so it is never a turn.
//!
//! Kokoro and the speaker are opened on the first sentence and let go ten minutes after the last, or when voice is
//! turned off. A speaker stream the system ends (its rate changed when the microphone opened on the same headset, or
//! the device went away) is opened again for the next sound, and what was waiting to play on it is dropped, so a
//! reply never waits on a speaker that no longer plays.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::{speaks, Prefs};

/// How long after the last sound listening still hears silence, for the room's echo and the speaker's delay.
const TAIL: Duration = Duration::from_millis(400);
/// Kokoro and the speaker are let go this long after the last sentence.
const IDLE: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
struct Queue {
    /// Sentences waiting to be said, with the voice and the model folder to say them with.
    sentences: VecDeque<(String, String, PathBuf)>,
    /// Sound waiting to be played as it is (a recording of what the person said), at 16 kHz.
    clips: VecDeque<Vec<f32>>,
    /// The reply being read: its id, and how many bytes of its text have been cut into sentences.
    reply: Option<(String, usize)>,
    /// The reply last hushed, which isn't said any further.
    hushed: Option<String>,
    /// A sentence is being turned into sound.
    making: bool,
    /// Play the tone for a turn sent, before anything else.
    chime: bool,
    /// The speaking thread is running.
    worker: bool,
    /// Let go of Kokoro and the speaker now.
    unload: bool,
}

fn queue() -> &'static (Mutex<Queue>, Condvar) {
    static Q: OnceLock<(Mutex<Queue>, Condvar)> = OnceLock::new();
    Q.get_or_init(Default::default)
}

fn with<R>(f: impl FnOnce(&mut Queue) -> R) -> R {
    let mut q = queue().0.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut q)
}

/// Sound waiting to play, mono at the speaker's rate.
fn sound() -> &'static Mutex<VecDeque<f32>> {
    static S: OnceLock<Mutex<VecDeque<f32>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// What the speaker played and listening hasn't taken yet: mono samples, and their rate.
fn played_sound() -> &'static Mutex<(VecDeque<f32>, u32)> {
    static P: OnceLock<Mutex<(VecDeque<f32>, u32)>> = OnceLock::new();
    P.get_or_init(Default::default)
}

/// Note what the speaker just played, at `rate`; the last two seconds are kept.
pub(crate) fn note_played(samples: impl IntoIterator<Item = f32>, rate: u32) {
    let mut p = played_sound().lock().unwrap_or_else(|p| p.into_inner());
    if p.1 != rate {
        p.0.clear();
        p.1 = rate;
    }
    p.0.extend(samples);
    let most = rate as usize * 2;
    if p.0.len() > most {
        let extra = p.0.len() - most;
        p.0.drain(..extra);
    }
}

/// What the speaker played since the last call, and its rate.
pub(crate) fn played() -> (Vec<f32>, u32) {
    let mut p = played_sound().lock().unwrap_or_else(|p| p.into_inner());
    let rate = p.1;
    (p.0.drain(..).collect(), rate)
}

/// How many times speaking was hushed.
pub(crate) fn hushes() -> u64 {
    HUSHES.load(Ordering::SeqCst)
}

/// For the test microphone, which plays a reply itself: note that sound is playing.
pub(crate) fn pretend_playing(playing: bool) {
    if playing {
        LAST_SOUND.store(now_ms().max(1), Ordering::SeqCst);
    }
}

/// Counts hushes: a sentence made before the last one is dropped.
static HUSHES: AtomicU64 = AtomicU64::new(0);
/// The system ended the speaker's stream: it is opened again before the next sound.
static SPEAKER_LOST: AtomicBool = AtomicBool::new(false);
/// When the speaker last played sound, in milliseconds since [`epoch`].
static LAST_SOUND: AtomicU64 = AtomicU64::new(0);

fn epoch() -> Instant {
    static E: OnceLock<Instant> = OnceLock::new();
    *E.get_or_init(Instant::now)
}

fn now_ms() -> u64 {
    epoch().elapsed().as_millis() as u64
}

/// Say the finished sentences of the reply `id` whose text so far is `text`; with `done`, the rest of it too. Called
/// again as the reply grows, it says only what is new. Refused while the voice model isn't on disk.
pub fn say(models: &Path, prefs: &Prefs, id: &str, text: &str, done: bool) -> Result<(), String> {
    if !prefs.enabled {
        return Err("Voice is off".into());
    }
    if !speaks(models, prefs) {
        return Err("The voice for spoken replies hasn't finished downloading".into());
    }
    let dir = models.join(cutlass_voice::catalog::FOLDER);
    let voice = prefs.voice.clone();
    let start = with(|q| {
        if q.hushed.as_deref() == Some(id) {
            return false;
        }
        if q.reply.as_ref().is_none_or(|(r, _)| r != id) {
            q.reply = Some((id.to_string(), 0));
        }
        let Some((_, at)) = q.reply.as_mut() else { return false };
        // The finished reply can differ from what streamed; what was said stays said.
        if *at > text.len() || !text.is_char_boundary(*at) {
            return false;
        }
        let (sentences, used) = cut(&text[*at..], done);
        *at += used;
        q.sentences.extend(sentences.into_iter().map(|s| (s, voice.clone(), dir.clone())));
        q.unload = false;
        !std::mem::replace(&mut q.worker, true)
    });
    queue().1.notify_all();
    if start {
        let spawned = std::thread::Builder::new().name("leeway-voice-speak".into()).spawn(work);
        if let Err(e) = spawned {
            with(|q| q.worker = false);
            return Err(format!("Couldn't start speaking: {e}"));
        }
    }
    Ok(())
}

/// Play `sound` (16 kHz mono, as listening records it) in place of anything being said or played.
pub fn play(sound: Vec<f32>) -> Result<(), String> {
    hush();
    let start = with(|q| {
        q.clips.push_back(sound);
        q.unload = false;
        !std::mem::replace(&mut q.worker, true)
    });
    queue().1.notify_all();
    if start {
        let spawned = std::thread::Builder::new().name("leeway-voice-speak".into()).spawn(work);
        if let Err(e) = spawned {
            with(|q| q.worker = false);
            return Err(format!("Couldn't start playing: {e}"));
        }
    }
    Ok(())
}

/// Play a short, soft, low tone: a spoken turn was heard to its end and goes to the model. It doesn't stop what is
/// being said.
pub fn chime() {
    let start = with(|q| {
        q.chime = true;
        q.unload = false;
        !std::mem::replace(&mut q.worker, true)
    });
    queue().1.notify_all();
    if start && std::thread::Builder::new().name("leeway-voice-speak".into()).spawn(work).is_err() {
        with(|q| q.worker = false);
    }
}

/// How the tone for a turn sent sounds: a sine this high, this long and this loud (Kokoro's speech peaks near
/// 0.5), faded in and out so it doesn't click.
const CHIME_HZ: f32 = 440.0;
const CHIME_SECS: f32 = 0.09;
const CHIME_LOUD: f32 = 0.05;
const CHIME_FADE_SECS: f32 = 0.02;

/// The tone for a turn sent, at 16 kHz.
fn tone() -> Vec<f32> {
    let rate = crate::engine::RATE as f32;
    let n = (rate * CHIME_SECS) as usize;
    let fade = (rate * CHIME_FADE_SECS) as usize;
    (0..n)
        .map(|i| {
            let edge = i.min(n - 1 - i);
            let gain = if edge < fade { 0.5 - 0.5 * (std::f32::consts::PI * edge as f32 / fade as f32).cos() } else { 1.0 };
            CHIME_LOUD * gain * (std::f32::consts::TAU * CHIME_HZ * i as f32 / rate).sin()
        })
        .collect()
}

/// Stop speaking: what is queued is dropped, the sound stops, and the rest of the reply isn't said.
pub fn hush() {
    HUSHES.fetch_add(1, Ordering::SeqCst);
    with(|q| {
        q.sentences.clear();
        q.clips.clear();
        if let Some((id, _)) = q.reply.take() {
            q.hushed = Some(id);
        }
    });
    sound().lock().unwrap_or_else(|p| p.into_inner()).clear();
}

/// Whether a reply is being said, or was a moment ago.
pub fn speaking() -> bool {
    with(|q| q.making || !q.sentences.is_empty() || !q.clips.is_empty()) || playing()
}

/// Whether the speaker is playing a reply, or was a moment ago.
pub fn playing() -> bool {
    if !sound().lock().unwrap_or_else(|p| p.into_inner()).is_empty() {
        return true;
    }
    let last = LAST_SOUND.load(Ordering::SeqCst);
    last > 0 && now_ms().saturating_sub(last) < TAIL.as_millis() as u64
}

/// Stop speaking and let go of Kokoro and the speaker.
pub fn unload() {
    hush();
    with(|q| q.unload = true);
    queue().1.notify_all();
}

// ---- The speaking thread ---------------------------------------------------------------------------------------

fn work() {
    let mut speaker: Option<cutlass_voice::Speaker> = None;
    let mut out: Option<Speaker> = None;
    loop {
        let next = {
            let (lock, ready) = queue();
            let mut q = lock.lock().unwrap_or_else(|p| p.into_inner());
            let since = Instant::now();
            loop {
                if q.unload {
                    q.unload = false;
                    q.worker = false;
                    return;
                }
                if std::mem::take(&mut q.chime) {
                    q.making = true;
                    break Next::Chime;
                }
                if let Some(clip) = q.clips.pop_front() {
                    q.making = true;
                    break Next::Clip(clip);
                }
                if let Some(next) = q.sentences.pop_front() {
                    q.making = true;
                    break Next::Sentence(next);
                }
                let left = IDLE.saturating_sub(since.elapsed());
                if left.is_zero() {
                    q.worker = false;
                    return;
                }
                q = ready.wait_timeout(q, left).unwrap_or_else(|p| p.into_inner()).0;
            }
        };
        let hushes = HUSHES.load(Ordering::SeqCst);
        match next {
            Next::Sentence((sentence, voice, dir)) => {
                if let Err(e) = say_one(&mut speaker, &mut out, &sentence, &voice, &dir, hushes) {
                    eprintln!("voice: couldn't say a sentence: {e}");
                }
            }
            Next::Clip(clip) => {
                if let Err(e) = play_one(&mut out, &clip, hushes) {
                    eprintln!("voice: couldn't play a recording: {e}");
                }
            }
            Next::Chime => {
                if let Err(e) = play_one(&mut out, &tone(), hushes) {
                    eprintln!("voice: couldn't play the tone for a turn sent: {e}");
                }
            }
        }
        with(|q| q.making = false);
    }
}

/// What the speaking thread does next.
enum Next {
    Sentence((String, String, PathBuf)),
    Clip(Vec<f32>),
    Chime,
}

/// The speaker, opened (again, if the system ended its stream).
fn open_speaker(out: &mut Option<Speaker>) -> Result<(), String> {
    if SPEAKER_LOST.swap(false, Ordering::SeqCst) {
        *out = None;
    }
    if out.is_none() {
        *out = Some(Speaker::open()?);
    }
    Ok(())
}

fn play_one(out: &mut Option<Speaker>, clip: &[f32], hushes: u64) -> Result<(), String> {
    open_speaker(out)?;
    let Some(out) = out.as_ref() else { return Ok(()) };
    let samples = resample(clip, crate::engine::RATE as u32, out.rate);
    if HUSHES.load(Ordering::SeqCst) == hushes {
        sound().lock().unwrap_or_else(|p| p.into_inner()).extend(samples);
    }
    Ok(())
}

fn say_one(
    speaker: &mut Option<cutlass_voice::Speaker>,
    out: &mut Option<Speaker>,
    sentence: &str,
    voice: &str,
    dir: &Path,
    hushes: u64,
) -> Result<(), String> {
    if speaker.is_none() {
        *speaker = Some(cutlass_voice::Speaker::load(dir).map_err(|e| format!("the voice model didn't load: {e}"))?);
    }
    open_speaker(out)?;
    let (Some(speaker), Some(out)) = (speaker.as_mut(), out.as_ref()) else { return Ok(()) };
    let hushed = || HUSHES.load(Ordering::SeqCst) != hushes;
    let samples = match speaker.say(sentence, voice, 1.0, &hushed, &|_| {}) {
        Ok(s) => s,
        Err(cutlass_voice::VoiceError::Cancelled | cutlass_voice::VoiceError::Empty) => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    let samples = resample(&samples, cutlass_voice::RATE, out.rate);
    if !hushed() {
        sound().lock().unwrap_or_else(|p| p.into_inner()).extend(samples);
    }
    Ok(())
}

/// `input` at `from` Hz, at `to` Hz.
fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let step = from as f64 / to as f64;
    let n = (input.len() as u64 * to as u64 / from as u64) as usize;
    (0..n)
        .map(|k| {
            let at = k as f64 * step;
            let i = (at as usize).min(input.len() - 1);
            let f = (at - i as f64) as f32;
            let a = input[i];
            let b = input.get(i + 1).copied().unwrap_or(a);
            a * (1.0 - f) + b * f
        })
        .collect()
}

// ---- Sound out -------------------------------------------------------------------------------------------------

/// The default speaker, playing [`sound`].
struct Speaker {
    rate: u32,
    _keep: Box<dyn std::any::Any>,
}

impl Speaker {
    fn open() -> Result<Speaker, String> {
        if let Some(path) = std::env::var_os("LEEWAY_VOICE_TEST_SPEAKER") {
            return Ok(Speaker { rate: cutlass_voice::RATE, _keep: Box::new(write_file(PathBuf::from(path))?) });
        }
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        use cpal::{FromSample, SampleFormat, SizedSample};

        let device = cpal::default_host().default_output_device().ok_or("There's no speaker")?;
        let supported = device.default_output_config().map_err(|e| format!("Couldn't open the speaker: {e}"))?;
        let config: cpal::StreamConfig = supported.config();
        let on_error = |e: cpal::Error| {
            if crate::listen::fault_of(e.kind()) == crate::listen::Fault::Glitch {
                return;
            }
            eprintln!("voice: the speaker stopped: {e}");
            // Nothing plays what is waiting any more; the next sound opens the speaker again.
            SPEAKER_LOST.store(true, Ordering::SeqCst);
            sound().lock().unwrap_or_else(|p| p.into_inner()).clear();
        };
        fn build<T>(
            device: &cpal::Device,
            config: cpal::StreamConfig,
            on_error: impl FnMut(cpal::Error) + Send + 'static,
        ) -> Result<cpal::Stream, cpal::Error>
        where
            T: SizedSample + FromSample<f32>,
        {
            let channels = (config.channels as usize).max(1);
            let rate = config.sample_rate;
            device.build_output_stream(
                config,
                move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                    let mut s = sound().lock().unwrap_or_else(|p| p.into_inner());
                    let had = !s.is_empty();
                    let frames = data.len() / channels;
                    let mono: Vec<f32> = (0..frames).map(|_| s.pop_front().unwrap_or(0.0)).collect();
                    drop(s);
                    for (frame, x) in data.chunks_mut(channels).zip(&mono) {
                        for v in frame {
                            *v = T::from_sample_(*x);
                        }
                    }
                    note_played(mono, rate);
                    if had {
                        LAST_SOUND.store(now_ms().max(1), Ordering::SeqCst);
                    }
                },
                on_error,
                None,
            )
        }
        let stream = match supported.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, config, on_error),
            SampleFormat::I16 => build::<i16>(&device, config, on_error),
            SampleFormat::U16 => build::<u16>(&device, config, on_error),
            SampleFormat::I32 => build::<i32>(&device, config, on_error),
            SampleFormat::F64 => build::<f64>(&device, config, on_error),
            SampleFormat::I8 => build::<i8>(&device, config, on_error),
            SampleFormat::U8 => build::<u8>(&device, config, on_error),
            other => return Err(format!("The speaker takes {other} samples, which voice can't play")),
        }
        .map_err(|e| format!("Couldn't open the speaker: {e}"))?;
        stream.play().map_err(|e| format!("Couldn't start the speaker: {e}"))?;
        Ok(Speaker { rate: config.sample_rate, _keep: Box::new(stream) })
    }
}

/// Plays [`sound`] into `path` as raw 24 kHz mono f32 samples, in real time, until the returned flag is dropped.
fn write_file(path: PathBuf) -> Result<crate::listen::StopOnDrop, String> {
    use std::io::Write;
    let mut file = std::fs::File::create(&path).map_err(|e| format!("Couldn't make {}: {e}", path.display()))?;
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let halt = stop.clone();
    std::thread::spawn(move || {
        let chunk = cutlass_voice::RATE as usize / 50;
        while !halt.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(20));
            let taken: Vec<f32> = {
                let mut s = sound().lock().unwrap_or_else(|p| p.into_inner());
                let n = chunk.min(s.len());
                s.drain(..n).collect()
            };
            if !taken.is_empty() {
                LAST_SOUND.store(now_ms().max(1), Ordering::SeqCst);
                let bytes: Vec<u8> = taken.iter().flat_map(|x| x.to_le_bytes()).collect();
                let _ = file.write_all(&bytes);
            }
            let mut heard = taken;
            heard.resize(chunk, 0.0);
            note_played(heard, cutlass_voice::RATE);
        }
    });
    Ok(crate::listen::StopOnDrop(stop))
}

// ---- Sentences -------------------------------------------------------------------------------------------------

/// The finished sentences at the start of `text`, cleaned for saying, and how many bytes of `text` they took. A
/// sentence ends at `.`, `!` or `?` before a space, or at the end of a line; code blocks are skipped whole. With
/// `done` the rest counts as finished too.
fn cut(text: &str, done: bool) -> (Vec<String>, usize) {
    let b = text.as_bytes();
    let mut out = vec![];
    let push = |out: &mut Vec<String>, s: &str| {
        let c = clean(s);
        if !c.is_empty() {
            out.push(c);
        }
    };
    let mut start = 0;
    let mut i = 0;
    while i < b.len() {
        let line_start = i == 0 || b[i - 1] == b'\n';
        if line_start && text[i..].trim_start_matches([' ', '\t']).starts_with("```") {
            push(&mut out, &text[start..i]);
            match fence_end(text, i) {
                Some(end) => {
                    i = end;
                    start = end;
                    continue;
                }
                None => return (out, if done { b.len() } else { i }),
            }
        }
        match b[i] {
            b'\n' => {
                push(&mut out, &text[start..i]);
                start = i + 1;
            }
            b'.' | b'!' | b'?' if matches!(b.get(i + 1), Some(b' ' | b'\t' | b'\n')) && !list_number(&text[start..i]) => {
                push(&mut out, &text[start..=i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if done {
        push(&mut out, &text[start..]);
        (out, b.len())
    } else {
        (out, start)
    }
}

/// Where the code block opening at `from` ends: past its closing fence's line. None while it hasn't closed.
fn fence_end(text: &str, from: usize) -> Option<usize> {
    let first = from + text[from..].find('\n')? + 1;
    let mut at = first;
    while at < text.len() {
        let end = text[at..].find('\n').map(|n| at + n + 1);
        let line = &text[at..end.unwrap_or(text.len())];
        if line.trim_start().starts_with("```") {
            return Some(end.unwrap_or(text.len()));
        }
        at = end?;
    }
    None
}

/// Whether `s` is only a numbered list's number ("1" in "1. First").
fn list_number(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty() && t.len() <= 3 && t.bytes().all(|c| c.is_ascii_digit())
}

/// `s` as it should be said: no Markdown marks, links as their words, web addresses left out, tables and rules
/// dropped. Empty when nothing sayable is left.
fn clean(s: &str) -> String {
    let t = s.trim();
    if t.starts_with('|') || t.chars().all(|c| matches!(c, '-' | '=' | '*' | '_' | ' ')) {
        return String::new();
    }
    // Headings, quotes and list marks at the start.
    let mut t = t.trim_start_matches(['#', '>', ' ']);
    for mark in ["- ", "* ", "+ "] {
        if let Some(rest) = t.strip_prefix(mark) {
            t = rest;
        }
    }
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && digits <= 3 {
        if let Some(rest) = t[digits..].strip_prefix(". ").or_else(|| t[digits..].strip_prefix(") ")) {
            t = rest;
        }
    }
    // Links and pictures: [words](address) says the words, a picture nothing.
    let mut said = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find("](").map(|n| open + n) else { break };
        let Some(end) = rest[close..].find(')').map(|n| close + n) else { break };
        let picture = rest[..open].ends_with('!');
        said.push_str(&rest[..if picture { open - 1 } else { open }]);
        if !picture {
            said.push_str(&rest[open + 1..close]);
        }
        rest = &rest[end + 1..];
    }
    said.push_str(rest);
    let words: Vec<String> = said
        .split_whitespace()
        .filter(|w| !w.trim_start_matches(['(', '<', '`']).starts_with("http://") && !w.trim_start_matches(['(', '<', '`']).starts_with("https://"))
        .map(|w| w.chars().filter(|c| !matches!(c, '*' | '`' | '~' | '<' | '>')).map(|c| if c == '_' { ' ' } else { c }).collect())
        .collect();
    let line = words.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().any(char::is_alphanumeric) {
        line
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_are_cut_as_they_finish() {
        let (s, used) = cut("Sure. I'll look at the logs and", false);
        assert_eq!(s, ["Sure."]);
        assert_eq!(used, 5);
        let (s, used) = cut("I'll look at the logs and tell you.", false);
        assert!(s.is_empty(), "the end of the text may still grow");
        assert_eq!(used, 0);
        let (s, _) = cut("I'll look at the logs and tell you.", true);
        assert_eq!(s, ["I'll look at the logs and tell you."]);
        // Version numbers and numbered lists don't end sentences.
        let (s, _) = cut("It's in v0.1.6 now! Two steps:\n1. Open Settings.\n2. Pick a voice.\n", false);
        assert_eq!(s, ["It's in v0.1.6 now!", "Two steps:", "Open Settings.", "Pick a voice."]);
    }

    #[test]
    fn markdown_is_said_as_words() {
        assert_eq!(clean("## **Done**"), "Done");
        assert_eq!(clean("- The `leeway_voice` crate"), "The leeway voice crate");
        assert_eq!(clean("See [the plan](https://example.com/plan) or https://example.com."), "See the plan or");
        assert_eq!(clean("![chart](a.png) Sales went up."), "Sales went up.");
        assert_eq!(clean("| a | b |"), "");
        assert_eq!(clean("---"), "");
        assert_eq!(clean("> quoted *word*"), "quoted word");
    }

    #[test]
    fn code_blocks_are_skipped() {
        let text = "Run this:\n```sh\ncargo test\n```\nThat's all.\n";
        let (s, used) = cut(text, false);
        assert_eq!(s, ["Run this:", "That's all."]);
        assert_eq!(used, text.len());
        // An open block waits for its end, unless the reply is done.
        let (s, used) = cut("Run this:\n```sh\ncargo te", false);
        assert_eq!(s, ["Run this:"]);
        assert_eq!(used, 10);
        let (s, used) = cut("```sh\ncargo te", true);
        assert!(s.is_empty());
        assert_eq!(used, 14);
    }

    /// Says a reply with the real model into a file: `LEEWAY_VOICE_MODELS` is a model folder with Kokoro in it,
    /// `LEEWAY_VOICE_TEST_SPEAKER` the file to write (raw 24 kHz mono f32).
    #[test]
    #[ignore = "needs the voice model on disk"]
    fn says_a_reply() {
        let models = PathBuf::from(std::env::var("LEEWAY_VOICE_MODELS").unwrap());
        let prefs = Prefs { enabled: true, ..Prefs::default() };
        let t = Instant::now();
        let reply = "Sure. I'll look at the logs, then tell you what I find.\n```sh\ncargo test\n```\nThat's the plan.";
        for end in (10..reply.len()).step_by(7).chain([reply.len()]) {
            say(&models, &prefs, "r1", &reply[..end], end == reply.len()).unwrap();
            std::thread::sleep(Duration::from_millis(30));
        }
        let mut first = None;
        while speaking() {
            if first.is_none() && LAST_SOUND.load(Ordering::SeqCst) > 0 {
                first = Some(t.elapsed());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        eprintln!("first sound after {:?}, all said after {:?}", first, t.elapsed());
        assert!(first.is_some(), "something was said");
        unload();
    }

    #[test]
    fn the_tone_is_short_and_soft() {
        let t = tone();
        let secs = t.len() as f32 / crate::engine::RATE as f32;
        assert!(secs < 0.15, "{secs}");
        let peak = t.iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak <= CHIME_LOUD && peak > CHIME_LOUD * 0.9, "{peak}");
        // It fades in and out, so it doesn't click.
        assert!(t[0].abs() < 1e-4 && t[t.len() - 1].abs() < 1e-3);
    }

    #[test]
    fn resample_keeps_length() {
        let x: Vec<f32> = (0..24_000).map(|i| (i as f32 * 0.01).sin()).collect();
        assert_eq!(resample(&x, 24_000, 48_000).len(), 48_000);
        assert_eq!(resample(&x, 24_000, 44_100).len(), 44_100);
        assert_eq!(resample(&x, 24_000, 24_000), x);
    }
}
