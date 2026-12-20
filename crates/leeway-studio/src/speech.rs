//! Speech to text and text to speech for Studio, on this computer or through an API.
//!
//! On this computer they run Cutlass's models: Parakeet or Whisper to hear, Kokoro to speak, kept in Leeway's model
//! folder (`~/.leeway/models`), which Settings > Studio > Models fills and empties ([`download`], [`remove`]). Nothing
//! here downloads a model while hearing or speaking: a missing model is an error that says where to get it.
//!
//! Through an API they send the sound or the words to the provider the person picked, with its key (see [`crate::media`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use cutlass_transcription::{Pcm, Recognizer};

pub use crate::media::{Word, HEARING_RATE};

/// How words are heard.
#[derive(Clone, Debug)]
pub enum Hearing {
    /// With the model `model` (an id from [`LOCAL_MODELS`]) in the model folder `models`.
    Local { models: PathBuf, model: String },
    /// Through a provider's API.
    Api(crate::media::Use),
}

/// How words are spoken.
#[derive(Clone, Debug)]
pub enum Speaking {
    /// With Kokoro's voice `voice` (an id from [`kokoro_voices`]), the model in the model folder `models`.
    Local { models: PathBuf, voice: String },
    /// Through a provider's API, in its voice.
    Api(crate::media::Use),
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
            let result = std::fs::create_dir_all(&models)
                .map_err(|e| format!("making {}: {e}", models.display()))
                .and_then(|()| match cutlass_speech::model::find(&id) {
                    Some(m) => m.download(&models, &cancelled, &fraction, &|| set(&|d| d.preparing = true)),
                    None => cutlass_voice::catalog::download(&models, &cancelled, &fraction),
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

// ---- Hearing ----

/// The words spoken in the edit in `edit` from `from_us` for `length_us` microseconds (the edit's mix, as it plays),
/// heard as `hearing` says, on the timeline clock.
pub fn hear_edit(
    edit: &Path,
    from_us: i64,
    length_us: i64,
    options: crate::Options,
    hearing: &Hearing,
    language: Option<&str>,
) -> Result<Vec<Word>, String> {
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
        Hearing::Api(u) => crate::media::transcribe(u, &samples, from_us, language),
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

fn hear_here(
    samples: Vec<f32>,
    from_us: i64,
    models: &Path,
    model: &str,
    language: Option<&str>,
) -> Result<Vec<Word>, String> {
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
    let pcm = cutlass_transcription::fit(Pcm { sample_rate: HEARING_RATE, samples }, speech.sample_rate())
        .map_err(|e| format!("{e:?}"))?;
    let utterances = speech.recognize(&pcm).map_err(|e| format!("{name} couldn't hear it: {e:?}"))?;
    Ok(utterances
        .iter()
        .flat_map(|u| &u.words)
        .filter(|w| !w.text.trim().is_empty())
        .map(|w| Word {
            start_us: from_us + w.start_ms * 1000,
            end_us: from_us + w.end_ms * 1000,
            text: w.text.trim().to_owned(),
        })
        .collect())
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
            (
                speaker
                    .say(text, voice, speed, &|| false, &|_| {})
                    .map_err(|e| format!("Kokoro couldn't say it: {e:?}"))?,
                cutlass_voice::RATE,
            )
        }
        Speaking::Api(u) => (crate::media::speak(u, text, speed)?, crate::media::VOICE_RATE),
    };
    cutlass_voice::wav::write(out, &samples, rate).map_err(|e| format!("writing {}: {e:?}", out.display()))?;
    Ok(samples.len() as i64 * 1_000_000 / i64::from(rate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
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
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        (base, rx)
    }

    fn second() -> Vec<f32> {
        (0..HEARING_RATE).map(|i| (i as f32 * 0.05).sin() * 0.2).collect()
    }

    #[test]
    fn a_missing_local_model_says_where_it_downloads() {
        let dir = tempfile::tempdir().unwrap();
        let e =
            hear(second(), 0, &Hearing::Local { models: dir.path().into(), model: WHISPER.into() }, None).unwrap_err();
        assert!(
            e.starts_with("Whisper large-v3 turbo isn't on this computer yet")
                && e.contains("Settings > Studio > Models"),
            "{e}"
        );
        let e = say(
            "Hi",
            1.0,
            &Speaking::Local { models: dir.path().into(), voice: "af_heart".into() },
            &dir.path().join("a.wav"),
        )
        .unwrap_err();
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
        let revision: u64 =
            read.strip_prefix("revision=").and_then(|r| r.split_whitespace().next()).unwrap().parse().unwrap();
        let red = json!({"expected_revision": revision, "requests": [
            {"op": "add_color", "track_id": "tint", "segment_id": "red", "material_id": "red-colour", "start": 0, "duration": 2_000_000, "color": "#FF0000"}]});
        assert!(!crate::call(&edit, "draft.apply", &red.to_string(), options.clone()).is_error);
        let reply = json!({"results": {"channels": [{"alternatives": [{"words": [{"word": "quiet", "start": 0.25, "end": 0.5}]}]}]}});
        let (base, sent) = serve(vec![("application/json", reply.to_string().into_bytes())]);
        let words = hear_edit(
            &edit,
            1_000_000,
            1_000_000,
            options,
            &Hearing::Api(crate::media::Use {
                endpoint: crate::media::Endpoint {
                    protocol: crate::media::Protocol::Deepgram,
                    name: "Deepgram".into(),
                    base,
                    key: "k".into(),
                    extra: vec![],
                },
                model: "nova-3".into(),
                voice: String::new(),
            }),
            Some("en"),
        )
        .unwrap();
        assert_eq!(words, vec![Word { start_us: 1_250_000, end_us: 1_500_000, text: "quiet".into() }]);
        let (head, body) = sent.recv().unwrap();
        assert!(head.contains("language=en"), "{head}");
        // One second, mono, 16-bit at 16 kHz.
        assert_eq!(body.len(), 44 + 32_000);
    }
}
