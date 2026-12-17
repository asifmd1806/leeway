//! Voice for Leeway: the local models it runs on, and their download.
//!
//! Voice runs four models on this computer: one that hears whether someone is speaking (voice activity), one that
//! writes down what was said (transcription), one that hears when they have finished (end of turn), and one that
//! says replies out loud in talking mode (voice output, Kokoro, which Studio shares). Each comes
//! from its Hugging Face page at a fixed revision, is fetched beside its final name, resumes from what came in after
//! a stop, and is kept only once its SHA-256 matches (see [`cutlass_download::fetch_model`]). They live in Leeway's
//! model folder (`~/.leeway/models/<owner>--<name>/`), next to the tool search model and Studio's models.
//!
//! The download also fetches ONNX Runtime, the library the models run on ([`runtime`]). Nothing downloads until
//! Settings > Voice models turns voice on, and nothing loads until the microphone is first used ([`listen`], with the
//! `engine` feature).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use cutlass_download::{fetch_model, ModelFile};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub mod runtime;
#[cfg(feature = "engine")]
mod engine;
#[cfg(feature = "engine")]
mod echo;
#[cfg(feature = "engine")]
pub mod listen;
#[cfg(feature = "engine")]
pub mod speak;
pub mod words;

// ---- The models ------------------------------------------------------------------------------------------------

/// What a model does in voice input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Job {
    /// Hears whether someone is speaking, so silence is trimmed and pauses are found.
    VoiceActivity,
    /// Writes down what was said.
    Transcription,
    /// Hears whether the speaker has finished their turn.
    EndOfTurn,
    /// Says replies out loud in talking mode.
    VoiceOutput,
}

impl Job {
    pub const ALL: [Job; 4] = [Job::VoiceActivity, Job::Transcription, Job::EndOfTurn, Job::VoiceOutput];
    /// The jobs listening needs.
    pub const HEARING: [Job; 3] = [Job::VoiceActivity, Job::Transcription, Job::EndOfTurn];
}

/// One model voice input can run.
#[derive(Clone, Copy, Debug)]
pub struct VoiceModel {
    /// Its id in settings.
    pub id: &'static str,
    pub job: Job,
    pub name: &'static str,
    pub licence: &'static str,
    /// The files it needs on any computer.
    pub files: &'static [ModelFile],
    /// The files it needs instead when it runs on the GPU (empty: the same files run on both).
    pub gpu_files: &'static [ModelFile],
}

const SILERO_FOLDER: &str = "onnx-community--silero-vad";
#[cfg(test)]
const SILERO_REV: &str = "e71cae966052b992a7eca6b17738916ce0eca4ec";
const PARAKEET_FOLDER: &str = "istupakov--parakeet-tdt-0.6b-v3-onnx";
#[cfg(test)]
const PARAKEET_REV: &str = "12905fe4f1766394867ef901b8ef4673a1f4fe2b";
const COHERE_FOLDER: &str = "LucaR84--cohere-transcribe-2.0-nano-onnx";
#[cfg(test)]
const COHERE_REV: &str = "c6bed306f4e53c4327dc23b1803ef89dc8e66e75";
const SMART_TURN_FOLDER: &str = "pipecat-ai--smart-turn-v3";
#[cfg(test)]
const SMART_TURN_REV: &str = "f766f81d3cfdf7737ac64aad813d91bbfd56bf93";

/// Silero VAD v5 (MIT): 32 ms windows of 16 kHz sound, any language.
pub const SILERO_VAD: VoiceModel = VoiceModel {
    id: "silero-vad-5",
    job: Job::VoiceActivity,
    name: "Silero VAD v5",
    licence: "MIT",
    files: &[ModelFile {
        folder: SILERO_FOLDER,
        file: "model.onnx",
        url: "https://huggingface.co/onnx-community/silero-vad/resolve/e71cae966052b992a7eca6b17738916ce0eca4ec/onnx/model.onnx",
        sha256: "a4a068cd6cf1ea8355b84327595838ca748ec29a25bc91fc82e6c299ccdc5808",
        bytes: 2_243_022,
    }],
    gpu_files: &[],
};

/// Parakeet TDT 0.6B v3 (CC-BY-4.0): English and 24 European languages, found by itself, with punctuation. INT8 on
/// the CPU, which runs FP16 many times slower; FP16 on the GPU.
pub const PARAKEET_V3: VoiceModel = VoiceModel {
    id: "parakeet-tdt-0.6b-v3",
    job: Job::Transcription,
    name: "Parakeet TDT 0.6B v3",
    licence: "CC-BY-4.0",
    files: &[
        ModelFile {
            folder: PARAKEET_FOLDER,
            file: "encoder-model.int8.onnx",
            url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/12905fe4f1766394867ef901b8ef4673a1f4fe2b/encoder-model.int8.onnx",
            sha256: "e8d4ad9e39f32d3fa75d7b688bd125fb9e4e471f84ef633254d8407982c80642",
            bytes: 636_386_400,
        },
        ModelFile {
            folder: PARAKEET_FOLDER,
            file: "decoder_joint-model.int8.onnx",
            url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/12905fe4f1766394867ef901b8ef4673a1f4fe2b/decoder_joint-model.int8.onnx",
            sha256: "f47653b884df8e3ff8fb8153140398c2e3cbc76ef90d1265e2051041e6822c2c",
            bytes: 30_045_854,
        },
        PARAKEET_FEATURES,
        PARAKEET_VOCAB,
        PARAKEET_CONFIG,
    ],
    gpu_files: &[
        ModelFile {
            folder: PARAKEET_FOLDER,
            file: "encoder-model.fp16.onnx",
            url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/12905fe4f1766394867ef901b8ef4673a1f4fe2b/encoder-model.fp16.onnx",
            sha256: "ad144c3745d9f87b6832e8e6cff0dc39f38d6f46e75989cc4c1229e8df235bd9",
            bytes: 1_393_389_769,
        },
        ModelFile {
            folder: PARAKEET_FOLDER,
            file: "decoder_joint-model.fp16.onnx",
            url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/12905fe4f1766394867ef901b8ef4673a1f4fe2b/decoder_joint-model.fp16.onnx",
            sha256: "71908bef686a06e9be1c75479cc9137bd577709ad1384bd197e432c1dc1da583",
            bytes: 72_520_894,
        },
        PARAKEET_FEATURES,
        PARAKEET_VOCAB,
        PARAKEET_CONFIG,
    ],
};

// The parts both of Parakeet's sets share: the features it hears (Cohere's too), its words, its settings.
const PARAKEET_FEATURES: ModelFile = ModelFile {
    folder: PARAKEET_FOLDER,
    file: "nemo128.onnx",
    url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/12905fe4f1766394867ef901b8ef4673a1f4fe2b/nemo128.onnx",
    sha256: "52a876971ab68a567d3654ae5790234601146ca2808381204e00fdc5b99a3c07",
    bytes: 138_778,
};
const PARAKEET_VOCAB: ModelFile = ModelFile {
    folder: PARAKEET_FOLDER,
    file: "vocab.txt",
    url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/12905fe4f1766394867ef901b8ef4673a1f4fe2b/vocab.txt",
    sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
    bytes: 93_939,
};
const PARAKEET_CONFIG: ModelFile = ModelFile {
    folder: PARAKEET_FOLDER,
    file: "config.json",
    url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/12905fe4f1766394867ef901b8ef4673a1f4fe2b/config.json",
    sha256: "eaab520009b972fb278a2ecdadb80661031aac7d14cda8b23b6a89eefe1ddd1c",
    bytes: 221,
};

/// Cohere Transcribe 2.0 Nano (Apache-2.0), INT8: English and 13 other languages (no Indian ones), with
/// punctuation. It hears the same features as Parakeet, so it shares Parakeet's file for them.
pub const COHERE_NANO: VoiceModel = VoiceModel {
    id: "cohere-transcribe-2.0-nano",
    job: Job::Transcription,
    name: "Cohere Transcribe 2.0 Nano",
    licence: "Apache-2.0",
    files: &[
        ModelFile {
            folder: COHERE_FOLDER,
            file: "encoder.int8.onnx",
            url: "https://huggingface.co/LucaR84/cohere-transcribe-2.0-nano-onnx/resolve/c6bed306f4e53c4327dc23b1803ef89dc8e66e75/encoder.int8.onnx",
            sha256: "c54ec078ea63febdd1f10b20676e7233ce9a73b32340e5a1eeaa670d2c1fe3b4",
            bytes: 499_908_005,
        },
        ModelFile {
            folder: COHERE_FOLDER,
            file: "decoder.int8.onnx",
            url: "https://huggingface.co/LucaR84/cohere-transcribe-2.0-nano-onnx/resolve/c6bed306f4e53c4327dc23b1803ef89dc8e66e75/decoder.int8.onnx",
            sha256: "879847ba4a013abeb9273975dfe188e2b21339b85266a8d0c18e62a98b3c8bba",
            bytes: 92_848_685,
        },
        ModelFile {
            folder: COHERE_FOLDER,
            file: "tokenizer.json",
            url: "https://huggingface.co/LucaR84/cohere-transcribe-2.0-nano-onnx/resolve/c6bed306f4e53c4327dc23b1803ef89dc8e66e75/tokenizer.json",
            sha256: "e1d0e811976d86979b8d4320d26b52c626b45588b1d9bb39846613bdb054fee5",
            bytes: 1_816_684,
        },
        PARAKEET_FEATURES,
    ],
    gpu_files: &[],
};

/// Pipecat Smart Turn v3.2 (BSD-2-Clause): hears the end of a turn from the sound, in 23 languages.
pub const SMART_TURN_V3_2: VoiceModel = VoiceModel {
    id: "smart-turn-v3.2",
    job: Job::EndOfTurn,
    name: "Smart Turn v3.2",
    licence: "BSD-2-Clause",
    files: &[ModelFile {
        folder: SMART_TURN_FOLDER,
        file: "smart-turn-v3.2-cpu.onnx",
        url: "https://huggingface.co/pipecat-ai/smart-turn-v3/resolve/f766f81d3cfdf7737ac64aad813d91bbfd56bf93/smart-turn-v3.2-cpu.onnx",
        sha256: "2bb026316b14a660486a75b1733cd3fbab8c2fd0314dc9af7be49f8cca967e4f",
        bytes: 8_679_182,
    }],
    gpu_files: &[ModelFile {
        folder: SMART_TURN_FOLDER,
        file: "smart-turn-v3.2-gpu.onnx",
        url: "https://huggingface.co/pipecat-ai/smart-turn-v3/resolve/f766f81d3cfdf7737ac64aad813d91bbfd56bf93/smart-turn-v3.2-gpu.onnx",
        sha256: "ab8dc64b88713f90b571c15b714bd1330e6c883cad8763dacf65c9376dc539be",
        bytes: 32_411_198,
    }],
};

/// Kokoro 82M (Apache-2.0), with the CMU Pronouncing Dictionary and g2p_en's spelling network for its English: says
/// replies out loud, in the voice picked in settings. Its folder is Studio's too.
pub const KOKORO_82M: VoiceModel = VoiceModel {
    id: "kokoro-82m",
    job: Job::VoiceOutput,
    name: "Kokoro 82M",
    licence: "Apache-2.0",
    files: &[cutlass_voice::catalog::MODEL, cutlass_voice::catalog::DICTIONARY, cutlass_voice::catalog::SPELLING],
    gpu_files: &[],
};

// The revision each Hugging Face address is pinned to, for the test that checks every address names it.
#[cfg(test)]
const REVISIONS: [(&str, &str); 5] = [
    (SILERO_FOLDER, SILERO_REV),
    (PARAKEET_FOLDER, PARAKEET_REV),
    (COHERE_FOLDER, COHERE_REV),
    (SMART_TURN_FOLDER, SMART_TURN_REV),
    (cutlass_voice::catalog::FOLDER, "f3ff3571791e39611d31c381e3a41a3af07b4987"),
];

/// Every model voice knows, the default for each job first.
pub const MODELS: &[VoiceModel] = &[SILERO_VAD, PARAKEET_V3, COHERE_NANO, SMART_TURN_V3_2, KOKORO_82M];

/// The model with `id`.
pub fn model(id: &str) -> Option<&'static VoiceModel> {
    MODELS.iter().find(|m| m.id == id)
}

/// The models that can do `job`, the default first.
pub fn models_for(job: Job) -> impl Iterator<Item = &'static VoiceModel> {
    MODELS.iter().filter(move |m| m.job == job)
}

// ---- Settings --------------------------------------------------------------------------------------------------

/// Where the models run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOn {
    #[default]
    Cpu,
    /// CoreML on a Mac, DirectML on Windows, CUDA on Linux with an NVIDIA card; the CPU if that fails to load.
    Gpu,
}

/// Settings > Voice models.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Voice input is on: its models are downloaded, and the microphone can use them.
    pub enabled: bool,
    pub run_on: RunOn,
    pub voice_activity: String,
    pub transcription: String,
    pub end_of_turn: String,
    pub voice_output: String,
    /// The voice replies are said in (one of Kokoro's, by id).
    pub voice: String,
    /// Seconds of quiet after the end of a turn before the message is sent (1 to 3).
    pub wait_secs: u8,
    /// The keys that start talking to the primary bot from anywhere, as an accelerator (`CmdOrCtrl+Shift+L`); empty
    /// for none.
    pub talk_shortcut: String,
    /// How the island looks: one of [`PANEL_STYLES`].
    pub panel_style: String,
    /// Where the island opens on the screen under the pointer: one of [`PANEL_PLACES`].
    pub panel_place: String,
}

/// The keys that start talking to the primary bot, until changed in Settings > Voice models.
pub const TALK_SHORTCUT: &str = "CmdOrCtrl+Shift+L";

/// The island's looks: joined to the screen's edge like the notch, a floating rounded panel in the app's theme, or a
/// small dot that grows into a panel when the reply comes.
pub const PANEL_STYLES: [&str; 3] = ["notch", "rounded", "dot"];
/// Where the island opens: at the top in the middle, at the top on the right, or at the bottom in the middle, above
/// the taskbar or dock.
pub const PANEL_PLACES: [&str; 3] = ["top-centre", "top-right", "bottom-centre"];

/// The island's look until one is picked: the notch on a Mac, a rounded panel elsewhere.
pub fn default_panel_style() -> &'static str {
    if cfg!(target_os = "macos") { "notch" } else { "rounded" }
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            enabled: false,
            run_on: RunOn::Cpu,
            voice_activity: SILERO_VAD.id.into(),
            transcription: PARAKEET_V3.id.into(),
            end_of_turn: SMART_TURN_V3_2.id.into(),
            voice_output: KOKORO_82M.id.into(),
            voice: cutlass_voice::catalog::VOICES[0].id.into(),
            wait_secs: 2,
            talk_shortcut: TALK_SHORTCUT.into(),
            panel_style: default_panel_style().into(),
            panel_place: PANEL_PLACES[0].into(),
        }
    }
}

impl Prefs {
    /// The model picked for `job`, or the default when the pick isn't one voice input knows.
    pub fn picked(&self, job: Job) -> &'static VoiceModel {
        let id = match job {
            Job::VoiceActivity => &self.voice_activity,
            Job::Transcription => &self.transcription,
            Job::EndOfTurn => &self.end_of_turn,
            Job::VoiceOutput => &self.voice_output,
        };
        model(id).filter(|m| m.job == job).or_else(|| models_for(job).next()).expect("every job has a model")
    }

    /// Unknown picks replaced by each job's default.
    pub fn normalized(mut self) -> Prefs {
        self.voice_activity = self.picked(Job::VoiceActivity).id.into();
        self.transcription = self.picked(Job::Transcription).id.into();
        self.end_of_turn = self.picked(Job::EndOfTurn).id.into();
        self.voice_output = self.picked(Job::VoiceOutput).id.into();
        self.voice = cutlass_voice::catalog::voice(&self.voice).id.into();
        self.wait_secs = self.wait_secs.clamp(1, 3);
        self.talk_shortcut = self.talk_shortcut.trim().to_string();
        if !PANEL_STYLES.contains(&self.panel_style.as_str()) {
            self.panel_style = default_panel_style().into();
        }
        if !PANEL_PLACES.contains(&self.panel_place.as_str()) {
            self.panel_place = PANEL_PLACES[0].into();
        }
        self
    }

    /// Whether the models run on the GPU: picked, and on a Mac, the one place they can (CoreML). Elsewhere the
    /// downloaded ONNX Runtime has only the CPU, so the CPU's files are the ones to fetch.
    pub fn on_gpu(&self) -> bool {
        self.run_on == RunOn::Gpu && cfg!(target_os = "macos")
    }

    /// The files these settings need on disk.
    pub fn files(&self) -> Vec<&'static ModelFile> {
        let mut out = self.files_for(&Job::ALL);
        out.push(&cutlass_voice::catalog::voice(&self.voice).file);
        out
    }

    /// The files the picked models for `jobs` need.
    fn files_for(&self, jobs: &[Job]) -> Vec<&'static ModelFile> {
        jobs.iter()
            .flat_map(|j| {
                let m = self.picked(*j);
                if self.on_gpu() && !m.gpu_files.is_empty() {
                    m.gpu_files.iter()
                } else {
                    m.files.iter()
                }
            })
            .collect()
    }
}

// ---- On disk ---------------------------------------------------------------------------------------------------

/// Where `file` lives in the model folder `models`.
pub fn path_of(models: &Path, file: &ModelFile) -> PathBuf {
    models.join(file.folder).join(file.file)
}

/// Whether `file` is whole in `models`. Its checksum was checked when it came in; here only its size is.
pub fn present(models: &Path, file: &ModelFile) -> bool {
    std::fs::metadata(path_of(models, file)).is_ok_and(|m| m.is_file() && m.len() == file.bytes)
}

/// Every file voice input knows, each once.
fn all_files() -> Vec<&'static ModelFile> {
    let mut out: Vec<&'static ModelFile> = vec![];
    for f in MODELS.iter().flat_map(|m| m.files.iter().chain(m.gpu_files)) {
        if !out.iter().any(|o| o.folder == f.folder && o.file == f.file) {
            out.push(f);
        }
    }
    out
}

/// Voice input's folders in the model folder: one per model, and ONNX Runtime's.
fn folders() -> Vec<&'static str> {
    let mut out: Vec<&str> = all_files().iter().map(|f| f.folder).collect();
    out.dedup();
    out.push(runtime::FOLDER);
    out.push(COREML_CACHE);
    out
}

/// The folder in `models` where CoreML keeps the models it compiled on a Mac, so they're compiled once, not on
/// every load. Deleting voice's files deletes it too.
pub const COREML_CACHE: &str = "leeway--coreml-cache";

/// What `prefs` still needs to download into `models`: the picked models' missing files, and ONNX Runtime's archive
/// while its library isn't unpacked.
pub fn needed(models: &Path, prefs: &Prefs) -> Vec<&'static ModelFile> {
    let mut out: Vec<&'static ModelFile> = prefs.files().into_iter().filter(|f| !present(models, f)).collect();
    if let Some(r) = runtime::for_this_computer().filter(|r| !runtime::present(models, r)) {
        out.push(&r.archive);
    }
    out
}

/// Whether everything `prefs` needs is on disk.
pub fn ready(models: &Path, prefs: &Prefs) -> bool {
    runtime::for_this_computer().is_some() && needed(models, prefs).is_empty()
}

/// Whether what listening needs is on disk: the three models that hear, and ONNX Runtime.
pub fn hears(models: &Path, prefs: &Prefs) -> bool {
    runtime::for_this_computer().is_some_and(|r| runtime::present(models, r))
        && prefs.files_for(&Job::HEARING).iter().all(|f| present(models, f))
}

/// Whether what saying replies needs is on disk: the voice model and the picked voice.
pub fn speaks(models: &Path, prefs: &Prefs) -> bool {
    let voice = &cutlass_voice::catalog::voice(&prefs.voice).file;
    prefs.files_for(&[Job::VoiceOutput]).into_iter().chain([voice]).all(|f| present(models, f))
}

/// Bytes voice input's files take in `models`, partial downloads included.
pub fn bytes_on_disk(models: &Path) -> u64 {
    folders()
        .iter()
        .filter_map(|f| std::fs::read_dir(models.join(f)).ok())
        .flatten()
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

/// Delete voice input's files from `models`, partial downloads included. Other models in the folder stay. Refused
/// while a download runs.
pub fn delete(models: &Path) -> Result<(), String> {
    if state().running {
        return Err("The voice models are downloading; turn voice off first".into());
    }
    #[cfg(feature = "engine")]
    {
        listen::unload();
        speak::unload();
    }
    for folder in folders() {
        let dir = models.join(folder);
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| format!("Couldn't delete {}: {e}", dir.display()))?;
        }
    }
    if let Ok(mut s) = shared().lock() {
        s.error = None;
        s.fraction = 0.0;
    }
    Ok(())
}

// ---- The download ----------------------------------------------------------------------------------------------

/// The download of the voice models: running, or how the last one ended.
#[derive(Clone, Debug, Default)]
pub struct Download {
    pub running: bool,
    /// How much of the set is in, 0 to 1.
    pub fraction: f32,
    /// Why the last download stopped, when it failed.
    pub error: Option<String>,
    cancel: Arc<AtomicBool>,
}

fn shared() -> &'static Mutex<Download> {
    static DOWNLOAD: OnceLock<Mutex<Download>> = OnceLock::new();
    DOWNLOAD.get_or_init(|| Mutex::new(Download::default()))
}

/// The download as it stands.
pub fn state() -> Download {
    shared().lock().map(|d| d.clone()).unwrap_or_default()
}

/// Free space where `path` is, or in the nearest folder above it that exists.
fn free_space(path: &Path) -> Option<u64> {
    let mut p = Some(path);
    while let Some(dir) = p {
        if dir.exists() {
            return fs4::available_space(dir).ok();
        }
        p = dir.parent();
    }
    None
}

/// Bytes of the `files` not yet in, and whether `free` bytes leave room for them plus a tenth. A partial file counts
/// as not in: the download sets its full length up front, so its size says nothing of what came in.
pub fn room_for(files: &[&ModelFile], models: &Path, free: u64) -> Result<u64, String> {
    let missing: u64 = files.iter().filter(|f| !present(models, f)).map(|f| f.bytes).sum();
    let needed = missing + missing / 10;
    if needed > free {
        return Err(format!(
            "The voice models need {} free, and there is {} free",
            human_bytes(needed),
            human_bytes(free)
        ));
    }
    Ok(missing)
}

/// Bytes as Settings shows them: "650 MB".
pub fn human_bytes(b: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    let mb = b as f64 / MB;
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else if mb >= 10.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{mb:.1} MB")
    }
}

/// Start downloading the files `prefs` needs into `models`, on a thread of its own, unless they are all in or a
/// download is running. [`state`] says how it goes, and keeps the error when it can't start.
pub fn start(models: &Path, prefs: &Prefs) -> Result<(), String> {
    begin(models, prefs).inspect_err(|e| {
        if let Ok(mut s) = shared().lock() {
            s.error = Some(e.clone());
        }
    })
}

fn begin(models: &Path, prefs: &Prefs) -> Result<(), String> {
    if runtime::for_this_computer().is_none() {
        return Err("Voice input doesn't run on this kind of computer".into());
    }
    let files = needed(models, prefs);
    if files.is_empty() {
        return Ok(());
    }
    if state().running {
        return Ok(());
    }
    let free = free_space(models).unwrap_or(u64::MAX);
    room_for(&files, models, free)?;
    std::fs::create_dir_all(models).map_err(|e| format!("Couldn't make {}: {e}", models.display()))?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut s = shared().lock().map_err(|e| e.to_string())?;
        if s.running {
            return Ok(());
        }
        *s = Download { running: true, fraction: 0.0, error: None, cancel: cancel.clone() };
    }
    let models = models.to_path_buf();
    let total: u64 = files.iter().map(|f| f.bytes).sum::<u64>().max(1);
    std::thread::Builder::new()
        .name("leeway-voice-download".into())
        .spawn(move || {
            let set = |f: &dyn Fn(&mut Download)| {
                if let Ok(mut s) = shared().lock() {
                    f(&mut s);
                }
            };
            let cancelled = || cancel.load(Ordering::SeqCst);
            let mut done: u64 = 0;
            let mut error = None;
            for file in &files {
                if present(&models, file) {
                    done += file.bytes;
                    continue;
                }
                let before = done;
                let fraction = |f: f32| {
                    let now = before as f64 + f.clamp(0.0, 1.0) as f64 * file.bytes as f64;
                    set(&|d| d.fraction = (now / total as f64) as f32);
                };
                if let Err(e) = fetch_model(file, &models, &cancelled, &fraction) {
                    if !cancelled() {
                        error = Some(format!("Couldn't download {}: {e}", file.file));
                    }
                    break;
                }
                if file.folder == runtime::FOLDER {
                    if let Err(e) = runtime::for_this_computer().map_or(Ok(()), |r| runtime::unpack(&models, r)) {
                        error = Some(e);
                        break;
                    }
                }
                done += file.bytes;
            }
            set(&|d| {
                d.running = false;
                d.error = error.clone();
                if error.is_none() && !cancelled() {
                    d.fraction = 1.0;
                }
            });
        })
        .map_err(|e| format!("Couldn't start the download: {e}"))?;
    Ok(())
}

/// Stop the download, if one is running. What came in stays, and the next download continues from it.
pub fn cancel() {
    if let Ok(s) = shared().lock() {
        s.cancel.store(true, Ordering::SeqCst);
    }
}

/// Settings were saved: download what voice needs when it is on; when it is off, stop a download and let go of the
/// microphone and the models.
pub fn apply(models: &Path, prefs: &Prefs) -> Result<(), String> {
    #[cfg(feature = "engine")]
    listen::settings_changed(prefs);
    if prefs.enabled {
        start(models, prefs)
    } else {
        cancel();
        Ok(())
    }
}

// ---- For the window --------------------------------------------------------------------------------------------

/// Whether `id` names one of the voices spoken replies can be said in.
pub fn is_voice(id: &str) -> bool {
    cutlass_voice::catalog::VOICES.iter().any(|v| v.id == id)
}

/// What Settings > Voice models shows: the choices for each job, whether the picked set is on disk, its size, what
/// voice's files take on disk, and the download.
pub fn status(models: &Path, prefs: &Prefs) -> Value {
    let files = prefs.files();
    let d = state();
    let jobs: Vec<Value> = Job::ALL
        .iter()
        .map(|j| {
            json!({
                "job": j,
                "picked": prefs.picked(*j).id,
                "choices": models_for(*j).map(|m| json!({"id": m.id, "name": m.name, "licence": m.licence})).collect::<Vec<_>>(),
            })
        })
        .collect();
    let runtime_bytes = runtime::for_this_computer().map_or(0, |r| r.archive.bytes);
    let voices: Vec<Value> = cutlass_voice::catalog::VOICES
        .iter()
        .map(|v| json!({"id": v.id, "name": format!("{} ({:?} {})", v.name, v.accent, v.kind.to_lowercase())}))
        .collect();
    json!({
        "ready": ready(models, prefs),
        "hears": hears(models, prefs),
        "speaks": speaks(models, prefs),
        "voices": voices,
        // This build has the microphone (the desktop app does, the command-line program's server doesn't).
        "listen": cfg!(feature = "engine"),
        "download_bytes": files.iter().map(|f| f.bytes).sum::<u64>() + runtime_bytes,
        "on_disk_bytes": bytes_on_disk(models),
        "jobs": jobs,
        "download": {"running": d.running, "fraction": d.fraction, "error": d.error},
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_is_pinned() {
        for f in all_files() {
            assert_eq!(f.sha256.len(), 64, "{}", f.file);
            // Kokoro's dictionary and spelling network come from GitHub, each at a fixed commit.
            if f.url.starts_with("https://raw.githubusercontent.com/") {
                assert_eq!(f.folder, cutlass_voice::catalog::FOLDER);
                continue;
            }
            assert!(f.url.starts_with("https://huggingface.co/"), "{}", f.url);
            let rev = REVISIONS.iter().find(|(folder, _)| *folder == f.folder).expect("a revision for each folder").1;
            assert!(f.url.contains(&format!("/resolve/{rev}/")), "{} is at another revision", f.url);
            assert!(!f.file.contains('/'), "{} lands in the model's own folder", f.file);
        }
        assert_eq!(REVISIONS.len(), 5);
    }

    #[test]
    fn picks_fall_back_and_gpu_swaps_files() {
        let p = Prefs { transcription: "nothing-like-it".into(), ..Prefs::default() };
        assert_eq!(p.picked(Job::Transcription).id, PARAKEET_V3.id);
        assert_eq!(p.clone().normalized().transcription, PARAKEET_V3.id);
        let cpu: Vec<&str> = p.files().iter().map(|f| f.file).collect();
        assert!(cpu.contains(&"smart-turn-v3.2-cpu.onnx"));
        assert!(cpu.contains(&"encoder-model.int8.onnx") && !cpu.contains(&"encoder-model.fp16.onnx"));
        // The GPU's files on a Mac, where CoreML runs them; elsewhere the CPU runs every model, so the CPU's files.
        let gpu: Vec<&str> = Prefs { run_on: RunOn::Gpu, ..p }.files().iter().map(|f| f.file).collect();
        let mac = cfg!(target_os = "macos");
        assert_eq!(gpu.contains(&"smart-turn-v3.2-gpu.onnx"), mac);
        assert_eq!(gpu.contains(&"smart-turn-v3.2-cpu.onnx"), !mac);
        assert_eq!(gpu.contains(&"encoder-model.fp16.onnx"), mac);
        assert_eq!(gpu.contains(&"decoder_joint-model.fp16.onnx"), mac);
        assert_eq!(gpu.contains(&"encoder-model.int8.onnx"), !mac);
        assert!(gpu.contains(&"nemo128.onnx") && gpu.contains(&"vocab.txt"));
        // About 646 MB to listen on the CPU, and 320 MB more to speak.
        let hearing: u64 = Prefs::default().files_for(&Job::HEARING).iter().map(|f| f.bytes).sum();
        assert_eq!(human_bytes(hearing), "646 MB");
        let total: u64 = Prefs::default().files().iter().map(|f| f.bytes).sum();
        assert_eq!(human_bytes(total), "965 MB");
        // Cohere Transcribe can be picked; it reads its features with Parakeet's file and has no GPU set.
        let cohere = Prefs { transcription: COHERE_NANO.id.into(), run_on: RunOn::Gpu, ..Prefs::default() };
        assert_eq!(cohere.picked(Job::Transcription).id, COHERE_NANO.id);
        assert!(models_for(Job::Transcription).any(|m| m.id == COHERE_NANO.id));
        let heard: Vec<&str> = cohere.files_for(&[Job::Transcription]).iter().map(|f| f.file).collect();
        assert_eq!(heard, ["encoder.int8.onnx", "decoder.int8.onnx", "tokenizer.json", "nemo128.onnx"]);
        let transcribing: u64 = cohere.files_for(&[Job::Transcription]).iter().map(|f| f.bytes).sum();
        assert_eq!(human_bytes(transcribing), "567 MB");
        // Each set also fetches ONNX Runtime while its library isn't unpacked.
        let dir = tempfile::tempdir().unwrap();
        if let Some(r) = runtime::for_this_computer() {
            let n = needed(dir.path(), &Prefs::default());
            assert_eq!(n.len(), Prefs::default().files().len() + 1);
            assert_eq!(n.last().unwrap().file, r.archive.file);
        }
    }

    #[test]
    fn room_counts_what_is_still_to_come() {
        let dir = tempfile::tempdir().unwrap();
        let files = Prefs::default().files();
        let total: u64 = files.iter().map(|f| f.bytes).sum();
        assert_eq!(room_for(&files, dir.path(), u64::MAX), Ok(total));
        assert!(room_for(&files, dir.path(), total).is_err(), "a tenth more is kept free");
        // A whole file counts as in, a partial one doesn't.
        let vad = &SILERO_VAD.files[0];
        std::fs::create_dir_all(dir.path().join(vad.folder)).unwrap();
        std::fs::write(path_of(dir.path(), vad), vec![0u8; vad.bytes as usize]).unwrap();
        let enc = &PARAKEET_V3.files[0];
        std::fs::create_dir_all(dir.path().join(enc.folder)).unwrap();
        std::fs::write(dir.path().join(enc.folder).join(format!("{}.partial", enc.file)), vec![0u8; 1000]).unwrap();
        assert_eq!(room_for(&files, dir.path(), u64::MAX), Ok(total - vad.bytes));
        assert_eq!(bytes_on_disk(dir.path()), vad.bytes + 1000);
        // Delete takes voice's folders and leaves the rest.
        std::fs::create_dir_all(dir.path().join("minishlab--potion")).unwrap();
        delete(dir.path()).unwrap();
        assert_eq!(bytes_on_disk(dir.path()), 0);
        assert!(dir.path().join("minishlab--potion").exists());
    }

    #[test]
    fn status_lists_each_job() {
        let dir = tempfile::tempdir().unwrap();
        let s = status(dir.path(), &Prefs::default());
        assert_eq!(s["ready"], false);
        assert_eq!(s["jobs"].as_array().unwrap().len(), 4);
        assert_eq!(s["jobs"][3]["picked"], KOKORO_82M.id);
        assert_eq!(s["voices"][0]["id"], "af_heart");
        assert_eq!(s["voices"][0]["name"], "Heart (American female)");
        assert!(is_voice("af_bella"));
        assert!(!is_voice("nobody"));
        assert_eq!(s["hears"], false);
        assert_eq!(s["jobs"][1]["picked"], PARAKEET_V3.id);
        assert_eq!(s["jobs"][2]["job"], "end_of_turn");
    }

    #[test]
    fn panel_picks_fall_back() {
        let p = Prefs { panel_style: "square".into(), panel_place: "left".into(), ..Prefs::default() }.normalized();
        assert_eq!(p.panel_style, default_panel_style());
        assert_eq!(p.panel_place, "top-centre");
        let p = Prefs { panel_style: "dot".into(), panel_place: "bottom-centre".into(), ..Prefs::default() }.normalized();
        assert_eq!((p.panel_style.as_str(), p.panel_place.as_str()), ("dot", "bottom-centre"));
        // Settings saved before these existed read as the defaults.
        let old: Prefs = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert_eq!(old.panel_place, "top-centre");
    }
}
