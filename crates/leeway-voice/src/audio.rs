//! Sound in and out: the default microphone, turned into mono at the rate the model takes with Leeway's own voice
//! taken out of it, and the default speaker, playing the model's voice as it comes.
//!
//! The microphone keeps listening through what the system reports along the way: a glitch (a dropped buffer while
//! the computer is busy, or the system moving to another device) is ignored, and a stream the system ends (the
//! device's rate changed when the speaker opened, or the device went away) is opened again on the default
//! microphone. Only a microphone that can't be opened again ends the conversation, with the reason. A speaker stream
//! the system ends is opened again for the next sound.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::echo::Echo;

/// The rate echo cancelling works at.
pub(crate) const RATE: usize = 16_000;

/// How long after the last sound the speaker still counts as playing, for the room's echo and the speaker's delay.
const TAIL: Duration = Duration::from_millis(400);

// ---- Sound out -------------------------------------------------------------------------------------------------

/// Sound waiting to play, mono at the speaker's rate.
fn sound() -> &'static Mutex<VecDeque<f32>> {
    static S: OnceLock<Mutex<VecDeque<f32>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// What the speaker played and the microphone side hasn't taken yet: mono samples, and their rate.
fn played_sound() -> &'static Mutex<(VecDeque<f32>, u32)> {
    static P: OnceLock<Mutex<(VecDeque<f32>, u32)>> = OnceLock::new();
    P.get_or_init(Default::default)
}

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

fn note_played(samples: impl IntoIterator<Item = f32>, rate: u32) {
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
fn played() -> (Vec<f32>, u32) {
    let mut p = played_sound().lock().unwrap_or_else(|p| p.into_inner());
    let rate = p.1;
    (p.0.drain(..).collect(), rate)
}

/// Stop the sound at once: what is waiting to play is dropped.
pub(crate) fn hush() {
    sound().lock().unwrap_or_else(|p| p.into_inner()).clear();
}

/// Whether the speaker is playing, or was a moment ago.
pub(crate) fn playing() -> bool {
    if !sound().lock().unwrap_or_else(|p| p.into_inner()).is_empty() {
        return true;
    }
    let last = LAST_SOUND.load(Ordering::SeqCst);
    last > 0 && now_ms().saturating_sub(last) < TAIL.as_millis() as u64
}

/// The default speaker, playing [`sound`].
pub(crate) struct Speaker {
    rate: u32,
    _stream: cpal::Stream,
}

impl Speaker {
    /// The speaker, opened (again, if the system ended its stream).
    pub(crate) fn ready(out: &mut Option<Speaker>) -> Result<&Speaker, String> {
        if SPEAKER_LOST.swap(false, Ordering::SeqCst) {
            *out = None;
        }
        if out.is_none() {
            *out = Some(Speaker::open()?);
        }
        out.as_ref().ok_or_else(|| "There's no speaker".to_string())
    }

    /// Queue `pcm` (mono at `rate`) to play after what is waiting.
    pub(crate) fn play(&self, pcm: &[f32], rate: u32) {
        let samples = resample(pcm, rate, self.rate);
        sound().lock().unwrap_or_else(|p| p.into_inner()).extend(samples);
    }

    /// Seconds of sound waiting to play.
    pub(crate) fn waiting_secs(&self) -> f64 {
        sound().lock().unwrap_or_else(|p| p.into_inner()).len() as f64 / self.rate as f64
    }

    fn open() -> Result<Speaker, String> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        use cpal::{FromSample, SampleFormat, SizedSample};

        let device = cpal::default_host().default_output_device().ok_or("There's no speaker")?;
        let supported = device.default_output_config().map_err(|e| format!("Couldn't open the speaker: {e}"))?;
        let config: cpal::StreamConfig = supported.config();
        let on_error = |e: cpal::Error| {
            if fault_of(e.kind()) == Fault::Glitch {
                return;
            }
            eprintln!("voice: the speaker stopped: {e}");
            // Nothing plays what is waiting any more; the next sound opens the speaker again.
            SPEAKER_LOST.store(true, Ordering::SeqCst);
            hush();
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
            other => return Err(format!("The speaker takes {other} samples, which voice mode can't play")),
        }
        .map_err(|e| format!("Couldn't open the speaker: {e}"))?;
        stream.play().map_err(|e| format!("Couldn't start the speaker: {e}"))?;
        Ok(Speaker { rate: config.sample_rate, _stream: stream })
    }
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

// ---- Sound in --------------------------------------------------------------------------------------------------

/// Turns what the microphone gives into mono at the model's rate, with the speaker's sound out of it.
pub(crate) struct Ear {
    /// The microphone to 16 kHz mono, for the echo canceller.
    down: Resampler,
    channels: usize,
    echo: Echo,
    /// The speaker's sound to 16 kHz (at the rate it comes in).
    far: Option<(u32, Resampler)>,
    /// 16 kHz to the model's rate.
    up: Resampler,
}

impl Ear {
    pub(crate) fn new(mic: &Mic, out_rate: u32) -> Ear {
        Ear {
            down: Resampler::new(mic.rate, RATE as u32),
            channels: mic.channels,
            echo: Echo::take(),
            far: None,
            up: Resampler::new(RATE as u32, out_rate),
        }
    }

    /// The microphone was opened again, maybe at another rate or with other channels.
    pub(crate) fn reopened(&mut self, mic: &Mic) {
        self.down = Resampler::new(mic.rate, RATE as u32);
        self.channels = mic.channels;
    }

    /// What the microphone heard, at the model's rate, less the speaker.
    pub(crate) fn hear(&mut self, chunk: &[f32]) -> Vec<f32> {
        let (heard, rate) = played();
        if !heard.is_empty() {
            if self.far.as_ref().is_none_or(|(r, _)| *r != rate) {
                self.far = Some((rate, Resampler::new(rate, RATE as u32)));
            }
            if let Some((_, r)) = self.far.as_mut() {
                self.echo.played(&r.push(&heard, 1));
            }
        }
        let near = self.echo.heard(&self.down.push(chunk, self.channels));
        self.up.push(&near, 1)
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        let echo = std::mem::replace(&mut self.echo, Echo::new());
        echo.keep();
    }
}

/// How loud `samples` are, from 0 (quiet) to 1, for a level meter.
pub(crate) fn loudness(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let rms = (samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt();
    // About -60 dB to -10 dB, spread over the meter.
    ((20.0 * rms.max(1e-6).log10() + 60.0) / 50.0).clamp(0.0, 1.0)
}

/// The default microphone, sending its sound to a channel.
pub(crate) struct Mic {
    pub(crate) rate: u32,
    pub(crate) channels: usize,
    stream: Option<cpal::Stream>,
    /// What the system last reported that stops the stream, and why.
    fault: Arc<Mutex<Option<(Fault, String)>>>,
    tx: Sender<Vec<f32>>,
}

/// Tries at opening the microphone again, a little longer apart each time.
const REOPEN_TRIES: u64 = 4;

impl Mic {
    pub(crate) fn open(tx: Sender<Vec<f32>>) -> Result<Mic, String> {
        let fault = Arc::new(Mutex::new(None));
        let (rate, channels, stream) = mic(tx.clone(), fault.clone())?;
        Ok(Mic { rate, channels, stream: Some(stream), fault, tx })
    }

    /// What stopped the stream since the last call, if anything did.
    pub(crate) fn fault(&self) -> Option<(Fault, String)> {
        self.fault.lock().unwrap_or_else(|p| p.into_inner()).take()
    }

    /// Open the default microphone again, after the system ended its stream. Sound the old stream sent and nothing
    /// has taken yet is dropped, as it may be at the old rate.
    pub(crate) fn reopen(&mut self, rx: &Receiver<Vec<f32>>) -> Result<(), String> {
        self.stream = None;
        while rx.try_recv().is_ok() {}
        let mut last = String::new();
        for attempt in 1..=REOPEN_TRIES {
            std::thread::sleep(Duration::from_millis(150 * attempt));
            self.fault();
            match mic(self.tx.clone(), self.fault.clone()) {
                Ok((rate, channels, stream)) => {
                    self.rate = rate;
                    self.channels = channels;
                    self.stream = Some(stream);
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
fn fault_of(kind: cpal::ErrorKind) -> Fault {
    use cpal::ErrorKind as K;
    match kind {
        K::Xrun | K::DeviceChanged | K::RealtimeDenied => Fault::Glitch,
        K::StreamInvalidated | K::DeviceNotAvailable | K::DeviceBusy | K::BackendError | K::ResourceExhausted => Fault::Lost,
        _ => Fault::Broken,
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
        other => return Err(format!("The microphone gives {other} samples, which voice mode can't read")),
    }
    .map_err(|e| format!("Couldn't open the microphone: {e}"))?;
    stream.play().map_err(|e| format!("Couldn't start the microphone: {e}"))?;
    Ok((config.sample_rate, config.channels as usize, stream))
}

// ---- Rates -----------------------------------------------------------------------------------------------------

/// Mixes to mono, smooths away what the lower rate can't hold, and steps through at the new rate, across chunks.
pub(crate) struct Resampler {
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
    pub(crate) fn new(from: u32, to: u32) -> Resampler {
        let step = from as f64 / to.max(1) as f64;
        Resampler { step, width: step.round().max(1.0) as usize, held: vec![], at: 0.0, tail: VecDeque::new() }
    }

    pub(crate) fn push(&mut self, input: &[f32], channels: usize) -> Vec<f32> {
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

/// Samples from -1 to 1 as 16-bit PCM.
pub(crate) fn to_pcm(samples: &[f32]) -> Vec<i16> {
    samples.iter().map(|x| (x.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).collect()
}

/// 16-bit PCM as samples from -1 to 1.
pub(crate) fn from_pcm(pcm: &[i16]) -> Vec<f32> {
    pcm.iter().map(|x| *x as f32 / 32768.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_keeps_time() {
        // A second at 48 kHz in stereo, in uneven chunks, is a second at 16 kHz; and a second at 16 kHz is one at 24.
        let mut r = Resampler::new(48_000, 16_000);
        let input = vec![0.1f32; 48_000 * 2];
        let n: usize = input.chunks(1234).map(|c| r.push(c, 2).len()).sum();
        assert!((15_990..=16_000).contains(&n), "{n}");
        let mut up = Resampler::new(16_000, 24_000);
        let n: usize = vec![0.1f32; 16_000].chunks(500).map(|c| up.push(c, 1).len()).sum();
        assert!((23_990..=24_000).contains(&n), "{n}");
    }

    #[test]
    fn pcm_goes_both_ways() {
        let back = from_pcm(&to_pcm(&[0.5, -0.25, 2.0]));
        assert!((back[0] - 0.5).abs() < 1e-3 && (back[1] + 0.25).abs() < 1e-3 && (back[2] - 1.0).abs() < 1e-3);
    }

    #[test]
    fn loudness_spreads_over_the_meter() {
        assert_eq!(loudness(&[]), 0.0);
        assert_eq!(loudness(&[0.0; 100]), 0.0);
        assert!(loudness(&[0.3; 100]) > 0.8);
    }

    #[test]
    fn resample_keeps_length() {
        assert_eq!(resample(&vec![0.0; 24_000], 24_000, 48_000).len(), 48_000);
        assert_eq!(resample(&vec![0.0; 24_000], 24_000, 24_000).len(), 24_000);
    }
}
