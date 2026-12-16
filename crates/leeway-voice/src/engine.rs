//! The models, run on ONNX Runtime: Silero for voice activity, Parakeet for transcription. Loading them takes a few
//! seconds and about a gigabyte of memory, so [`crate::listen`] loads them on the first press of the microphone and
//! drops them when voice is turned off or has gone unused for a while. ONNX Runtime's library stays loaded once it is
//! (a process can load it only once); it holds no model.

use std::path::Path;
use std::sync::OnceLock;

use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;

use crate::{path_of, runtime, Job, Prefs, RunOn, VoiceModel};

/// Samples per second every model here takes.
pub const RATE: usize = 16_000;
/// Samples Silero takes at a time (32 ms).
pub const WINDOW: usize = 512;
const CONTEXT: usize = 64;

fn environment(models: &Path) -> Result<&'static Environment, String> {
    static ENV: OnceLock<Result<Environment, String>> = OnceLock::new();
    ENV.get_or_init(|| {
        let r = runtime::for_this_computer().ok_or("Voice input doesn't run on this kind of computer")?;
        let lib = runtime::lib_path(models, r);
        ort::init_from(&lib)
            .map_err(|e| format!("Couldn't load ONNX Runtime from {}: {e}", lib.display()))?
            .with_name("leeway-voice")
            .build()
            .map_err(|e| format!("Couldn't start ONNX Runtime: {e}"))
    })
    .as_ref()
    .map_err(|e| e.clone())
}

fn session(env: &Environment, models: &Path, m: &VoiceModel, file: &str, run_on: RunOn) -> Result<Session, String> {
    let f = m.files.iter().find(|f| f.file == file).ok_or_else(|| format!("{} has no {file}", m.name))?;
    let path = path_of(models, f);
    let mut b = Session::builder(env).map_err(|e| e.to_string())?;
    if run_on == RunOn::Gpu {
        // CoreML on a Mac; elsewhere the downloaded build runs on the CPU only, so the CPU it is.
        #[cfg(target_os = "macos")]
        {
            b = b.with_execution_providers([ort::ep::CoreML::default().build()]).map_err(|e| e.to_string())?;
        }
    }
    b.commit_from_file(&path).map_err(|e| format!("Couldn't load {}: {e}", path.display()))
}

/// The loaded models.
pub struct Engine {
    pub vad: Vad,
    pub asr: Parakeet,
}

impl Engine {
    pub fn load(models: &Path, prefs: &Prefs) -> Result<Engine, String> {
        let env = environment(models)?;
        let vad = prefs.picked(Job::VoiceActivity);
        let asr = prefs.picked(Job::Transcription);
        Ok(Engine {
            vad: Vad { session: session(env, models, vad, "model.onnx", RunOn::Cpu)?, state: vec![0.0; 256], context: vec![0.0; CONTEXT] },
            asr: Parakeet::load(env, models, asr, prefs.run_on)?,
        })
    }
}

/// Silero VAD v5: how likely each 32 ms window holds speech. It carries state from one window to the next.
pub struct Vad {
    session: Session,
    state: Vec<f32>,
    context: Vec<f32>,
}

impl Vad {
    /// The chance, 0 to 1, that `window` ([`WINDOW`] samples) holds speech.
    pub fn speech(&mut self, window: &[f32]) -> Result<f32, String> {
        let mut x = self.context.clone();
        x.extend_from_slice(window);
        let out = self
            .session
            .run(ort::inputs![
                "input" => Tensor::from_array(([1i64, (CONTEXT + WINDOW) as i64], x)).map_err(|e| e.to_string())?,
                "state" => Tensor::from_array(([2i64, 1, 128], self.state.clone())).map_err(|e| e.to_string())?,
                "sr" => Tensor::from_array((Vec::<i64>::new(), vec![RATE as i64])).map_err(|e| e.to_string())?,
            ])
            .map_err(|e| e.to_string())?;
        let p = out["output"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?.1[0];
        self.state = out["stateN"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?.1.to_vec();
        self.context = window[window.len() - CONTEXT..].to_vec();
        Ok(p)
    }

    /// Forget what it heard, for a new recording.
    pub fn reset(&mut self) {
        self.state.fill(0.0);
        self.context.fill(0.0);
    }
}

/// Parakeet TDT: the features, the encoder, and the decoder run token by token (greedy TDT).
pub struct Parakeet {
    features: Session,
    encoder: Session,
    decoder: Session,
    vocab: Vec<String>,
}

const STATE: usize = 2 * 640;
const PAD: usize = RATE / 2;
/// Tokens the decoder may write on one frame before it must move on.
const MAX_PER_FRAME: usize = 10;

impl Parakeet {
    fn load(env: &Environment, models: &Path, m: &VoiceModel, run_on: RunOn) -> Result<Parakeet, String> {
        let vocab_file = m.files.iter().find(|f| f.file == "vocab.txt").ok_or("Parakeet has no vocab.txt")?;
        let text = std::fs::read_to_string(path_of(models, vocab_file)).map_err(|e| e.to_string())?;
        // "token id" per line, in id order; ▁ starts a word.
        let vocab = text.lines().map(|l| l.rsplit_once(' ').map_or(l, |(t, _)| t).replace('\u{2581}', " ")).collect();
        Ok(Parakeet {
            features: session(env, models, m, "nemo128.onnx", RunOn::Cpu)?,
            encoder: session(env, models, m, "encoder-model.int8.onnx", run_on)?,
            decoder: session(env, models, m, "decoder_joint-model.int8.onnx", run_on)?,
            vocab,
        })
    }

    /// What was said in `audio` (16 kHz, mono).
    pub fn text(&mut self, audio: &[f32]) -> Result<String, String> {
        let e = |e: ort::Error| e.to_string();
        if audio.len() < RATE / 10 {
            return Ok(String::new());
        }
        // Half a second of silence each side: without it a short utterance often comes back empty.
        let mut padded = vec![0f32; PAD];
        padded.extend_from_slice(audio);
        padded.resize(padded.len() + PAD, 0.0);
        let n = padded.len() as i64;
        let out = self
            .features
            .run(ort::inputs![
                "waveforms" => Tensor::from_array(([1i64, n], padded)).map_err(e)?,
                "waveforms_lens" => Tensor::from_array(([1i64], vec![n])).map_err(e)?,
            ])
            .map_err(e)?;
        let (shape, feats) = out["features"].try_extract_tensor::<f32>().map_err(e)?;
        let (mels, frames) = (shape[1] as usize, shape[2] as usize);
        let feats = pad_frames(feats, mels, frames);
        let len = out["features_lens"].try_extract_tensor::<i64>().map_err(e)?.1[0];
        drop(out);
        let out = self
            .encoder
            .run(ort::inputs![
                "audio_signal" => Tensor::from_array(([1i64, mels as i64, (feats.len() / mels) as i64], feats)).map_err(e)?,
                "length" => Tensor::from_array(([1i64], vec![len])).map_err(e)?,
            ])
            .map_err(e)?;
        let (shape, enc) = out["outputs"].try_extract_tensor::<f32>().map_err(e)?;
        let (dims, frames) = (shape[1] as usize, shape[2] as usize);
        let enc = enc.to_vec();
        let used = (out["encoded_lengths"].try_extract_tensor::<i64>().map_err(e)?.1[0] as usize).min(frames);
        drop(out);

        let blank = self.vocab.len() - 1;
        let (mut s1, mut s2) = (vec![0f32; STATE], vec![0f32; STATE]);
        let mut prev = blank as i32;
        let mut tokens = vec![];
        let (mut t, mut on_frame) = (0, 0);
        while t < used {
            let frame: Vec<f32> = (0..dims).map(|k| enc[k * frames + t]).collect();
            let out = self
                .decoder
                .run(ort::inputs![
                    "encoder_outputs" => Tensor::from_array(([1i64, dims as i64, 1], frame)).map_err(e)?,
                    "targets" => Tensor::from_array(([1i64, 1], vec![prev])).map_err(e)?,
                    "target_length" => Tensor::from_array(([1i64], vec![1i32])).map_err(e)?,
                    "input_states_1" => Tensor::from_array(([2i64, 1, 640], s1.clone())).map_err(e)?,
                    "input_states_2" => Tensor::from_array(([2i64, 1, 640], s2.clone())).map_err(e)?,
                ])
                .map_err(e)?;
            let logits = out["outputs"].try_extract_tensor::<f32>().map_err(e)?.1;
            let token = argmax(&logits[..self.vocab.len()]);
            let step = argmax(&logits[self.vocab.len()..]);
            if token != blank {
                s1 = out["output_states_1"].try_extract_tensor::<f32>().map_err(e)?.1.to_vec();
                s2 = out["output_states_2"].try_extract_tensor::<f32>().map_err(e)?.1.to_vec();
                prev = token as i32;
                tokens.push(token);
                on_frame += 1;
            }
            if step > 0 {
                t += step;
                on_frame = 0;
            } else if token == blank || on_frame == MAX_PER_FRAME {
                t += 1;
                on_frame = 0;
            }
        }
        let text: String = tokens.iter().filter_map(|&t| self.vocab.get(t)).map(String::as_str).filter(|t| !is_special(t)).collect();
        Ok(text.trim().to_string())
    }
}

/// `feats` (`mels` rows of `frames`) with silent frames added so that the encoder, which keeps one frame in eight,
/// gives a length whose remainder by 32 is at most 16. ONNX Runtime 1.23.2 computes the encoder's 1x1 integer
/// convolutions wrongly at the other lengths, and the text comes back garbled or empty. The added frames lie past the
/// length the encoder is given, so they don't change what it hears.
fn pad_frames(feats: &[f32], mels: usize, frames: usize) -> Vec<f32> {
    let mut to = frames.next_multiple_of(8);
    let kept = to / 8;
    if kept % 32 > 16 {
        to += (32 - kept % 32) * 8;
    }
    let mut out = Vec::with_capacity(mels * to);
    for row in feats.chunks_exact(frames) {
        out.extend_from_slice(row);
        out.resize(out.len() + to - frames, 0.0);
    }
    out
}

fn argmax(v: &[f32]) -> usize {
    v.iter().enumerate().fold(0, |best, (i, x)| if *x > v[best] { i } else { best })
}

/// Tokens like `<unk>` or `<|nospeech|>`, which aren't words.
fn is_special(t: &str) -> bool {
    t.starts_with('<') && t.ends_with('>')
}

#[cfg(test)]
mod tests {
    #[test]
    fn encoder_lengths_avoid_the_runtimes_faulty_ones() {
        for frames in 1..2000 {
            let feats: Vec<f32> = (0..2 * frames).map(|i| i as f32 + 1.0).collect();
            let out = super::pad_frames(&feats, 2, frames);
            let to = out.len() / 2;
            assert!(to >= frames && to % 8 == 0 && (to / 8) % 32 <= 16, "{frames} -> {to}");
            assert_eq!(&out[..frames], &feats[..frames]);
            assert_eq!(&out[to..to + frames], &feats[frames..]);
            assert!(out[frames..to].iter().all(|x| *x == 0.0));
        }
    }
}
