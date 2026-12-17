//! The models, run on ONNX Runtime: Silero for voice activity, Parakeet or Cohere Transcribe for transcription, Smart
//! Turn for the end of a turn. Loading them takes a few
//! seconds and about a gigabyte of memory, so [`crate::listen`] loads them on the first press of the microphone and
//! drops them when voice is turned off or has gone unused for a while. ONNX Runtime's library stays loaded once it is
//! (a process can load it only once); it holds no model.

use std::path::Path;
use std::sync::OnceLock;

use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;

use crate::{path_of, runtime, Job, Prefs, RunOn, VoiceModel, COHERE_NANO};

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
        load(&lib)?;
        ort::init_from(&lib)
            .map_err(|e| format!("Couldn't load ONNX Runtime from {}: {e}", lib.display()))?
            .with_name("leeway-voice")
            .build()
            .map_err(|e| format!("Couldn't start ONNX Runtime: {e}"))
    })
    .as_ref()
    .map_err(|e| e.clone())
}

/// Loads ONNX Runtime's library and keeps it loaded, so the load in `ort::init_from` finds it already there. ort reports
/// a failed load as only "dlopen failed"; loading it here first gives the system's reason, such as a Mac refusing a
/// library whose signature doesn't fit the app.
fn load(lib: &Path) -> Result<(), String> {
    // SAFETY: the library is ONNX Runtime's own release build, checked against its SHA-256 when it was downloaded.
    match unsafe { libloading::Library::new(lib) } {
        Ok(l) => {
            std::mem::forget(l);
            Ok(())
        }
        Err(e) => {
            let reason = std::error::Error::source(&e).map_or_else(|| e.to_string(), |s| s.to_string());
            Err(format!("Couldn't load ONNX Runtime from {}: {reason}", lib.display()))
        }
    }
}

fn session(env: &Environment, models: &Path, m: &VoiceModel, file: &str, run_on: RunOn) -> Result<Session, String> {
    let f = m.files.iter().chain(m.gpu_files).find(|f| f.file == file).ok_or_else(|| format!("{} has no {file}", m.name))?;
    let path = path_of(models, f);
    // CoreML on a Mac; elsewhere the downloaded build runs on the CPU only, so the CPU it is.
    if cfg!(target_os = "macos") && run_on == RunOn::Gpu {
        match on_coreml(env, models, f, &path) {
            Ok(s) => return Ok(s),
            Err(e) => eprintln!("voice: CoreML couldn't load {}, so it runs on the CPU: {e}", path.display()),
        }
    }
    Session::builder(env)
        .map_err(|e| e.to_string())?
        .commit_from_file(&path)
        .map_err(|e| format!("Couldn't load {}: {e}", path.display()))
}

/// A session on CoreML. CoreML compiles the model when it loads it; without a cache folder it compiles into the
/// system's temporary folder on every load, and on a Mac opening that compiled model has failed with "Operation not
/// permitted". The compiled model is kept under `models` instead, one folder per model file by its SHA-256, since
/// CoreML's own check of the cache sees a change in the graph but not in the weights. Once CoreML fails, every later
/// model this run goes straight to the CPU rather than failing the same way again.
fn on_coreml(env: &Environment, models: &Path, f: &cutlass_download::ModelFile, path: &Path) -> Result<Session, String> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static FAILED: AtomicBool = AtomicBool::new(false);
    if FAILED.load(Ordering::Relaxed) {
        return Err("it failed on an earlier model".into());
    }
    let caches = models.join(crate::COREML_CACHE);
    forget_old_compiles(&caches);
    let cache = caches.join(&f.sha256[..16]);
    let made = coreml_session(env, &cache, path);
    if made.is_err() {
        FAILED.store(true, Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(&cache);
    }
    made
}

/// Deletes what CoreML compiled from model files Leeway no longer uses, such as an encoder an update replaced, since
/// each is about as big as the model it came from.
fn forget_old_compiles(caches: &Path) {
    let Ok(dirs) = std::fs::read_dir(caches) else { return };
    let kept: Vec<&str> = crate::all_files().iter().map(|f| &f.sha256[..16]).collect();
    for d in dirs.flatten() {
        if !kept.contains(&d.file_name().to_string_lossy().as_ref()) {
            let _ = std::fs::remove_dir_all(d.path());
        }
    }
}

fn coreml_session(env: &Environment, cache: &Path, path: &Path) -> Result<Session, String> {
    std::fs::create_dir_all(cache).map_err(|e| format!("Couldn't make {}: {e}", cache.display()))?;
    let ep = ort::ep::CoreML::default().with_model_cache_dir(cache.display()).build();
    let mut b = Session::builder(env).map_err(|e| e.to_string())?.with_execution_providers([ep]).map_err(|e| e.to_string())?;
    b.commit_from_file(path).map_err(|e| e.to_string())
}

/// The loaded models.
pub struct Engine {
    pub vad: Vad,
    pub asr: Recognizer,
    pub turn: SmartTurn,
}

impl Engine {
    pub fn load(models: &Path, prefs: &Prefs) -> Result<Engine, String> {
        let env = environment(models)?;
        let vad = prefs.picked(Job::VoiceActivity);
        let asr = prefs.picked(Job::Transcription);
        let turn = prefs.picked(Job::EndOfTurn);
        let turn_file = if prefs.on_gpu() && !turn.gpu_files.is_empty() { turn.gpu_files[0].file } else { turn.files[0].file };
        Ok(Engine {
            vad: Vad { session: session(env, models, vad, "model.onnx", RunOn::Cpu)?, state: vec![0.0; 256], context: vec![0.0; CONTEXT] },
            asr: if asr.id == COHERE_NANO.id {
                Recognizer::Cohere(Cohere::load(env, models, asr, prefs.run_on)?)
            } else {
                Recognizer::Parakeet(Parakeet::load(env, models, asr, prefs.on_gpu())?)
            },
            turn: SmartTurn::new(session(env, models, turn, turn_file, prefs.run_on)?),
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

/// The transcription model picked in the settings.
pub enum Recognizer {
    Parakeet(Parakeet),
    Cohere(Cohere),
}

impl Recognizer {
    /// What was said in `audio` (16 kHz, mono).
    pub fn text(&mut self, audio: &[f32]) -> Result<String, String> {
        match self {
            Recognizer::Parakeet(p) => p.text(audio),
            Recognizer::Cohere(c) => c.text(audio),
        }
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
    fn load(env: &Environment, models: &Path, m: &VoiceModel, on_gpu: bool) -> Result<Parakeet, String> {
        let vocab_file = m.files.iter().find(|f| f.file == "vocab.txt").ok_or("Parakeet has no vocab.txt")?;
        let text = std::fs::read_to_string(path_of(models, vocab_file)).map_err(|e| e.to_string())?;
        // "token id" per line, in id order; ▁ starts a word.
        let vocab = text.lines().map(|l| l.rsplit_once(' ').map_or(l, |(t, _)| t).replace('\u{2581}', " ")).collect();
        // INT8 on the CPU, FP16 on the GPU: the files the settings downloaded.
        let files = if on_gpu && !m.gpu_files.is_empty() { m.gpu_files } else { m.files };
        let run_on = if on_gpu { RunOn::Gpu } else { RunOn::Cpu };
        let named = |start: &str| files.iter().find(|f| f.file.starts_with(start)).map(|f| f.file).ok_or(format!("Parakeet has no {start}"));
        Ok(Parakeet {
            features: session(env, models, m, "nemo128.onnx", RunOn::Cpu)?,
            encoder: session(env, models, m, named("encoder-model.")?, run_on)?,
            decoder: session(env, models, m, named("decoder_joint-model.")?, run_on)?,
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

/// Cohere Transcribe 2.0 Nano: the features (Parakeet's file), the encoder, and a decoder that writes the text token
/// by token, keeping what it has seen so far.
pub struct Cohere {
    features: Session,
    encoder: Session,
    decoder: Session,
    tokens: Tokens,
}

/// Utterances shorter than this are written as English: the model can't tell the language from less.
const KNOWN_LANGUAGE_UNDER: usize = 4 * RATE;
/// The decoder's layers, heads and width per head, for the empty past it starts from.
const COHERE_PAST: [i64; 5] = [4, 1, 4, 0, 128];

impl Cohere {
    fn load(env: &Environment, models: &Path, m: &VoiceModel, run_on: RunOn) -> Result<Cohere, String> {
        let file = m.files.iter().find(|f| f.file == "tokenizer.json").ok_or("Cohere Transcribe has no tokenizer.json")?;
        let tokens = Tokens::parse(&std::fs::read_to_string(path_of(models, file)).map_err(|e| e.to_string())?)?;
        Ok(Cohere {
            features: session(env, models, m, "nemo128.onnx", RunOn::Cpu)?,
            encoder: session(env, models, m, "encoder.int8.onnx", run_on)?,
            // Its inputs grow with every token, which the GPU would compile again each time.
            decoder: session(env, models, m, "decoder.int8.onnx", RunOn::Cpu)?,
            tokens,
        })
    }

    /// What was said in `audio` (16 kHz, mono).
    pub fn text(&mut self, audio: &[f32]) -> Result<String, String> {
        let e = |e: ort::Error| e.to_string();
        if audio.len() < RATE / 10 {
            return Ok(String::new());
        }
        let n = audio.len() as i64;
        let out = self
            .features
            .run(ort::inputs![
                "waveforms" => Tensor::from_array(([1i64, n], audio.to_vec())).map_err(e)?,
                "waveforms_lens" => Tensor::from_array(([1i64], vec![n])).map_err(e)?,
            ])
            .map_err(e)?;
        let (shape, feats) = out["features"].try_extract_tensor::<f32>().map_err(e)?;
        let (mels, frames) = (shape[1] as usize, shape[2] as usize);
        let len = (out["features_lens"].try_extract_tensor::<i64>().map_err(e)?.1[0] as usize).min(frames);
        // Mels by frames in, frames by mels for the encoder.
        let mut input = Vec::with_capacity(len * mels);
        for t in 0..len {
            input.extend((0..mels).map(|m| feats[m * frames + t]));
        }
        drop(out);
        let mut out = self
            .encoder
            .run(ort::inputs!["input_features" => Tensor::from_array(([1i64, len as i64, mels as i64], input)).map_err(e)?])
            .map_err(e)?;
        let cross_keys = out.remove("cross_keys").ok_or("Cohere Transcribe gave no cross_keys")?;
        let cross_values = out.remove("cross_values").ok_or("Cohere Transcribe gave no cross_values")?;
        drop(out);

        let language = if audio.len() < KNOWN_LANGUAGE_UNDER { self.tokens.english } else { self.tokens.any_language };
        let mut ids: Vec<i64> = self.tokens.prompt.to_vec();
        ids.push(language);
        let mut past_keys = Tensor::from_array((COHERE_PAST, Vec::<f32>::new())).map_err(e)?.into_dyn();
        let mut past_values = Tensor::from_array((COHERE_PAST, Vec::<f32>::new())).map_err(e)?.into_dyn();
        // Speech runs to a few tokens a second; the cap stops a decoder that repeats itself.
        let most = (audio.len() * 10 / RATE + 16).min(512);
        let mut written = vec![];
        for _ in 0..most {
            let count = ids.len() as i64;
            let mut out = self
                .decoder
                .run(ort::inputs![
                    "input_ids" => Tensor::from_array(([1i64, count], std::mem::take(&mut ids))).map_err(e)?,
                    "past_keys" => &past_keys,
                    "past_values" => &past_values,
                    "cross_keys" => &cross_keys,
                    "cross_values" => &cross_values,
                ])
                .map_err(e)?;
            // The scores for the token after the last one given.
            let (shape, logits) = out["logits"].try_extract_tensor::<f32>().map_err(e)?;
            let width = shape[shape.len() - 1] as usize;
            let next = argmax(&logits[logits.len() - width..]) as i64;
            if next == self.tokens.end {
                break;
            }
            written.push(next);
            past_keys = out.remove("present_keys").ok_or("Cohere Transcribe gave no present_keys")?;
            past_values = out.remove("present_values").ok_or("Cohere Transcribe gave no present_values")?;
            ids = vec![next];
        }
        Ok(self.tokens.text(&written))
    }
}

/// Cohere Transcribe's tokens: each id's piece, which are control tokens, and the ids its prompt needs.
struct Tokens {
    pieces: Vec<String>,
    special: Vec<bool>,
    /// Word start, start of context, start of transcript, with punctuation, verbatim.
    prompt: [i64; 5],
    english: i64,
    any_language: i64,
    end: i64,
}

impl Tokens {
    fn parse(json: &str) -> Result<Tokens, String> {
        let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let vocab = v["model"]["vocab"].as_object().ok_or("tokenizer.json has no vocab")?;
        let mut named: Vec<(String, usize, bool)> = vocab.iter().filter_map(|(k, id)| Some((k.clone(), id.as_u64()? as usize, false))).collect();
        for t in v["added_tokens"].as_array().into_iter().flatten() {
            if let (Some(k), Some(id)) = (t["content"].as_str(), t["id"].as_u64()) {
                named.push((k.to_string(), id as usize, t["special"].as_bool().unwrap_or(false)));
            }
        }
        let size = named.iter().map(|(_, id, _)| id + 1).max().unwrap_or(0);
        let (mut pieces, mut special) = (vec![String::new(); size], vec![false; size]);
        for (k, id, s) in named {
            special[id] = s || special[id];
            pieces[id] = k;
        }
        let id = |piece: &str| pieces.iter().position(|p| p == piece).map(|i| i as i64).ok_or(format!("tokenizer.json has no {piece}"));
        Ok(Tokens {
            prompt: [id("\u{2581}")?, id("<|startofcontext|>")?, id("<|startoftranscript|>")?, id("<|pnc|>")?, id("<|verbatim|>")?],
            english: id("<|en|>")?,
            any_language: id("<|unklang|>")?,
            end: id("<|endoftext|>")?,
            pieces,
            special,
        })
    }

    /// The text of `ids`: control tokens dropped, ▁ a space, `<0xNN>` a byte.
    fn text(&self, ids: &[i64]) -> String {
        let mut bytes = vec![];
        for &i in ids {
            let i = i as usize;
            if i >= self.pieces.len() || self.special[i] || (is_special(&self.pieces[i]) && !is_byte(&self.pieces[i])) {
                continue;
            }
            let p = &self.pieces[i];
            if is_byte(p) {
                bytes.push(u8::from_str_radix(&p[3..5], 16).unwrap_or(b' '));
            } else {
                bytes.extend_from_slice(p.replace('\u{2581}', " ").as_bytes());
            }
        }
        String::from_utf8_lossy(&bytes).trim().to_string()
    }
}

/// A byte the tokenizer has no piece for, as `<0x0A>`.
fn is_byte(p: &str) -> bool {
    p.len() == 6 && p.starts_with("<0x") && p.ends_with('>')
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

/// Smart Turn v3: how likely the speaker has finished, from the last 8 s of their turn. It hears the sound (how the
/// voice falls, a trailing "and..."), not the words, through Whisper's log-mel spectrogram of that sound.
pub struct SmartTurn {
    session: Session,
    mel: Mel,
}

/// Seconds of the turn Smart Turn hears; a shorter turn is padded with silence in front.
pub const TURN_SECONDS: usize = 8;

impl SmartTurn {
    fn new(session: Session) -> SmartTurn {
        SmartTurn { session, mel: Mel::new() }
    }

    /// The chance, 0 to 1, that the turn in `audio` (16 kHz, its end last) is over.
    pub fn done(&mut self, audio: &[f32]) -> Result<f32, String> {
        let feats = self.mel.features(audio);
        let out = self
            .session
            .run(ort::inputs!["input_features" => Tensor::from_array(([1i64, MELS as i64, FRAMES as i64], feats)).map_err(|e| e.to_string())?])
            .map_err(|e| e.to_string())?;
        // Named "logits", but the model ends in a sigmoid.
        Ok(out["logits"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?.1[0])
    }
}

const N_FFT: usize = 400;
const HOP: usize = 160;
const BINS: usize = N_FFT / 2 + 1;
const MELS: usize = 80;
const FRAMES: usize = TURN_SECONDS * RATE / HOP;

/// Whisper's features, as Hugging Face's `WhisperFeatureExtractor` makes them with `do_normalize`: the sound scaled to
/// zero mean and unit variance, a 400-point periodic-Hann STFT every 160 samples (centred, reflect-padded), its power
/// through 80 Slaney mel filters up to 8 kHz, then log10, floored 8 below the loudest, and scaled by (x + 4) / 4.
struct Mel {
    filters: Vec<f64>,
    window: Vec<f64>,
    fft: std::sync::Arc<dyn rustfft::Fft<f64>>,
}

impl Mel {
    fn new() -> Mel {
        Mel {
            filters: mel_filters(),
            window: (0..N_FFT).map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / N_FFT as f64).cos()).collect(),
            fft: rustfft::FftPlanner::new().plan_fft_forward(N_FFT),
        }
    }

    /// `[MELS][FRAMES]`, row by row.
    fn features(&self, audio: &[f32]) -> Vec<f32> {
        let n = TURN_SECONDS * RATE;
        let tail = &audio[audio.len().saturating_sub(n)..];
        let mut x = vec![0f64; n];
        for (d, s) in x[n - tail.len()..].iter_mut().zip(tail) {
            *d = *s as f64;
        }
        let mean = x.iter().sum::<f64>() / n as f64;
        let var = x.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / n as f64;
        let scale = 1.0 / (var + 1e-7).sqrt();
        x.iter_mut().for_each(|v| *v = (*v - mean) * scale);
        let half = N_FFT / 2;
        let mut padded = Vec::with_capacity(n + N_FFT);
        padded.extend((1..=half).rev().map(|i| x[i]));
        padded.extend_from_slice(&x);
        padded.extend((0..half).map(|k| x[n - 2 - k]));

        let mut out = vec![0f64; MELS * FRAMES];
        let mut buf = vec![rustfft::num_complex::Complex::<f64>::default(); N_FFT];
        let mut power = [0f64; BINS];
        for t in 0..FRAMES {
            let frame = &padded[t * HOP..t * HOP + N_FFT];
            for ((b, s), w) in buf.iter_mut().zip(frame).zip(&self.window) {
                *b = rustfft::num_complex::Complex::new(s * w, 0.0);
            }
            self.fft.process(&mut buf);
            for (p, b) in power.iter_mut().zip(&buf) {
                *p = b.norm_sqr();
            }
            for m in 0..MELS {
                let e: f64 = (0..BINS).map(|k| self.filters[m * BINS + k] * power[k]).sum();
                out[m * FRAMES + t] = e.max(1e-10).log10();
            }
        }
        let top = out.iter().cloned().fold(f64::MIN, f64::max);
        out.iter().map(|v| ((v.max(top - 8.0) + 4.0) / 4.0) as f32).collect()
    }
}

/// `[MELS][BINS]`: Slaney-scale triangles from 0 to 8 kHz, each scaled to unit area (Slaney norm).
fn mel_filters() -> Vec<f64> {
    let log_step = 6.4f64.ln() / 27.0;
    let to_mel = |f: f64| if f >= 1000.0 { 15.0 + (f / 1000.0).ln() / log_step } else { 3.0 * f / 200.0 };
    let to_hz = |m: f64| if m >= 15.0 { 1000.0 * (log_step * (m - 15.0)).exp() } else { 200.0 * m / 3.0 };
    let top = to_mel(RATE as f64 / 2.0);
    let edges: Vec<f64> = (0..MELS + 2).map(|i| to_hz(top * i as f64 / (MELS + 1) as f64)).collect();
    let mut f = vec![0f64; MELS * BINS];
    for m in 0..MELS {
        let (lo, mid, hi) = (edges[m], edges[m + 1], edges[m + 2]);
        let norm = 2.0 / (hi - lo);
        for k in 0..BINS {
            let hz = (RATE / 2) as f64 * k as f64 / (BINS - 1) as f64;
            let w = ((hz - lo) / (mid - lo)).min((hi - hz) / (hi - mid)).max(0.0);
            f[m * BINS + k] = w * norm;
        }
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_load_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("not-a-library.so");
        std::fs::write(&lib, b"not a library").unwrap();
        let e = load(&lib).unwrap_err();
        assert!(e.starts_with(&format!("Couldn't load ONNX Runtime from {}: ", lib.display())), "{e}");
        assert!(!e.ends_with("dlopen failed"), "the system's reason is shown: {e}");
    }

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

    #[test]
    fn mel_features_have_whispers_shape() {
        let mel = Mel::new();
        // A 1 kHz tone for a second at the end: the loudest band is the one around 1 kHz, in the last frames only.
        let tone: Vec<f32> = (0..RATE).map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / RATE as f32).sin()).collect();
        let f = mel.features(&tone);
        assert_eq!(f.len(), MELS * FRAMES);
        let last = FRAMES - 10;
        let band = (0..MELS).max_by(|a, b| f[a * FRAMES + last].total_cmp(&f[b * FRAMES + last])).unwrap();
        let hz = |m: usize| {
            let e = mel_filters();
            (0..BINS).max_by(|a, b| e[m * BINS + a].total_cmp(&e[m * BINS + b])).unwrap() as f32 * 40.0
        };
        assert!((hz(band) - 1000.0).abs() <= 80.0, "band {band} peaks at {} Hz", hz(band));
        assert!(f[band * FRAMES + 100] < f[band * FRAMES + last], "the padding in front is quieter");
    }

    /// Matches Hugging Face's features for a recording, given as `LEEWAY_VOICE_TEST_AUDIO` with its reference
    /// features (made by `WhisperFeatureExtractor(chunk_length=8)`) in `LEEWAY_VOICE_TEST_FEATURES`.
    #[test]
    #[ignore = "needs a recording and its reference features"]
    fn mel_features_match_whisper() {
        let read = |v: &str| -> Vec<f32> {
            let b = std::fs::read(std::env::var(v).unwrap()).unwrap();
            b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
        };
        let (audio, want) = (read("LEEWAY_VOICE_TEST_AUDIO"), read("LEEWAY_VOICE_TEST_FEATURES"));
        let got = Mel::new().features(&audio);
        let worst = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
        assert!(worst < 1e-3, "worst difference {worst}");
    }

    #[test]
    fn cohere_tokens_read_as_text() {
        let json = r#"{
            "model": {"vocab": {"<unk>": 0, "\u2581": 1, "\u2581Hello": 2, ",": 3, "\u2581world": 4, "<0xC3>": 5, "<0xA9>": 6}},
            "added_tokens": [
                {"id": 7, "content": "<|endoftext|>", "special": true},
                {"id": 8, "content": "<|startofcontext|>", "special": true},
                {"id": 9, "content": "<|startoftranscript|>", "special": true},
                {"id": 10, "content": "<|pnc|>", "special": true},
                {"id": 11, "content": "<|verbatim|>", "special": true},
                {"id": 12, "content": "<|en|>", "special": true},
                {"id": 13, "content": "<|unklang|>", "special": true}
            ]
        }"#;
        let t = Tokens::parse(json).unwrap();
        assert_eq!(t.prompt, [1, 8, 9, 10, 11]);
        assert_eq!((t.english, t.any_language, t.end), (12, 13, 7));
        assert_eq!(t.text(&[2, 3, 4, 12, 1, 5, 6, 0]), "Hello, world \u{e9}");
    }

    /// Writes down a recording with Cohere Transcribe. `LEEWAY_VOICE_MODELS` is a models folder holding ONNX Runtime
    /// and the model's files, `LEEWAY_VOICE_TEST_AUDIO` the recording (16 kHz mono, little-endian f32) and
    /// `LEEWAY_VOICE_TEST_TEXT` what was said.
    #[test]
    #[ignore = "needs the downloaded models and a recording"]
    fn cohere_writes_down_a_recording() {
        let models = std::path::PathBuf::from(std::env::var("LEEWAY_VOICE_MODELS").unwrap());
        let b = std::fs::read(std::env::var("LEEWAY_VOICE_TEST_AUDIO").unwrap()).unwrap();
        let audio: Vec<f32> = b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let env = environment(&models).unwrap();
        let mut c = Cohere::load(env, &models, &COHERE_NANO, RunOn::Cpu).unwrap();
        assert_eq!(c.text(&audio).unwrap(), std::env::var("LEEWAY_VOICE_TEST_TEXT").unwrap());
    }
}
