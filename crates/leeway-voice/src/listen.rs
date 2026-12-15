//! Listening: the microphone, voice activity and live words.
//!
//! [`start`] opens the default microphone and listens on a thread of its own. Sound is turned into 16 kHz mono and
//! goes through Silero in 32 ms windows. Speech starts an utterance (with the 300 ms before it, so the first word
//! isn't clipped); while it goes on, Parakeet writes it down again about every half second, so the words show as they
//! are said. A pause of 0.8 s, or 30 s of speech, ends the utterance: its words are kept and the next one starts
//! clean, so each run of Parakeet stays short. Silence is never transcribed. [`stop`] closes the microphone and
//! writes down what is left; [`poll`] says what has been heard so far.
//!
//! The models load on the first [`start`] and are dropped when voice is turned off or ten minutes after the last
//! listen. With `LEEWAY_VOICE_TEST_AUDIO` set to a file of raw 16 kHz mono f32 samples, that file is played in real
//! time in place of the microphone (for tests and screenshots).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::engine::{Engine, RATE, WINDOW};
use crate::{ready, Prefs};

/// Silero's chance above which a window is speech, and below which (once speaking) it is a pause.
const SPEECH: f32 = 0.5;
const PAUSE: f32 = 0.35;
/// Sound kept from before speech starts.
const LEAD_IN: usize = RATE * 3 / 10;
/// A pause this long ends an utterance.
const END_PAUSE: Duration = Duration::from_millis(800);
/// The longest utterance Parakeet is given at once.
const LONGEST: usize = RATE * 30;
/// How often the words of an utterance in progress are written down again, at least.
const LIVE_EVERY: Duration = Duration::from_millis(500);
/// The models are dropped this long after the last listen.
const IDLE: Duration = Duration::from_secs(10 * 60);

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
    /// The models are loading.
    loading: bool,
    /// Utterances heard in full.
    done: Vec<String>,
    /// The utterance in progress, as last written down.
    partial: String,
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

/// Start listening, unless already. Refused while voice is off or its models aren't all in.
pub fn start(models: &Path, prefs: &Prefs) -> Result<Value, String> {
    if !prefs.enabled {
        return Err("Voice is off".into());
    }
    if !ready(models, prefs) {
        return Err("The voice models haven't finished downloading".into());
    }
    let (stop, id) = match with(|s| {
        if s.listen.listening {
            return None;
        }
        let stop = Arc::new(AtomicBool::new(false));
        s.stop = stop.clone();
        s.listen = Listen { id: s.listen.id + 1, listening: true, ..Listen::default() };
        Some((stop, s.listen.id))
    }) {
        Some(x) => x,
        None => return Ok(poll()),
    };
    let models = models.to_path_buf();
    let prefs = prefs.clone();
    let spawned = std::thread::Builder::new().name("leeway-voice-listen".into()).spawn(move || {
        let result = run(&models, &prefs, &stop, id);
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

/// Stop listening. What is left is written down before [`poll`] says listening has stopped.
pub fn stop() -> Value {
    with(|s| s.stop.store(true, Ordering::SeqCst));
    poll()
}

/// What has been heard: `{id, listening, loading, text, error}`.
pub fn poll() -> Value {
    with(|s| {
        let l = &s.listen;
        json!({"id": l.id, "listening": l.listening, "loading": l.loading, "text": l.text(), "error": l.error})
    })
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
}

fn same_models(a: &Prefs, b: &Prefs) -> bool {
    a.run_on == b.run_on && a.voice_activity == b.voice_activity && a.transcription == b.transcription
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

fn run(models: &Path, prefs: &Prefs, stop: &AtomicBool, id: u64) -> Result<(), String> {
    let set = |f: &dyn Fn(&mut Listen)| {
        with(|s| {
            if s.listen.id == id {
                f(&mut s.listen)
            }
        })
    };
    // The sound starts first, so nothing said while the models load is lost.
    let (tx, rx) = channel::<Vec<f32>>();
    let source = Source::open(tx)?;
    let mut engine = match with(|s| s.engine.take()) {
        Some((e, p)) if same_models(&p, prefs) => e,
        _ => {
            set(&|l| l.loading = true);
            let e = Engine::load(models, prefs)?;
            set(&|l| l.loading = false);
            e
        }
    };
    let result = hear(&mut engine, &rx, &source, stop, &set);
    drop(source);
    if prefs.enabled {
        with(|s| s.engine = Some((engine, prefs.clone())));
    }
    result
}

fn hear(engine: &mut Engine, rx: &Receiver<Vec<f32>>, source: &Source, stop: &AtomicBool, set: &dyn Fn(&dyn Fn(&mut Listen))) -> Result<(), String> {
    engine.vad.reset();
    let mut resample = Resampler::new(source.rate);
    let mut pending: Vec<f32> = vec![];
    let mut lead: VecDeque<f32> = VecDeque::with_capacity(LEAD_IN + WINDOW);
    let mut utterance: Vec<f32> = vec![];
    let mut speaking = false;
    let mut quiet = Duration::ZERO;
    let mut written_at = 0usize;
    let mut last_write = Instant::now();
    let mut ended = false;
    let window_time = Duration::from_secs_f64(WINDOW as f64 / RATE as f64);

    let finish = |engine: &mut Engine, utterance: &mut Vec<f32>| -> Result<(), String> {
        let text = engine.asr.text(utterance)?;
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
            Ok(chunk) => pending.extend(resample.push(&chunk, source.channels)),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => ended = true,
        }
        if stopping {
            // Take in what is already on its way, then finish.
            while let Ok(chunk) = rx.try_recv() {
                pending.extend(resample.push(&chunk, source.channels));
            }
            ended = true;
        }
        let mut used = 0;
        while pending.len() - used >= WINDOW {
            let window = &pending[used..used + WINDOW];
            used += WINDOW;
            let p = engine.vad.speech(window)?;
            if !speaking {
                lead.extend(window);
                while lead.len() > LEAD_IN {
                    lead.pop_front();
                }
                if p >= SPEECH {
                    speaking = true;
                    quiet = Duration::ZERO;
                    utterance = lead.drain(..).collect();
                    written_at = 0;
                }
                continue;
            }
            utterance.extend_from_slice(window);
            quiet = if p < PAUSE { quiet + window_time } else { Duration::ZERO };
            if quiet >= END_PAUSE || utterance.len() >= LONGEST {
                finish(engine, &mut utterance)?;
                speaking = false;
                engine.vad.reset();
            }
        }
        pending.drain(..used);
        if source.ended() {
            ended = true;
        }
        // The words so far, again, when there is more to hear and the last writing isn't still fresh.
        let since = last_write.elapsed();
        if speaking && !ended && utterance.len() > written_at + RATE / 4 && since >= LIVE_EVERY {
            let started = Instant::now();
            let text = engine.asr.text(&utterance)?;
            written_at = utterance.len();
            // A long utterance takes longer to write down; wait at least as long before the next try.
            last_write = Instant::now() + started.elapsed().saturating_sub(LIVE_EVERY);
            // A cut mid-word can come back empty; the last words stay up until there are new ones.
            if !text.is_empty() {
                set(&|l| l.partial = text.clone());
            }
        }
    }
    if speaking {
        utterance.extend_from_slice(&pending);
        finish(engine, &mut utterance)?;
    }
    Ok(())
}

// ---- Sound in --------------------------------------------------------------------------------------------------

/// Where sound comes from: the default microphone, or a test file played in real time.
struct Source {
    rate: u32,
    channels: usize,
    _keep: Box<dyn std::any::Any>,
    ended: Arc<AtomicBool>,
}

impl Source {
    fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    fn open(tx: Sender<Vec<f32>>) -> Result<Source, String> {
        let ended = Arc::new(AtomicBool::new(false));
        if let Some(path) = std::env::var_os("LEEWAY_VOICE_TEST_AUDIO") {
            return Ok(Source { rate: RATE as u32, channels: 1, _keep: Box::new(play_file(PathBuf::from(path), tx, ended.clone())?), ended });
        }
        mic(tx, ended)
    }
}

/// Plays raw 16 kHz mono f32 samples from `path` in real time; the returned flag stops it when dropped.
fn play_file(path: PathBuf, tx: Sender<Vec<f32>>, ended: Arc<AtomicBool>) -> Result<StopOnDrop, String> {
    let bytes = std::fs::read(&path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
    let samples: Vec<f32> = bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    let stop = Arc::new(AtomicBool::new(false));
    let halt = stop.clone();
    std::thread::spawn(move || {
        let start = Instant::now();
        for (i, chunk) in samples.chunks(RATE / 50).enumerate() {
            let due = start + Duration::from_millis(20 * i as u64);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            if halt.load(Ordering::SeqCst) || tx.send(chunk.to_vec()).is_err() {
                return;
            }
        }
        ended.store(true, Ordering::SeqCst);
    });
    Ok(StopOnDrop(stop))
}

struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn mic(tx: Sender<Vec<f32>>, ended: Arc<AtomicBool>) -> Result<Source, String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, SampleFormat, SizedSample};

    let device = cpal::default_host().default_input_device().ok_or("There's no microphone")?;
    let supported = device.default_input_config().map_err(|e| format!("Couldn't open the microphone: {e}"))?;
    let config: cpal::StreamConfig = supported.config();
    let gone = ended.clone();
    let on_error = move |e: cpal::Error| {
        eprintln!("voice: the microphone stopped: {e}");
        gone.store(true, Ordering::SeqCst);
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
    Ok(Source { rate: config.sample_rate, channels: config.channels as usize, _keep: Box::new(stream), ended })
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
    /// models and ONNX Runtime in it, `LEEWAY_VOICE_TEST_AUDIO` the recording (raw 16 kHz mono f32).
    #[test]
    #[ignore = "needs the voice models on disk"]
    fn hears_a_recording() {
        let models = PathBuf::from(std::env::var("LEEWAY_VOICE_MODELS").unwrap());
        let prefs = Prefs { enabled: true, ..Prefs::default() };
        assert!(ready(&models, &prefs), "the models and ONNX Runtime are in {}", models.display());
        let t = Instant::now();
        start(&models, &prefs).unwrap();
        let mut seen = vec![];
        loop {
            std::thread::sleep(Duration::from_millis(250));
            let p = poll();
            let text = p["text"].as_str().unwrap().to_string();
            if seen.last() != Some(&text) {
                eprintln!("{:>5.1}s {text}", t.elapsed().as_secs_f32());
                seen.push(text);
            }
            if !p["listening"].as_bool().unwrap() {
                assert!(p["error"].is_null(), "{}", p["error"]);
                break;
            }
        }
        assert!(seen.len() > 3, "words show while they are said");
        assert!(!seen.last().unwrap().is_empty());
    }

    #[test]
    fn text_joins_utterances() {
        let l = Listen { done: vec!["Hello there.".into(), "How are you?".into()], partial: "I'm".into(), ..Listen::default() };
        assert_eq!(l.text(), "Hello there. How are you? I'm");
    }
}
