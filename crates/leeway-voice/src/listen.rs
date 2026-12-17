//! Listening: the microphone, voice activity, live words and the end of each turn.
//!
//! [`start`] opens the default microphone and listens on a thread of its own. Sound is turned into 16 kHz mono and
//! goes through Silero in 32 ms windows. Speech starts an utterance (with the 300 ms before it, so the first word
//! isn't clipped); while it goes on, the transcription model writes it down again about every half second, so the
//! words show as they are said. A pause of 0.8 s, or 30 s of speech, ends the utterance: its words are kept and the
//! next one starts clean, so each run of the model stays short. Silence is never transcribed, and neither is an utterance with less
//! than a fifth of a second of speech in it (a cough, a knock, a click). What is written down loses its filler sounds
//! (um, uh, hmm), and an utterance with no word left counts as unheard ([`crate::words::tidy`]). [`stop`] closes the
//! microphone and writes down what is left; [`poll`] says what has been heard so far.
//!
//! One listen runs at a time, and it has one owner: the message box that started it, or the voice panel of one
//! window. A start by the same owner in the same mode carries on with the listen already running. Any other start
//! stops that listen and opens a new one with a new `id`, so its old owner sees the id change and lets go, and no
//! turn is ever read by two owners.
//!
//! In talking mode (`start` with `talk`) the words also come in turns. A turn is everything said from its first word
//! until the speaker is done, pauses and all. After 200 ms of quiet,
//! Smart Turn hears the last 8 s of it and says whether the speaker sounds finished. If so, and the quiet lasts the
//! wait from settings (2 s unless changed), the turn's words move to `sent` for the window to send like Enter; a word
//! inside the wait carries the same turn on. If Smart Turn hears an unfinished thought, the turn waits for more words,
//! but 3 s of quiet ends it anyway. A turn in which no word was heard is never sent. Stopping the microphone ends no
//! turn: its words stay for the message box. Dictation (without `talk`) has no turns and never sends: everything
//! heard stays for the message box.
//!
//! While a reply is being said out loud ([`crate::speak`]), talking mode takes what the speaker played out of what the
//! microphone hears (echo cancelling), so the person can talk over it. Speech that lasts a quarter of a second while
//! the reply plays stops the reply, and is heard like any other from its first word. The canceller needs about two
//! seconds of the first reply to learn the room; until then nothing said over a reply counts. Starting to speak while
//! a reply is still being made stops it too, once it has gone on long enough to be speech and not a noise. Dictation
//! hears the microphone as silence while a reply plays instead. Each turn heard to its end plays a short, soft tone
//! ([`crate::speak::chime`]), so the person knows it went.
//!
//! The microphone keeps listening through what the system reports along the way: a glitch (a dropped buffer while
//! the computer is busy making a reply's sound, or the system moving to another device) is ignored, and a stream the
//! system ends (the device's rate changed when the speaker opened, or the device went away) is opened again on the
//! default microphone. Only a microphone that can't be opened again ends the listen, with the reason.
//!
//! The models load on the first [`start`] and are dropped when voice is turned off or ten minutes after the last
//! listen. With `LEEWAY_VOICE_TEST_AUDIO` set to a file of raw 16 kHz mono f32 samples, that file is played in real
//! time in place of the microphone (for tests and screenshots). With `LEEWAY_VOICE_TEST_REPLY` set too, that file is
//! played as a spoken reply at the same time, and the test microphone hears it the way a room would carry it.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::echo::Echo;
use crate::engine::{Engine, RATE, WINDOW};
use crate::{hears, Prefs};

/// Silero's chance above which a window is speech, and below which (once speaking) it is a pause.
const SPEECH: f32 = 0.5;
const PAUSE: f32 = 0.35;
/// Sound kept from before speech starts.
const LEAD_IN: usize = RATE * 3 / 10;
/// Speech an utterance needs before it is written down: less is a noise (a click, a knock, a breath), and the
/// transcription model would make a word up for it.
const MIN_SPEECH: usize = RATE / 5;
/// A pause this long ends an utterance.
const END_PAUSE: Duration = Duration::from_millis(800);
/// The longest utterance the transcription model is given at once.
const LONGEST: usize = RATE * 30;
/// How often the words of an utterance in progress are written down again, at least.
const LIVE_EVERY: Duration = Duration::from_millis(500);
/// Quiet after speech before Smart Turn hears whether the turn is over.
const TURN_CHECK: usize = RATE / 5;
/// Smart Turn's chance above which the speaker is done.
const DONE: f32 = 0.5;
/// Quiet that ends a turn even when Smart Turn heard an unfinished thought.
const TURN_LONGEST_QUIET: usize = RATE * 3;
/// Sound of a turn kept for Smart Turn, which hears the last 8 s.
const TURN_KEPT: usize = RATE * crate::engine::TURN_SECONDS;
/// The models are dropped this long after the last listen.
const IDLE: Duration = Duration::from_secs(10 * 60);
/// While a reply is said: Silero's chance above which a window is the person, and how long they must go on to stop
/// the reply. Higher and longer than otherwise, so what echo is left over doesn't count.
const OVER_SPEECH: f32 = 0.8;
const OVER_LASTS: usize = RATE / 4;
/// While a reply is said, the most sound kept from before the person is heard over it, so their first words aren't lost.
const OVER_LEAD_IN: usize = RATE * 2;

#[derive(Default)]
struct Shared {
    /// The loaded models, and the settings they were loaded with.
    engine: Option<(Engine, Prefs)>,
    last_used: Option<Instant>,
    /// The listen in progress, or the last one.
    listen: Listen,
    stop: Arc<AtomicBool>,
    reaper: bool,
}

#[derive(Clone, Debug, Default)]
struct Listen {
    /// Counts listens, so the window can tell one from the next.
    id: u64,
    listening: bool,
    /// Talking mode: finished turns move to `sent`.
    talk: bool,
    /// Who started it (a message box, or a window's voice panel), so another can't read its turns.
    owner: String,
    /// The models are loading.
    loading: bool,
    /// Turns heard to their end, for the window to send, in order.
    sent: Vec<String>,
    /// Utterances of the turn in progress heard in full.
    done: Vec<String>,
    /// The utterance in progress, as last written down.
    partial: String,
    /// How loud the microphone is now, from 0 (quiet) to 1, for a level meter.
    level: f32,
    /// The sound of each turn in `sent`, at 16 kHz (its first minute), to play back.
    recorded: Vec<Vec<f32>>,
    error: Option<String>,
}

impl Listen {
    fn text(&self) -> String {
        let mut parts: Vec<&str> = self.done.iter().map(String::as_str).collect();
        if !self.partial.is_empty() {
            parts.push(&self.partial);
        }
        parts.join(" ")
    }
}

fn shared() -> &'static Mutex<Shared> {
    static S: OnceLock<Mutex<Shared>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn with<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    let mut s = shared().lock().unwrap_or_else(|p| p.into_inner());
    f(&mut s)
}

/// What a start does with the listen there is now.
#[derive(Debug, PartialEq)]
enum Start {
    /// None is running: open the microphone.
    Open,
    /// The same owner, in the same mode: carry on with it.
    Same,
    /// Another owner's, or another mode: stop it, and open the microphone once it has closed.
    TakeOver,
}

fn starting(listen: &Listen, talk: bool, owner: &str) -> Start {
    if !listen.listening {
        Start::Open
    } else if listen.talk == talk && listen.owner == owner {
        Start::Same
    } else {
        Start::TakeOver
    }
}

/// How long a start waits for the listen it takes over to close the microphone.
const TAKE_OVER: Duration = Duration::from_secs(5);

/// Start listening for `owner`: dictation, or with `talk` talking mode. A listen of the same owner and mode already
/// running carries on; any other is stopped first (see the module's notes). Refused while voice is off or its models
/// aren't all in.
pub fn start(models: &Path, prefs: &Prefs, talk: bool, owner: &str) -> Result<Value, String> {
    if !prefs.enabled {
        return Err("Voice is off".into());
    }
    if !hears(models, prefs) {
        return Err("The voice models haven't finished downloading".into());
    }
    let deadline = Instant::now() + TAKE_OVER;
    let (stop, id) = loop {
        let step = with(|s| match starting(&s.listen, talk, owner) {
            Start::Open => {
                let stop = Arc::new(AtomicBool::new(false));
                s.stop = stop.clone();
                s.listen = Listen { id: s.listen.id + 1, listening: true, talk, owner: owner.to_string(), ..Listen::default() };
                Some(Some((stop, s.listen.id)))
            }
            Start::Same => Some(None),
            Start::TakeOver => {
                s.stop.store(true, Ordering::SeqCst);
                None
            }
        });
        match step {
            Some(Some(opened)) => break opened,
            Some(None) => return Ok(poll()),
            None if Instant::now() >= deadline => return Err("The microphone is still closing. Try again in a moment.".into()),
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let models = models.to_path_buf();
    let prefs = prefs.clone();
    let spawned = std::thread::Builder::new().name("leeway-voice-listen".into()).spawn(move || {
        let result = run(&models, &prefs, &stop, id, talk);
        with(|s| {
            if s.listen.id == id {
                s.listen.listening = false;
                s.listen.loading = false;
                if let Err(e) = result {
                    s.listen.error = Some(e);
                }
            }
            s.last_used = Some(Instant::now());
        });
    });
    if let Err(e) = spawned {
        with(|s| s.listen.listening = false);
        return Err(format!("Couldn't start listening: {e}"));
    }
    reap();
    Ok(poll())
}

/// Stop listening: listen `id` when given (another that has taken the microphone over since goes on). What is left
/// is written down before [`poll`] says listening has stopped.
pub fn stop(id: Option<u64>) -> Value {
    with(|s| {
        if id.is_none_or(|id| id == s.listen.id) {
            s.stop.store(true, Ordering::SeqCst);
        }
    });
    poll()
}

/// What has been heard: `{id, owner, listening, talk, loading, sent, text, level, speaking, recorded, error}`. `sent` holds every finished turn of this listen,
/// `text` the turn in progress.
pub fn poll() -> Value {
    with(|s| {
        let l = &s.listen;
        let recorded: Vec<Value> =
            l.recorded.iter().map(|r| json!({"secs": r.len() as f32 / RATE as f32, "peaks": peaks(r, PEAKS)})).collect();
        json!({
            "id": l.id, "owner": l.owner, "listening": l.listening, "talk": l.talk, "loading": l.loading, "sent": l.sent, "text": l.text(),
            "level": l.level, "speaking": crate::speak::speaking(), "recorded": recorded, "error": l.error,
        })
    })
}

/// The sound of turn `index` of the last listen (as in `sent`), at 16 kHz.
pub fn recording(index: usize) -> Option<Vec<f32>> {
    with(|s| s.listen.recorded.get(index).cloned())
}

/// How many bars a turn's recording is drawn with.
const PEAKS: usize = 40;
/// The longest part of a turn kept to play back.
const RECORDED: usize = RATE * 60;

/// The loudest sample in each of `n` even parts of `sound`, from 0 to 1 (on the same scale as the level meter).
fn peaks(sound: &[f32], n: usize) -> Vec<f32> {
    if sound.is_empty() {
        return vec![0.0; n];
    }
    (0..n)
        .map(|i| {
            let part = &sound[i * sound.len() / n..((i + 1) * sound.len() / n).max(i * sound.len() / n + 1).min(sound.len())];
            loudness(part)
        })
        .collect()
}

/// Stop listening and drop the models.
pub fn unload() {
    with(|s| {
        s.stop.store(true, Ordering::SeqCst);
        s.engine = None;
    });
}

/// Settings changed: off, or other models or another place to run them, drops what is loaded.
pub fn settings_changed(prefs: &Prefs) {
    let stale = with(|s| s.engine.as_ref().is_some_and(|(_, p)| !p.enabled || !same_models(p, prefs)));
    if !prefs.enabled || stale {
        unload();
    }
    if !prefs.enabled {
        crate::speak::unload();
    }
}

/// Add `window` to a turn's recording, up to its first minute.
fn keep_recording(recording: &mut Vec<f32>, window: &[f32]) {
    let room = RECORDED.saturating_sub(recording.len());
    recording.extend_from_slice(&window[..room.min(window.len())]);
}

/// How loud `window` is, from 0 to 1: its RMS on a log scale, about -60 dB to -10 dB.
fn loudness(window: &[f32]) -> f32 {
    if window.is_empty() {
        return 0.0;
    }
    let rms = (window.iter().map(|x| x * x).sum::<f32>() / window.len() as f32).sqrt();
    let db = 20.0 * rms.max(1e-6).log10();
    ((db + 60.0) / 50.0).clamp(0.0, 1.0)
}

fn same_models(a: &Prefs, b: &Prefs) -> bool {
    a.run_on == b.run_on && a.voice_activity == b.voice_activity && a.transcription == b.transcription && a.end_of_turn == b.end_of_turn
}

/// Drops the models once they have gone unused for [`IDLE`].
fn reap() {
    if with(|s| std::mem::replace(&mut s.reaper, true)) {
        return;
    }
    let _ = std::thread::Builder::new().name("leeway-voice-idle".into()).spawn(|| loop {
        std::thread::sleep(Duration::from_secs(30));
        let done = with(|s| {
            let idle = !s.listen.listening && s.last_used.is_none_or(|t| t.elapsed() >= IDLE);
            if idle {
                s.engine = None;
            }
            if s.engine.is_none() && !s.listen.listening {
                s.reaper = false;
                return true;
            }
            false
        });
        if done {
            return;
        }
    });
}

// ---- The listening thread --------------------------------------------------------------------------------------

fn run(models: &Path, prefs: &Prefs, stop: &AtomicBool, id: u64, talk: bool) -> Result<(), String> {
    let set = |f: &dyn Fn(&mut Listen)| {
        with(|s| {
            if s.listen.id == id {
                f(&mut s.listen)
            }
        })
    };
    // The sound starts first, so nothing said while the models load is lost.
    let (tx, rx) = channel::<Vec<f32>>();
    // Sound played before now isn't in what the microphone will hear.
    crate::speak::played();
    let mut source = Source::open(tx)?;
    let mut engine = match with(|s| s.engine.take()) {
        Some((e, p)) if same_models(&p, prefs) => e,
        _ => {
            set(&|l| l.loading = true);
            let e = Engine::load(models, prefs)?;
            set(&|l| l.loading = false);
            e
        }
    };
    let wait = talk.then(|| RATE * prefs.wait_secs.clamp(1, 3) as usize);
    let result = hear(&mut engine, &rx, &mut source, stop, wait, &set);
    drop(source);
    if prefs.enabled {
        with(|s| s.engine = Some((engine, prefs.clone())));
    }
    result
}

fn hear(
    engine: &mut Engine,
    rx: &Receiver<Vec<f32>>,
    source: &mut Source,
    stop: &AtomicBool,
    wait: Option<usize>,
    set: &dyn Fn(&dyn Fn(&mut Listen)),
) -> Result<(), String> {
    engine.vad.reset();
    let mut ear = Ear::new(source, wait.is_some());
    let mut pending: Vec<f32> = vec![];
    let mut lead: VecDeque<f32> = VecDeque::with_capacity(OVER_LEAD_IN + WINDOW);
    let mut utterance: Vec<f32> = vec![];
    let mut speaking = false;
    // How much of the utterance in progress Silero heard as speech.
    let mut voiced = 0usize;
    let mut quiet = Duration::ZERO;
    let mut written_at = 0usize;
    let mut last_write = Instant::now();
    let mut ended = false;
    let window_time = Duration::from_secs_f64(WINDOW as f64 / RATE as f64);
    // The turn: its sound so far (the last part of it), the quiet since its last speech, and Smart Turn's verdict.
    let mut turn: Vec<f32> = vec![];
    // The turn's sound from its start, to play back.
    let mut recording: Vec<f32> = vec![];
    let mut in_turn = false;
    let mut quiet_samples = 0usize;
    let mut heard: Option<bool> = None;
    // While a reply is said: how long the person has been heard over it, sure and maybe.
    let mut over = 0usize;
    let mut maybe = 0usize;
    // When the microphone was last opened again, and why it stopped for good.
    let mut reopened: VecDeque<Instant> = VecDeque::new();
    let mut failed: Option<String> = None;

    // An utterance with too little speech in it is a noise, and isn't written down.
    let finish = |engine: &mut Engine, utterance: &mut Vec<f32>, voiced: usize| -> Result<(), String> {
        let text = if voiced >= MIN_SPEECH { crate::words::tidy(&engine.asr.text(utterance)?) } else { String::new() };
        utterance.clear();
        set(&|l| {
            l.partial.clear();
            if !text.is_empty() {
                l.done.push(text.clone());
            }
        });
        Ok(())
    };

    while !ended {
        let stopping = stop.load(Ordering::SeqCst);
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(chunk) => pending.extend(ear.hear(&chunk)),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => ended = true,
        }
        if stopping {
            // Take in what is already on its way, then finish.
            while let Ok(chunk) = rx.try_recv() {
                pending.extend(ear.hear(&chunk));
            }
            ended = true;
        }
        let mut used = 0;
        while pending.len() - used >= WINDOW {
            let window = &pending[used..used + WINDOW];
            used += WINDOW;
            let level = loudness(window);
            set(&|l| l.level = level);
            let mut p = engine.vad.speech(window)?;
            // While a reply plays, only the person going on over it counts as speech; then the reply stops, and what
            // they said from the start is heard. Until the echo canceller has learnt the room, nothing counts.
            let mut keep = LEAD_IN;
            // Heard going on over a reply: that much speech is already in the lead-in.
            let mut already = 0;
            if !speaking && crate::speak::playing() {
                maybe = if p >= PAUSE { maybe + WINDOW } else { 0 };
                over = if p >= OVER_SPEECH && ear.learnt() { over + WINDOW } else { 0 };
                if over >= OVER_LASTS {
                    crate::speak::hush();
                    keep = LEAD_IN + maybe;
                    already = over;
                    over = 0;
                    maybe = 0;
                } else {
                    keep = OVER_LEAD_IN;
                    p = 0.0;
                }
            } else {
                over = 0;
                maybe = 0;
            }
            if !speaking {
                lead.extend(window);
                while lead.len() > keep {
                    lead.pop_front();
                }
                if p >= SPEECH {
                    speaking = true;
                    voiced = already.max(WINDOW);
                    quiet = Duration::ZERO;
                    utterance = lead.drain(..).collect();
                    written_at = 0;
                    if in_turn {
                        turn.extend_from_slice(window);
                        keep_recording(&mut recording, window);
                    } else if wait.is_some() {
                        in_turn = true;
                        turn = utterance.clone();
                        recording = utterance.clone();
                    }
                } else if in_turn {
                    turn.extend_from_slice(window);
                    keep_recording(&mut recording, window);
                }
            } else {
                utterance.extend_from_slice(window);
                if p >= SPEECH {
                    voiced += WINDOW;
                    // Speaking again stops a reply about to be said, once it is clearly speech and not a noise.
                    if voiced >= MIN_SPEECH && voiced < MIN_SPEECH + WINDOW && wait.is_some() && crate::speak::speaking() {
                        crate::speak::hush();
                    }
                }
                if in_turn {
                    turn.extend_from_slice(window);
                    keep_recording(&mut recording, window);
                }
                quiet = if p < PAUSE { quiet + window_time } else { Duration::ZERO };
                if quiet >= END_PAUSE || utterance.len() >= LONGEST {
                    finish(engine, &mut utterance, voiced)?;
                    speaking = false;
                    engine.vad.reset();
                }
            }
            let Some(wait) = wait.filter(|_| in_turn) else {
                continue;
            };
            if turn.len() > 2 * TURN_KEPT {
                turn.drain(..turn.len() - TURN_KEPT);
            }
            if p >= SPEECH {
                quiet_samples = 0;
                heard = None;
            } else if p < PAUSE {
                quiet_samples += WINDOW;
            }
            if heard.is_none() && quiet_samples >= TURN_CHECK {
                heard = Some(engine.turn.done(&turn)? >= DONE);
            }
            let over = match heard {
                Some(true) => quiet_samples >= TURN_CHECK + wait,
                _ => quiet_samples >= TURN_LONGEST_QUIET.max(TURN_CHECK + wait),
            };
            if over {
                if speaking {
                    finish(engine, &mut utterance, voiced)?;
                    speaking = false;
                    engine.vad.reset();
                }
                // The quiet that ended the turn isn't played back, but for a moment of it.
                let tail = quiet_samples.saturating_sub(RATE / 4).min(recording.len());
                recording.truncate(recording.len() - tail);
                let sound = std::mem::take(&mut recording);
                let went = std::cell::Cell::new(false);
                set(&|l| {
                    let words = l.done.join(" ");
                    l.done.clear();
                    l.partial.clear();
                    if !words.is_empty() {
                        l.sent.push(words);
                        l.recorded.push(sound.clone());
                        went.set(true);
                    }
                });
                // A short, soft tone: the turn is over and goes to the model.
                if went.get() {
                    crate::speak::chime();
                }
                in_turn = false;
                turn.clear();
                quiet_samples = 0;
                heard = None;
            }
        }
        pending.drain(..used);
        if source.ended() {
            ended = true;
        }
        match source.fault() {
            None => {}
            Some((Fault::Lost, why)) if !ended => {
                // Opened again at most a few times a minute, so a device that keeps failing ends the listen.
                reopened.retain(|t| t.elapsed() < REOPEN_WINDOW);
                if reopened.len() >= REOPEN_MOST {
                    failed = Some(format!("The microphone stopped: {why}"));
                    ended = true;
                } else {
                    reopened.push_back(Instant::now());
                    eprintln!("voice: the microphone stopped ({why}), opening it again");
                    match source.reopen(rx) {
                        Ok(()) => ear.reopened(source),
                        Err(e) => {
                            failed = Some(format!("The microphone stopped: {why}. {e}"));
                            ended = true;
                        }
                    }
                }
            }
            Some((_, why)) => {
                failed = Some(format!("The microphone stopped: {why}"));
                ended = true;
            }
        }
        // The words so far, again, when there is more to hear and the last writing isn't still fresh.
        let since = last_write.elapsed();
        if speaking && !ended && voiced >= MIN_SPEECH && utterance.len() > written_at + RATE / 4 && since >= LIVE_EVERY {
            let started = Instant::now();
            let text = crate::words::tidy(&engine.asr.text(&utterance)?);
            written_at = utterance.len();
            // A long utterance takes longer to write down; wait at least as long before the next try.
            last_write = Instant::now() + started.elapsed().saturating_sub(LIVE_EVERY);
            // A cut mid-word (or a filler alone) can come back empty; the last words stay up until there are new ones.
            if !text.is_empty() {
                set(&|l| l.partial = text.clone());
            }
        }
    }
    if speaking {
        utterance.extend_from_slice(&pending);
        finish(engine, &mut utterance, voiced)?;
    }
    failed.map_or(Ok(()), Err)
}

/// Turns what the microphone gives into 16 kHz mono with the speaker's sound out of it.
struct Ear {
    resample: Resampler,
    channels: usize,
    /// Talking mode's echo cancelling, and the speaker's sound turned to 16 kHz (at the rate it comes in).
    echo: Option<(Echo, Option<(u32, Resampler)>)>,
}

impl Ear {
    fn new(source: &Source, cancel: bool) -> Ear {
        Ear { resample: Resampler::new(source.rate), channels: source.channels, echo: cancel.then(|| (Echo::take(), None)) }
    }

    /// Whether the speaker's sound is well out of what is heard: true without echo cancelling, where it is silenced.
    fn learnt(&self) -> bool {
        self.echo.as_ref().is_none_or(|(e, _)| e.learnt())
    }

    /// The microphone was opened again, maybe at another rate or with other channels.
    fn reopened(&mut self, source: &Source) {
        self.resample = Resampler::new(source.rate);
        self.channels = source.channels;
    }

    fn hear(&mut self, chunk: &[f32]) -> Vec<f32> {
        let Some((echo, far)) = self.echo.as_mut() else {
            // Dictation: silence in place of the speaker, so it isn't heard as the person.
            if crate::speak::speaking() {
                return self.resample.push(&vec![0.0; chunk.len()], self.channels);
            }
            return self.resample.push(chunk, self.channels);
        };
        let (played, rate) = crate::speak::played();
        if !played.is_empty() {
            if far.as_ref().is_none_or(|(r, _)| *r != rate) {
                *far = Some((rate, Resampler::new(rate)));
            }
            if let Some((_, r)) = far.as_mut() {
                echo.played(&r.push(&played, 1));
            }
        }
        echo.heard(&self.resample.push(chunk, self.channels))
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        if let Some((echo, _)) = self.echo.take() {
            echo.keep();
        }
    }
}

// ---- Sound in --------------------------------------------------------------------------------------------------

/// Where sound comes from: the default microphone, or a test file played in real time.
struct Source {
    rate: u32,
    channels: usize,
    _keep: Box<dyn std::any::Any>,
    ended: Arc<AtomicBool>,
    /// What the system last reported that stops the stream, and why.
    fault: Arc<Mutex<Option<(Fault, String)>>>,
    /// Where the microphone's sound goes, to open it again (none for a test file).
    tx: Option<Sender<Vec<f32>>>,
}

/// How many times the microphone is opened again within [`REOPEN_WINDOW`] before the listen ends.
const REOPEN_MOST: usize = 5;
const REOPEN_WINDOW: Duration = Duration::from_secs(60);
/// Tries at opening the microphone again, a little longer apart each time.
const REOPEN_TRIES: u64 = 4;

impl Source {
    fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    /// What stopped the stream since the last call, if anything did.
    fn fault(&self) -> Option<(Fault, String)> {
        self.fault.lock().unwrap_or_else(|p| p.into_inner()).take()
    }

    fn open(tx: Sender<Vec<f32>>) -> Result<Source, String> {
        let ended = Arc::new(AtomicBool::new(false));
        let fault = Arc::new(Mutex::new(None));
        if let Some(path) = std::env::var_os("LEEWAY_VOICE_TEST_AUDIO") {
            let keep = Box::new(play_file(PathBuf::from(path), tx, ended.clone())?);
            return Ok(Source { rate: RATE as u32, channels: 1, _keep: keep, ended, fault, tx: None });
        }
        let (rate, channels, stream) = mic(tx.clone(), fault.clone())?;
        Ok(Source { rate, channels, _keep: Box::new(stream), ended, fault, tx: Some(tx) })
    }

    /// Open the default microphone again, after the system ended its stream. Sound the old stream sent and nothing
    /// has taken yet is dropped, as it may be at the old rate.
    fn reopen(&mut self, rx: &Receiver<Vec<f32>>) -> Result<(), String> {
        let tx = self.tx.clone().ok_or("It can't be opened again")?;
        self._keep = Box::new(());
        while rx.try_recv().is_ok() {}
        let mut last = String::new();
        for attempt in 1..=REOPEN_TRIES {
            std::thread::sleep(Duration::from_millis(150 * attempt));
            self.fault();
            match mic(tx.clone(), self.fault.clone()) {
                Ok((rate, channels, stream)) => {
                    self.rate = rate;
                    self.channels = channels;
                    self._keep = Box::new(stream);
                    return Ok(());
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

/// What an error the system reports on a microphone or speaker stream means for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Fault {
    /// A moment of sound was dropped or moved (the computer was busy, the system changed device): the stream goes on.
    Glitch,
    /// The stream stopped, but the device can be opened again (its rate changed, it went away, it was busy).
    Lost,
    /// It can't be used (no permission, no audio system, a setting it doesn't take).
    Broken,
}

/// What a stream error of `kind` means (see [`Fault`]).
pub(crate) fn fault_of(kind: cpal::ErrorKind) -> Fault {
    use cpal::ErrorKind as K;
    match kind {
        K::Xrun | K::DeviceChanged | K::RealtimeDenied => Fault::Glitch,
        K::StreamInvalidated | K::DeviceNotAvailable | K::DeviceBusy | K::BackendError | K::ResourceExhausted => Fault::Lost,
        _ => Fault::Broken,
    }
}

/// Plays raw 16 kHz mono f32 samples from `path` in real time; the returned flag stops it when dropped. With
/// `LEEWAY_VOICE_TEST_REPLY`, that file plays as a spoken reply alongside, and is heard as a room would carry it.
fn play_file(path: PathBuf, tx: Sender<Vec<f32>>, ended: Arc<AtomicBool>) -> Result<StopOnDrop, String> {
    let read = |path: &Path| -> Result<Vec<f32>, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        Ok(bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
    };
    let samples = read(&path)?;
    let reply = match std::env::var_os("LEEWAY_VOICE_TEST_REPLY") {
        Some(p) => read(Path::new(&p))?,
        None => vec![],
    };
    let stop = Arc::new(AtomicBool::new(false));
    let halt = stop.clone();
    std::thread::spawn(move || {
        let start = Instant::now();
        let step = RATE / 50;
        // The room: the speaker heard 40 ms late at half strength, and a bounce 90 ms late.
        let (late, bounce) = (RATE / 25, RATE * 9 / 100);
        let mut room: Vec<f32> = vec![0.0; bounce];
        let hushes = crate::speak::hushes();
        for (i, chunk) in samples.chunks(step).enumerate() {
            let due = start + Duration::from_millis(20 * i as u64);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            let mut chunk = chunk.to_vec();
            if !reply.is_empty() {
                let playing = crate::speak::hushes() == hushes;
                let said: Vec<f32> = (0..chunk.len())
                    .map(|k| if playing { reply.get(i * step + k).copied().unwrap_or(0.0) } else { 0.0 })
                    .collect();
                crate::speak::note_played(said.iter().copied(), RATE as u32);
                crate::speak::pretend_playing(said.iter().any(|x| *x != 0.0));
                room.extend(&said);
                let n = room.len();
                for (k, v) in chunk.iter_mut().enumerate() {
                    let at = n - said.len() + k;
                    *v += 0.5 * room[at - late] + 0.2 * room[at - bounce];
                }
                room.drain(..n - bounce);
            }
            if halt.load(Ordering::SeqCst) || tx.send(chunk).is_err() {
                return;
            }
        }
        ended.store(true, Ordering::SeqCst);
    });
    Ok(StopOnDrop(stop))
}

pub(crate) struct StopOnDrop(pub(crate) Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Open the default microphone, sending its sound to `tx`: its rate, its channels and the stream. What the system
/// reports along the way goes in `fault`, unless it is only a glitch.
fn mic(tx: Sender<Vec<f32>>, fault: Arc<Mutex<Option<(Fault, String)>>>) -> Result<(u32, usize, cpal::Stream), String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, SampleFormat, SizedSample};

    let device = cpal::default_host().default_input_device().ok_or("There's no microphone")?;
    let supported = device.default_input_config().map_err(|e| format!("Couldn't open the microphone: {e}"))?;
    let config: cpal::StreamConfig = supported.config();
    let on_error = move |e: cpal::Error| {
        let kind = fault_of(e.kind());
        if kind == Fault::Glitch {
            return;
        }
        let mut f = fault.lock().unwrap_or_else(|p| p.into_inner());
        // Something that can't be fixed isn't hidden by what comes after it.
        if f.as_ref().is_none_or(|(k, _)| *k != Fault::Broken) {
            *f = Some((kind, e.to_string()));
        }
    };
    fn build<T>(
        device: &cpal::Device,
        config: cpal::StreamConfig,
        tx: Sender<Vec<f32>>,
        on_error: impl FnMut(cpal::Error) + Send + 'static,
    ) -> Result<cpal::Stream, cpal::Error>
    where
        T: SizedSample,
        f32: FromSample<T>,
    {
        device.build_input_stream(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                let _ = tx.send(data.iter().map(|s| f32::from_sample_(*s)).collect());
            },
            on_error,
            None,
        )
    }
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, config.clone(), tx, on_error),
        SampleFormat::I16 => build::<i16>(&device, config.clone(), tx, on_error),
        SampleFormat::U16 => build::<u16>(&device, config.clone(), tx, on_error),
        SampleFormat::I32 => build::<i32>(&device, config.clone(), tx, on_error),
        SampleFormat::F64 => build::<f64>(&device, config.clone(), tx, on_error),
        SampleFormat::I8 => build::<i8>(&device, config.clone(), tx, on_error),
        SampleFormat::U8 => build::<u8>(&device, config.clone(), tx, on_error),
        other => return Err(format!("The microphone gives {other} samples, which voice input can't read")),
    }
    .map_err(|e| format!("Couldn't open the microphone: {e}"))?;
    stream.play().map_err(|e| format!("Couldn't start the microphone: {e}"))?;
    Ok((config.sample_rate, config.channels as usize, stream))
}

// ---- 16 kHz mono -----------------------------------------------------------------------------------------------

/// Mixes to mono, smooths away what 16 kHz can't hold, and steps through at 16 kHz.
struct Resampler {
    step: f64,
    /// Samples of the smoothing average.
    width: usize,
    /// Mono samples not yet stepped past, and the position in them.
    held: Vec<f32>,
    at: f64,
    /// The last samples of the input, for the average across chunks.
    tail: VecDeque<f32>,
}

impl Resampler {
    fn new(rate: u32) -> Resampler {
        let step = rate as f64 / RATE as f64;
        Resampler { step, width: step.round().max(1.0) as usize, held: vec![], at: 0.0, tail: VecDeque::new() }
    }

    fn push(&mut self, input: &[f32], channels: usize) -> Vec<f32> {
        let channels = channels.max(1);
        for frame in input.chunks_exact(channels) {
            let mono = frame.iter().sum::<f32>() / channels as f32;
            self.tail.push_back(mono);
            if self.tail.len() > self.width {
                self.tail.pop_front();
            }
            self.held.push(self.tail.iter().sum::<f32>() / self.tail.len() as f32);
        }
        let mut out = vec![];
        while self.at + 1.0 < self.held.len() as f64 {
            let i = self.at as usize;
            let f = (self.at - i as f64) as f32;
            out.push(self.held[i] * (1.0 - f) + self.held[i + 1] * f);
            self.at += self.step;
        }
        let gone = (self.at as usize).min(self.held.len());
        self.held.drain(..gone);
        self.at -= gone as f64;
        out
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn one_owner_reads_a_listen() {
        use super::{starting, Listen, Start};
        let idle = Listen::default();
        assert_eq!(starting(&idle, true, "talk:main"), Start::Open);
        let talking = Listen { listening: true, talk: true, owner: "talk:main".into(), ..Listen::default() };
        assert_eq!(starting(&talking, true, "talk:main"), Start::Same);
        // The island's panel, or a message box, takes the microphone over: the panel's listen stops.
        assert_eq!(starting(&talking, true, "talk:island"), Start::TakeOver);
        assert_eq!(starting(&talking, true, "box:a"), Start::TakeOver);
        // The same owner in the other mode starts again rather than reading talking-mode turns as dictation.
        assert_eq!(starting(&talking, false, "talk:main"), Start::TakeOver);
        let stopped = Listen { listening: false, ..talking };
        assert_eq!(starting(&stopped, false, "box:a"), Start::Open);
    }

    use super::*;

    #[test]
    fn resampler_keeps_time() {
        // One second of stereo at 48 kHz comes out as about one second at 16 kHz, in any chunking.
        let mut r = Resampler::new(48_000);
        let input: Vec<f32> = (0..48_000 * 2).map(|i| ((i / 2) as f32 * 0.01).sin()).collect();
        let mut n = 0;
        for c in input.chunks(4_800 * 2 - 6) {
            n += r.push(c, 2).len();
        }
        assert!((15_990..=16_000).contains(&n), "{n}");
        // 16 kHz mono passes through as it is.
        let mut same = Resampler::new(16_000);
        let x: Vec<f32> = (0..1000).map(|i| i as f32).collect();
        let y = same.push(&x, 1);
        assert_eq!(&y[..5], &x[..5]);
    }

    /// Hears a recording end to end with the real models: `LEEWAY_VOICE_MODELS` is a model folder with voice's
    /// models and ONNX Runtime in it, `LEEWAY_VOICE_TEST_AUDIO` the recording (raw 16 kHz mono f32). Set
    /// `LEEWAY_VOICE_TALK` for talking mode, and `LEEWAY_VOICE_TEST_REPLY` too (raw 16 kHz mono f32) to talk over a
    /// reply.
    #[test]
    #[ignore = "needs the voice models on disk"]
    fn hears_a_recording() {
        let models = PathBuf::from(std::env::var("LEEWAY_VOICE_MODELS").unwrap());
        let prefs = Prefs { enabled: true, ..Prefs::default() };
        assert!(hears(&models, &prefs), "the models and ONNX Runtime are in {}", models.display());
        let t = Instant::now();
        start(&models, &prefs, std::env::var_os("LEEWAY_VOICE_TALK").is_some(), "test").unwrap();
        let mut seen = vec![];
        let mut sent = 0;
        loop {
            std::thread::sleep(Duration::from_millis(250));
            let p = poll();
            let text = p["text"].as_str().unwrap().to_string();
            if seen.last() != Some(&text) {
                eprintln!("{:>5.1}s {text}", t.elapsed().as_secs_f32());
                seen.push(text);
            }
            let n = p["sent"].as_array().unwrap().len();
            if n > sent {
                eprintln!("{:>5.1}s SENT {}", t.elapsed().as_secs_f32(), p["sent"][n - 1]);
                sent = n;
            }
            if !p["listening"].as_bool().unwrap() {
                assert!(p["error"].is_null(), "{}", p["error"]);
                break;
            }
        }
        assert!(seen.len() > 3, "words show while they are said");
        assert!(sent > 0 || !seen.last().unwrap().is_empty(), "something was heard");
    }

    #[test]
    fn glitches_keep_the_microphone_open() {
        use cpal::ErrorKind as K;
        // A dropped buffer while a reply's sound is being made, or the system moving to another device, goes on.
        for k in [K::Xrun, K::DeviceChanged, K::RealtimeDenied] {
            assert_eq!(fault_of(k), Fault::Glitch, "{k:?}");
        }
        // A stream the system ended is opened again.
        for k in [K::StreamInvalidated, K::DeviceNotAvailable, K::DeviceBusy] {
            assert_eq!(fault_of(k), Fault::Lost, "{k:?}");
        }
        assert_eq!(fault_of(K::PermissionDenied), Fault::Broken);
    }

    #[test]
    fn text_joins_utterances() {
        let l = Listen { done: vec!["Hello there.".into(), "How are you?".into()], partial: "I'm".into(), ..Listen::default() };
        assert_eq!(l.text(), "Hello there. How are you? I'm");
    }
}
