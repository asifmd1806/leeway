//! Speech to text and text to speech for Studio, on this computer or through an API.
//!
//! On this computer they run Cutlass's models: Parakeet or Whisper to hear, Kokoro to speak, kept in Leeway's model
//! folder (`~/.leeway/models`), which Settings > Studio > Models fills and empties ([`download`], [`remove`]). Nothing
//! here downloads a model while hearing or speaking: a missing model is an error that says where to get it.
//!
//! Through an API they send the sound or the words to OpenAI, Deepgram or ElevenLabs, with the person's key. Every
//! service answers the time of each word, which captions need.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use cutlass_transcription::{Pcm, Recognizer};
use serde_json::{json, Value};

/// The rate of the sound that is heard: mono, 16 kHz.
pub const HEARING_RATE: u32 = 16_000;

/// The rate of the sound the APIs speak in: mono 16-bit PCM at 24 kHz.
const API_VOICE_RATE: u32 = 24_000;

/// A service that hears or speaks through its API.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    OpenAi,
    Deepgram,
    ElevenLabs,
}

impl Service {
    /// The services that hear, the default first.
    pub const HEARING: [Service; 3] = [Service::OpenAi, Service::Deepgram, Service::ElevenLabs];
    /// The services that speak, the default first.
    pub const SPEAKING: [Service; 2] = [Service::OpenAi, Service::ElevenLabs];

    pub fn label(self) -> &'static str {
        match self {
            Service::OpenAi => "OpenAI",
            Service::Deepgram => "Deepgram",
            Service::ElevenLabs => "ElevenLabs",
        }
    }

    pub fn from_label(label: &str) -> Option<Service> {
        [Service::OpenAi, Service::Deepgram, Service::ElevenLabs].into_iter().find(|s| s.label() == label)
    }

    /// The variable its key is kept under.
    pub fn key_env(self) -> &'static str {
        match self {
            Service::OpenAi => "OPENAI_API_KEY",
            Service::Deepgram => "DEEPGRAM_API_KEY",
            Service::ElevenLabs => "ELEVENLABS_API_KEY",
        }
    }

    fn base(self) -> &'static str {
        match self {
            Service::OpenAi => "https://api.openai.com",
            Service::Deepgram => "https://api.deepgram.com",
            Service::ElevenLabs => "https://api.elevenlabs.io",
        }
    }
}

/// A service and the key to call it with.
#[derive(Clone, Debug)]
pub struct Api {
    pub service: Service,
    pub key: String,
    /// Where its API is, when not its own address (a test's server).
    pub base: Option<String>,
}

impl Api {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base.as_deref().unwrap_or(self.service.base()).trim_end_matches('/'))
    }

    fn auth(&self) -> (&'static str, String) {
        match self.service {
            Service::OpenAi => ("Authorization", format!("Bearer {}", self.key)),
            Service::Deepgram => ("Authorization", format!("Token {}", self.key)),
            Service::ElevenLabs => ("xi-api-key", self.key.clone()),
        }
    }
}

/// How words are heard.
#[derive(Clone, Debug)]
pub enum Hearing {
    /// With the model `model` (an id from [`LOCAL_MODELS`]) in the model folder `models`.
    Local { models: PathBuf, model: String },
    Api(Api),
}

/// How words are spoken.
#[derive(Clone, Debug)]
pub enum Speaking {
    /// With Kokoro's voice `voice` (an id from [`kokoro_voices`]), the model in the model folder `models`.
    Local { models: PathBuf, voice: String },
    /// With the service's voice `voice` (its id).
    Api { api: Api, voice: String },
}

/// One word heard, on the timeline clock.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub start_us: i64,
    pub end_us: i64,
    pub text: String,
}

/// The words as Cutlass's tools write them: one a line, `<start_us> <end_us> <word>`.
pub fn words_text(words: &[Word]) -> String {
    words.iter().map(|w| format!("{} {} {}", w.start_us, w.end_us, w.text)).collect::<Vec<_>>().join("\n")
}

// ---- Models on this computer ----

/// A model that runs on this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalModel {
    /// Its folder in the model folder, and its id in settings.
    pub id: &'static str,
    pub name: &'static str,
    /// What it does: `speech to text` or `text to speech`.
    pub does: &'static str,
}

pub const PARAKEET: &str = cutlass_speech::model::PARAKEET.id;
pub const WHISPER: &str = cutlass_speech::model::WHISPER.id;
pub const KOKORO: &str = cutlass_voice::catalog::FOLDER;

/// Every model Studio runs on this computer.
pub const LOCAL_MODELS: [LocalModel; 3] = [
    LocalModel { id: PARAKEET, name: "Parakeet 0.6B (English)", does: "speech to text" },
    LocalModel { id: WHISPER, name: "Whisper large-v3 turbo", does: "speech to text" },
    LocalModel { id: KOKORO, name: "Kokoro 82M", does: "text to speech" },
];

/// The local model with `id`.
pub fn local_model(id: &str) -> Option<LocalModel> {
    LOCAL_MODELS.into_iter().find(|m| m.id == id)
}

/// Bytes the model `id` downloads.
pub fn model_bytes(id: &str) -> u64 {
    match cutlass_speech::model::find(id) {
        Some(m) => m.bytes(),
        None if id == KOKORO => cutlass_voice::catalog::bytes(),
        None => 0,
    }
}

/// The model `id`'s folder in the model folder `models`.
pub fn model_folder(models: &Path, id: &str) -> PathBuf {
    models.join(id)
}

/// Whether the model `id` is whole in the model folder `models`.
pub fn model_present(models: &Path, id: &str) -> bool {
    let dir = model_folder(models, id);
    match cutlass_speech::model::find(id) {
        Some(m) => m.present(&dir),
        None if id == KOKORO => cutlass_voice::catalog::present(&dir),
        None => false,
    }
}

/// A download under way, or how the last one ended.
#[derive(Clone, Debug, Default)]
pub struct Download {
    /// How far along, 0 to 1.
    pub fraction: f32,
    /// The files are in and the model is being made ready.
    pub preparing: bool,
    pub running: bool,
    /// Why the last download stopped, when it failed.
    pub error: Option<String>,
    cancel: Arc<AtomicBool>,
}

fn downloads() -> &'static Mutex<HashMap<String, Download>> {
    static DOWNLOADS: OnceLock<Mutex<HashMap<String, Download>>> = OnceLock::new();
    DOWNLOADS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The download of model `id`: running, or how the last one ended. `None` when none was started.
pub fn download_state(id: &str) -> Option<Download> {
    downloads().lock().ok()?.get(id).cloned()
}

/// Start downloading the model `id` into `models`, on a thread of its own; [`download_state`] says how it goes.
pub fn download(models: &Path, id: &str) -> Result<(), String> {
    let model = local_model(id).ok_or_else(|| format!("there is no model {id:?}"))?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut all = downloads().lock().map_err(|e| e.to_string())?;
        if all.get(id).is_some_and(|d| d.running) {
            return Ok(());
        }
        all.insert(id.to_owned(), Download { running: true, cancel: cancel.clone(), ..Download::default() });
    }
    let models = models.to_path_buf();
    let id = model.id.to_owned();
    std::thread::Builder::new()
        .name("leeway-model-download".into())
        .spawn(move || {
            let set = |f: &dyn Fn(&mut Download)| {
                if let Ok(mut all) = downloads().lock() {
                    if let Some(d) = all.get_mut(&id) {
                        f(d);
                    }
                }
            };
            let cancelled = || cancel.load(Ordering::SeqCst);
            let fraction = |f: f32| set(&|d| d.fraction = f.clamp(0.0, 1.0));
            let result = std::fs::create_dir_all(&models).map_err(|e| format!("making {}: {e}", models.display())).and_then(|()| {
                match cutlass_speech::model::find(&id) {
                    Some(m) => m.download(&models, &cancelled, &fraction, &|| set(&|d| d.preparing = true)),
                    None => cutlass_voice::catalog::download(&models, &cancelled, &fraction),
                }
            });
            let error = match result {
                Ok(()) => None,
                Err(_) if cancelled() => None,
                Err(e) => Some(e),
            };
            set(&|d| {
                d.running = false;
                d.preparing = false;
                d.error = error.clone();
            });
        })
        .map_err(|e| format!("starting the download: {e}"))?;
    Ok(())
}

/// Stop the download of model `id`, if one is running. What came in stays for the next download.
pub fn cancel_download(id: &str) {
    if let Some(d) = downloads().lock().ok().and_then(|all| all.get(id).cloned()) {
        d.cancel.store(true, Ordering::SeqCst);
    }
}

/// Delete the model `id` from `models`.
pub fn remove(models: &Path, id: &str) -> Result<(), String> {
    let model = local_model(id).ok_or_else(|| format!("there is no model {id:?}"))?;
    if download_state(id).is_some_and(|d| d.running) {
        return Err(format!("{} is downloading; stop it first", model.name));
    }
    // A loaded copy goes too, so the next use reads the folder again.
    if let Ok(mut loaded) = heard_model().lock() {
        if loaded.as_ref().is_some_and(|(m, _)| m == id) {
            *loaded = None;
        }
    }
    if id == KOKORO {
        if let Ok(mut loaded) = speaker().lock() {
            *loaded = None;
        }
    }
    let dir = model_folder(models, id);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| format!("deleting {}: {e}", dir.display()))?;
    }
    if let Ok(mut all) = downloads().lock() {
        all.remove(id);
    }
    Ok(())
}

/// Kokoro's voices: id and name, the default first.
pub fn kokoro_voices() -> Vec<(&'static str, &'static str)> {
    cutlass_voice::catalog::VOICES.iter().map(|v| (v.id, v.name)).collect()
}

/// OpenAI's voices.
pub const OPENAI_VOICES: [&str; 13] = ["alloy", "ash", "ballad", "cedar", "coral", "echo", "fable", "marin", "nova", "onyx", "sage", "shimmer", "verse"];

/// The voices `api` offers: id and name.
pub fn api_voices(api: &Api) -> Result<Vec<(String, String)>, String> {
    match api.service {
        Service::OpenAi => Ok(OPENAI_VOICES.iter().map(|v| (v.to_string(), capitalised(v))).collect()),
        Service::ElevenLabs => {
            let url = api.url("/v2/voices?page_size=100");
            let (h, v) = api.auth();
            let answer: Value = agent(&url, 30).get(&url).set(h, &v).call().map_err(|e| failed(api.service, e))?.into_json().map_err(|e| e.to_string())?;
            Ok(answer["voices"]
                .as_array()
                .map(|all| {
                    all.iter()
                        .filter_map(|v| Some((v["voice_id"].as_str()?.to_owned(), v["name"].as_str().unwrap_or("").to_owned())))
                        .collect()
                })
                .unwrap_or_default())
        }
        Service::Deepgram => Err("Deepgram doesn't speak here".into()),
    }
}

fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

// ---- Hearing ----

/// The words spoken in the edit in `edit` from `from_us` for `length_us` microseconds (the edit's mix, as it plays),
/// heard as `hearing` says, on the timeline clock.
pub fn hear_edit(edit: &Path, from_us: i64, length_us: i64, options: crate::Options, hearing: &Hearing, language: Option<&str>) -> Result<Vec<Word>, String> {
    let samples = match crate::panel_ask(edit, crate::Ask::Mix { from: from_us, length: length_us }, options)? {
        crate::Reply::Mix(samples) => samples,
        _ => return Err("the edit's sound didn't come back".into()),
    };
    hear(samples, from_us.max(0), hearing, language)
}

/// The words in `samples` (mono, at [`HEARING_RATE`]), which start at `from_us` on the timeline, heard as `hearing`
/// says, in `language` (a code such as `fr`) or the language the model tells.
pub fn hear(samples: Vec<f32>, from_us: i64, hearing: &Hearing, language: Option<&str>) -> Result<Vec<Word>, String> {
    if samples.is_empty() {
        return Ok(Vec::new());
    }
    match hearing {
        Hearing::Local { models, model } => hear_here(samples, from_us, models, model, language),
        Hearing::Api(api) => match api.service {
            Service::OpenAi => hear_openai(&samples, from_us, api, language),
            Service::Deepgram => hear_deepgram(&samples, from_us, api, language),
            Service::ElevenLabs => hear_elevenlabs(&samples, from_us, api, language),
        },
    }
}

/// The speech model loaded last, kept for the next hearing.
fn heard_model() -> &'static Mutex<Option<(String, cutlass_speech::model::Speech)>> {
    static LOADED: OnceLock<Mutex<Option<(String, cutlass_speech::model::Speech)>>> = OnceLock::new();
    LOADED.get_or_init(|| Mutex::new(None))
}

/// The words a missing model can't hear, with where to get it.
fn missing(name: &str) -> String {
    format!("{name} isn't on this computer yet. It downloads from Settings > Studio > Models; the agent doesn't download models.")
}

fn hear_here(samples: Vec<f32>, from_us: i64, models: &Path, model: &str, language: Option<&str>) -> Result<Vec<Word>, String> {
    let entry = cutlass_speech::model::find(model).ok_or_else(|| format!("there is no speech model {model:?}"))?;
    let dir = model_folder(models, entry.id);
    let name = local_model(entry.id).map_or(entry.name, |m| m.name);
    if !entry.present(&dir) {
        return Err(missing(name));
    }
    let mut loaded = heard_model().lock().map_err(|e| e.to_string())?;
    if loaded.as_ref().is_none_or(|(id, _)| id != entry.id) {
        *loaded = None;
        let speech = entry.load(&dir, true).map_err(|e| format!("{name} didn't load: {e:?}"))?;
        *loaded = Some((entry.id.to_owned(), speech));
    }
    let (_, speech) = loaded.as_mut().ok_or("the speech model didn't load")?;
    if !speech.set_language(language) {
        return Err(format!("{name} doesn't hear {}", language.unwrap_or("that language")));
    }
    let pcm = cutlass_transcription::fit(Pcm { sample_rate: HEARING_RATE, samples }, speech.sample_rate()).map_err(|e| format!("{e:?}"))?;
    let utterances = speech.recognize(&pcm).map_err(|e| format!("{name} couldn't hear it: {e:?}"))?;
    Ok(utterances
        .iter()
        .flat_map(|u| &u.words)
        .filter(|w| !w.text.trim().is_empty())
        .map(|w| Word { start_us: from_us + w.start_ms * 1000, end_us: from_us + w.end_ms * 1000, text: w.text.trim().to_owned() })
        .collect())
}

/// The most OpenAI hears in one request: ten minutes, under its 25 MB limit as 16 kHz WAV.
const OPENAI_PIECE: usize = HEARING_RATE as usize * 600;

fn hear_openai(samples: &[f32], from_us: i64, api: &Api, language: Option<&str>) -> Result<Vec<Word>, String> {
    let mut words = Vec::new();
    for (i, piece) in samples.chunks(OPENAI_PIECE).enumerate() {
        let at = from_us + (i * OPENAI_PIECE) as i64 * 1_000_000 / i64::from(HEARING_RATE);
        let mut form = Form::new();
        form.file("file", "sound.wav", "audio/wav", &wav(piece, HEARING_RATE));
        form.text("model", "whisper-1");
        form.text("response_format", "verbose_json");
        form.text("timestamp_granularities[]", "word");
        if let Some(l) = language {
            form.text("language", l);
        }
        let answer = post_form(api, "/v1/audio/transcriptions", form)?;
        words.extend(seconds_words(&answer["words"], at, "word"));
    }
    Ok(words)
}

fn hear_deepgram(samples: &[f32], from_us: i64, api: &Api, language: Option<&str>) -> Result<Vec<Word>, String> {
    let lang = match language {
        Some(l) => format!("&language={l}"),
        None => "&detect_language=true".into(),
    };
    let url = api.url(&format!("/v1/listen?model=nova-3&smart_format=true{lang}"));
    let (h, v) = api.auth();
    let answer: Value = agent(&url, 1800)
        .post(&url)
        .set(h, &v)
        .set("Content-Type", "audio/wav")
        .send_bytes(&wav(samples, HEARING_RATE))
        .map_err(|e| failed(api.service, e))?
        .into_json()
        .map_err(|e| e.to_string())?;
    let words = &answer["results"]["channels"][0]["alternatives"][0]["words"];
    Ok(words
        .as_array()
        .map(|all| {
            all.iter()
                .filter_map(|w| {
                    let text = w["punctuated_word"].as_str().or_else(|| w["word"].as_str())?.trim().to_owned();
                    (!text.is_empty()).then(|| Word { start_us: from_us + us(&w["start"]), end_us: from_us + us(&w["end"]), text })
                })
                .collect()
        })
        .unwrap_or_default())
}

fn hear_elevenlabs(samples: &[f32], from_us: i64, api: &Api, language: Option<&str>) -> Result<Vec<Word>, String> {
    let mut form = Form::new();
    form.file("file", "sound.wav", "audio/wav", &wav(samples, HEARING_RATE));
    form.text("model_id", "scribe_v2");
    form.text("timestamps_granularity", "word");
    form.text("tag_audio_events", "false");
    if let Some(l) = language {
        form.text("language_code", l);
    }
    let answer = post_form(api, "/v1/speech-to-text", form)?;
    let words: Vec<Value> = answer["words"].as_array().cloned().unwrap_or_default().into_iter().filter(|w| w["type"].as_str().is_none_or(|t| t == "word")).collect();
    Ok(seconds_words(&Value::Array(words), from_us, "text"))
}

/// Seconds as microseconds.
fn us(v: &Value) -> i64 {
    (v.as_f64().unwrap_or(0.0) * 1e6).round() as i64
}

/// Words given as `{<field>, start, end}` in seconds, moved to start at `at`.
fn seconds_words(words: &Value, at: i64, field: &str) -> Vec<Word> {
    words
        .as_array()
        .map(|all| {
            all.iter()
                .filter_map(|w| {
                    let text = w[field].as_str()?.trim().to_owned();
                    (!text.is_empty()).then(|| Word { start_us: at + us(&w["start"]), end_us: at + us(&w["end"]), text })
                })
                .collect()
        })
        .unwrap_or_default()
}

// ---- Speaking ----

/// Kokoro, loaded once.
fn speaker() -> &'static Mutex<Option<cutlass_voice::Speaker>> {
    static LOADED: OnceLock<Mutex<Option<cutlass_voice::Speaker>>> = OnceLock::new();
    LOADED.get_or_init(|| Mutex::new(None))
}

/// Say `text` as `speaking` says, at `speed` (1 the voice's own), into the WAV file `out`. Answers its length in
/// microseconds.
pub fn say(text: &str, speed: f32, speaking: &Speaking, out: &Path) -> Result<i64, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("there are no words to say".into());
    }
    let (samples, rate) = match speaking {
        Speaking::Local { models, voice } => {
            let dir = model_folder(models, KOKORO);
            if !cutlass_voice::catalog::present(&dir) {
                return Err(missing("Kokoro 82M"));
            }
            let mut loaded = speaker().lock().map_err(|e| e.to_string())?;
            if loaded.is_none() {
                *loaded = Some(cutlass_voice::Speaker::load(&dir).map_err(|e| format!("Kokoro didn't load: {e:?}"))?);
            }
            let speaker = loaded.as_mut().ok_or("Kokoro didn't load")?;
            let speed = speed.clamp(cutlass_voice::SLOWEST, cutlass_voice::FASTEST);
            (speaker.say(text, voice, speed, &|| false, &|_| {}).map_err(|e| format!("Kokoro couldn't say it: {e:?}"))?, cutlass_voice::RATE)
        }
        Speaking::Api { api, voice } => (say_api(text, speed, api, voice)?, API_VOICE_RATE),
    };
    cutlass_voice::wav::write(out, &samples, rate).map_err(|e| format!("writing {}: {e:?}", out.display()))?;
    Ok(samples.len() as i64 * 1_000_000 / i64::from(rate))
}

/// The most text one request says (OpenAI takes 4096 characters).
const SAY_PIECE: usize = 4000;

fn say_api(text: &str, speed: f32, api: &Api, voice: &str) -> Result<Vec<f32>, String> {
    let mut samples = Vec::new();
    for piece in pieces(text, SAY_PIECE) {
        let (path, body) = match api.service {
            Service::OpenAi => (
                "/v1/audio/speech".to_owned(),
                json!({"model": "gpt-4o-mini-tts", "voice": if voice.is_empty() { "alloy" } else { voice }, "input": piece, "response_format": "pcm", "speed": speed.clamp(0.25, 4.0)}),
            ),
            Service::ElevenLabs => {
                if voice.is_empty() {
                    return Err("pick an ElevenLabs voice in Settings > Studio".into());
                }
                (
                    format!("/v1/text-to-speech/{voice}?output_format=pcm_24000"),
                    json!({"text": piece, "model_id": "eleven_multilingual_v2", "voice_settings": {"speed": speed.clamp(0.7, 1.2)}}),
                )
            }
            Service::Deepgram => return Err("Deepgram doesn't speak here".into()),
        };
        let url = api.url(&path);
        let (h, v) = api.auth();
        let reply = agent(&url, 600).post(&url).set(h, &v).send_json(body).map_err(|e| failed(api.service, e))?;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut reply.into_reader(), &mut bytes).map_err(|e| e.to_string())?;
        samples.extend(bytes.chunks_exact(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0));
    }
    Ok(samples)
}

/// `text` in pieces of at most `most` bytes, split after a sentence where it can, else after a word.
fn pieces(text: &str, most: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text.trim();
    while rest.len() > most {
        let mut cut = most;
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        let head = &rest[..cut];
        let at = head.rfind(['.', '!', '?', '\n']).map(|i| i + 1).filter(|&i| i > most / 4).or_else(|| head.rfind(' ').filter(|&i| i > 0)).unwrap_or(cut);
        out.push(rest[..at].trim().to_owned());
        rest = rest[at..].trim_start();
    }
    if !rest.is_empty() {
        out.push(rest.to_owned());
    }
    out
}

// ---- HTTP ----

fn agent(url: &str, overall_s: u64) -> ureq::Agent {
    leeway_providers::http::agent_for(url, Some(overall_s), None)
}

/// A failed request, in words: the service's own message when it gave one.
fn failed(service: Service, e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, reply) => {
            let body = reply.into_string().unwrap_or_default();
            let said = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| {
                    [&v["error"]["message"], &v["detail"]["message"], &v["detail"], &v["err_msg"], &v["message"]]
                        .into_iter()
                        .find_map(|m| m.as_str().map(str::to_owned))
                })
                .unwrap_or_else(|| body.chars().take(200).collect());
            let hint = if code == 401 || code == 403 { " Check the API key in Settings > Studio." } else { "" };
            format!("{} answered {code}: {}.{hint}", service.label(), said.trim().trim_end_matches('.'))
        }
        other => format!("{} couldn't be reached: {other}", service.label()),
    }
}

fn post_form(api: &Api, path: &str, form: Form) -> Result<Value, String> {
    let url = api.url(path);
    let (h, v) = api.auth();
    let (kind, body) = form.finish();
    agent(&url, 1800)
        .post(&url)
        .set(h, &v)
        .set("Content-Type", &kind)
        .send_bytes(&body)
        .map_err(|e| failed(api.service, e))?
        .into_json()
        .map_err(|e| e.to_string())
}

/// A `multipart/form-data` body.
struct Form {
    boundary: String,
    body: Vec<u8>,
}

impl Form {
    fn new() -> Form {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        Form { boundary: format!("leeway-{n:x}"), body: Vec::new() }
    }

    fn text(&mut self, name: &str, value: &str) {
        self.body.extend_from_slice(format!("--{}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n", self.boundary).as_bytes());
    }

    fn file(&mut self, name: &str, file: &str, kind: &str, bytes: &[u8]) {
        self.body.extend_from_slice(
            format!("--{}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{file}\"\r\nContent-Type: {kind}\r\n\r\n", self.boundary).as_bytes(),
        );
        self.body.extend_from_slice(bytes);
        self.body.extend_from_slice(b"\r\n");
    }

    fn finish(mut self) -> (String, Vec<u8>) {
        self.body.extend_from_slice(format!("--{}--\r\n", self.boundary).as_bytes());
        (format!("multipart/form-data; boundary={}", self.boundary), self.body)
    }
}

/// Mono `samples` at `rate` as a 16-bit WAV file.
fn wav(samples: &[f32], rate: u32) -> Vec<u8> {
    cutlass_voice::wav::encode(samples, rate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    /// A server that answers each request with the next of `replies` (content type, body) and hands back what it was
    /// sent: the request line, its headers and its body.
    fn serve(replies: Vec<(&'static str, Vec<u8>)>) -> (String, std::sync::mpsc::Receiver<(String, Vec<u8>)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for (kind, body) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line.to_ascii_lowercase().starts_with("content-length:") {
                        length = line[15..].trim().parse().unwrap();
                    }
                    if line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                let mut sent = vec![0; length];
                reader.read_exact(&mut sent).unwrap();
                tx.send((head, sent)).unwrap();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        (base, rx)
    }

    fn api(service: Service, base: String) -> Api {
        Api { service, key: "k-123".into(), base: Some(base) }
    }

    fn second() -> Vec<f32> {
        (0..HEARING_RATE).map(|i| (i as f32 * 0.05).sin() * 0.2).collect()
    }

    #[test]
    fn openai_hears_words_on_the_timeline() {
        let reply = json!({"text": "Hello there", "words": [{"word": "Hello", "start": 0.1, "end": 0.4}, {"word": "there", "start": 0.5, "end": 0.9}]});
        let (base, sent) = serve(vec![("application/json", reply.to_string().into_bytes())]);
        let words = hear(second(), 2_000_000, &Hearing::Api(api(Service::OpenAi, base)), Some("en")).unwrap();
        assert_eq!(words, vec![Word { start_us: 2_100_000, end_us: 2_400_000, text: "Hello".into() }, Word { start_us: 2_500_000, end_us: 2_900_000, text: "there".into() }]);
        assert_eq!(words_text(&words), "2100000 2400000 Hello\n2500000 2900000 there");
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /v1/audio/transcriptions"), "{head}");
        assert!(head.contains("Bearer k-123"));
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("whisper-1") && body.contains("timestamp_granularities[]") && body.contains("RIFF"));
    }

    #[test]
    fn deepgram_and_elevenlabs_hear_words() {
        let deepgram = json!({"results": {"channels": [{"alternatives": [{"words": [{"word": "hi", "punctuated_word": "Hi.", "start": 1.0, "end": 1.25}]}]}]}});
        let (base, sent) = serve(vec![("application/json", deepgram.to_string().into_bytes())]);
        let words = hear(second(), 0, &Hearing::Api(api(Service::Deepgram, base)), None).unwrap();
        assert_eq!(words, vec![Word { start_us: 1_000_000, end_us: 1_250_000, text: "Hi.".into() }]);
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /v1/listen?model=nova-3"), "{head}");
        assert!(head.contains("Token k-123") && head.to_ascii_lowercase().contains("content-type: audio/wav"));
        assert_eq!(&body[..4], b"RIFF");

        let eleven = json!({"words": [{"text": "Yes", "start": 0.0, "end": 0.3, "type": "word"}, {"text": " ", "start": 0.3, "end": 0.4, "type": "spacing"}, {"text": "(laughs)", "start": 0.4, "end": 0.9, "type": "audio_event"}]});
        let (base, sent) = serve(vec![("application/json", eleven.to_string().into_bytes())]);
        let words = hear(second(), 500_000, &Hearing::Api(api(Service::ElevenLabs, base)), Some("en")).unwrap();
        assert_eq!(words, vec![Word { start_us: 500_000, end_us: 800_000, text: "Yes".into() }]);
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /v1/speech-to-text") && head.contains("xi-api-key: k-123"), "{head}");
        assert!(String::from_utf8_lossy(&body).contains("scribe_v2"));
    }

    #[test]
    fn the_apis_speak_into_a_wav_file() {
        let dir = tempfile::tempdir().unwrap();
        // Half a second of 24 kHz 16-bit sound.
        let pcm = vec![0u8; 24_000];
        let (base, sent) = serve(vec![("application/octet-stream", pcm.clone()), ("application/octet-stream", pcm)]);
        let out = dir.path().join("hello.wav");
        let length = say("Hello.", 1.0, &Speaking::Api { api: api(Service::OpenAi, base.clone()), voice: "nova".into() }, &out).unwrap();
        assert_eq!(length, 500_000);
        assert_eq!(&std::fs::read(&out).unwrap()[..4], b"RIFF");
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /v1/audio/speech"), "{head}");
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!((body["voice"].as_str(), body["response_format"].as_str()), (Some("nova"), Some("pcm")));

        let out = dir.path().join("hi.wav");
        say("Hi.", 1.0, &Speaking::Api { api: api(Service::ElevenLabs, base), voice: "v-1".into() }, &out).unwrap();
        let (head, _) = sent.recv().unwrap();
        assert!(head.starts_with("POST /v1/text-to-speech/v-1?output_format=pcm_24000"), "{head}");
    }

    #[test]
    fn a_service_error_reads_as_its_message() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 65536];
            let _ = s.read(&mut buf);
            let body = r#"{"error":{"message":"Incorrect API key provided"}}"#;
            write!(s, "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        let e = say("Hi.", 1.0, &Speaking::Api { api: api(Service::OpenAi, base), voice: String::new() }, Path::new("/nonexistent/x.wav")).unwrap_err();
        assert_eq!(e, "OpenAI answered 401: Incorrect API key provided. Check the API key in Settings > Studio.");
    }

    #[test]
    fn a_missing_local_model_says_where_it_downloads() {
        let dir = tempfile::tempdir().unwrap();
        let e = hear(second(), 0, &Hearing::Local { models: dir.path().into(), model: WHISPER.into() }, None).unwrap_err();
        assert!(e.starts_with("Whisper large-v3 turbo isn't on this computer yet") && e.contains("Settings > Studio > Models"), "{e}");
        let e = say("Hi", 1.0, &Speaking::Local { models: dir.path().into(), voice: "af_heart".into() }, &dir.path().join("a.wav")).unwrap_err();
        assert!(e.starts_with("Kokoro 82M isn't on this computer yet"), "{e}");
        assert!(!model_present(dir.path(), KOKORO));
        assert!(model_bytes(PARAKEET) > 1_000_000_000 && model_bytes(KOKORO) > 100_000_000);
        remove(dir.path(), KOKORO).unwrap();
    }

    #[test]
    fn an_edit_s_mix_is_heard() {
        let dir = tempfile::tempdir().unwrap();
        let edit = crate::edit::create(dir.path(), "Talk").unwrap();
        let options = crate::Options { settings: dir.path().join("settings.json"), ..crate::Options::default() };
        let read = crate::call(&edit, "draft.query", "project", options.clone()).text;
        let revision: u64 = read.strip_prefix("revision=").and_then(|r| r.split_whitespace().next()).unwrap().parse().unwrap();
        let red = json!({"expected_revision": revision, "requests": [
            {"op": "add_color", "track_id": "tint", "segment_id": "red", "material_id": "red-colour", "start": 0, "duration": 2_000_000, "color": "#FF0000"}]});
        assert!(!crate::call(&edit, "draft.apply", &red.to_string(), options.clone()).is_error);
        let reply = json!({"results": {"channels": [{"alternatives": [{"words": [{"word": "quiet", "start": 0.25, "end": 0.5}]}]}]}});
        let (base, sent) = serve(vec![("application/json", reply.to_string().into_bytes())]);
        let words = hear_edit(&edit, 1_000_000, 1_000_000, options, &Hearing::Api(api(Service::Deepgram, base)), Some("en")).unwrap();
        assert_eq!(words, vec![Word { start_us: 1_250_000, end_us: 1_500_000, text: "quiet".into() }]);
        let (head, body) = sent.recv().unwrap();
        assert!(head.contains("language=en"), "{head}");
        // One second, mono, 16-bit at 16 kHz.
        assert_eq!(body.len(), 44 + 32_000);
    }

    #[test]
    fn long_text_is_said_in_pieces() {
        let text = "One two three. ".repeat(400);
        let p = pieces(&text, 4000);
        assert!(p.len() >= 2 && p.iter().all(|s| s.len() <= 4000 && s.ends_with('.')));
        assert_eq!(p.join(" ").split_whitespace().count(), text.split_whitespace().count());
    }
}

