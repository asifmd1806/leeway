//! What Cutlass's agent tools call on: the player, media probes, export and the rest, for an edit Studio holds with
//! no window. Each tool call sees the edit's draft as it stood when the call began ([`State::draft`]).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use cutlass_agent::{
    ApprovalAction, Approver, Catalog, Export, ExportAsk, Frame, HearAsk, McpError, McpTransport, Media, MediaInfo,
    Packages, Picture, Player, Sandbox, SandboxError, SoundAsk, Speech, TrackAsk, Tracking,
};
use cutlass_codec::{CodecId, ContainerId};
use cutlass_encode::EncodeFactory;
use cutlass_eval::ReaderFactory;
use cutlass_export::{AudioExport, ExportRequest, MovieSources, ProresProfile};
use cutlass_model::{Draft, FrameRate, Micros, SegmentId, TimeRange, TrackPath};
use cutlass_render::Renderer;

use crate::fonts::FaceTable;

/// What one open edit's tools share.
pub struct State {
    /// The edit's folder, where relative media paths start.
    pub root: PathBuf,
    /// The draft as it stood when the running call began.
    pub draft: Draft,
    /// Where a `.png` export and a look with no time draw.
    pub playhead: Micros,
    pub readers: ReaderFactory,
    pub encoders: EncodeFactory,
    pub face: Arc<FaceTable>,
    /// The GPU that draws every frame, or None to draw on the CPU (see [`crate::render`]).
    pub gpu: Option<Arc<Renderer>>,
    /// Said with each picture and export: the GPU was chosen and there is none. Empty otherwise.
    pub render_note: String,
    /// The one file the running call may replace (the person's tool call said so).
    pub may_replace: Option<PathBuf>,
    /// The picture the last look drew, as JPEG, until it is taken.
    pub looked: Option<Vec<u8>>,
    /// Finished exports: job id → what they wrote, or why they failed.
    pub exports: BTreeMap<String, Result<String, String>>,
    next_export: u32,
}

pub type Shared = Rc<RefCell<State>>;

impl State {
    pub fn new(
        root: &Path,
        draft: Draft,
        readers: ReaderFactory,
        encoders: EncodeFactory,
        face: Arc<FaceTable>,
    ) -> State {
        State {
            root: root.to_path_buf(),
            draft,
            playhead: Micros(0),
            readers,
            encoders,
            face,
            gpu: None,
            render_note: String::new(),
            may_replace: None,
            looked: None,
            exports: BTreeMap::new(),
            next_export: 1,
        }
    }

    /// What draws `range`: the GPU when it draws; on the CPU, a software GPU when `range` has effect clips and one
    /// is installed; else nothing, and Cutlass's software renderer draws.
    pub(crate) fn renderer_for(&self, range: &TimeRange) -> Option<Arc<Renderer>> {
        if let Some(gpu) = &self.gpu {
            return Some(Arc::clone(gpu));
        }
        if cutlass_eval::recipe_effect_clips(&self.draft, range).is_empty() {
            return None;
        }
        crate::render::software().ok()
    }

    pub(crate) fn sources<'a>(&'a self, renderer: Option<&'a Renderer>) -> MovieSources<'a> {
        MovieSources {
            draft: &self.draft,
            root: Some(&self.root),
            readers: &self.readers,
            fonts: &*self.face,
            renderer,
            encoders: &self.encoders,
        }
    }

    /// What a picture of `range` leaves out: the effect clips there, when nothing can draw them.
    pub(crate) fn left_out(&self, range: &TimeRange) -> String {
        if self.gpu.is_some() {
            return String::new();
        }
        let clips = cutlass_eval::recipe_effect_clips(&self.draft, range);
        if clips.is_empty() {
            return String::new();
        }
        let Err(why) = crate::render::software() else { return String::new() };
        let names: Vec<&str> = clips.iter().map(SegmentId::as_str).collect();
        let n =
            if clips.len() == 1 { "1 effect clip is".to_string() } else { format!("{} effect clips are", clips.len()) };
        format!("{n} not in the picture ({}): effects need a GPU, and {why}", names.join(", "))
    }

    /// Everything to say with a picture of `range`: where it was drawn when that isn't where the person chose, and
    /// what it leaves out.
    pub(crate) fn picture_note(&self, range: &TimeRange) -> String {
        [self.render_note.clone(), self.left_out(range)]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(". ")
    }

    /// Where the cut ends: the stored length can lag the clips.
    fn cut_end(&self) -> i64 {
        let mut end = self.draft.duration.0;
        for track in &self.draft.tracks {
            for segment in &track.segments {
                end = end.max(segment.target.end().0);
            }
        }
        end.max(0)
    }
}

/// The tools' host on one edit.
#[derive(Clone)]
pub struct Host(pub Shared);

const NO_SCREEN: &str =
    "Studio plays an edit in its Edit panel; player_seek moves the playhead that player_look and a .png export draw";

impl Player for Host {
    fn seek(&mut self, time_us: i64) -> Result<(), String> {
        if time_us < 0 {
            return Err("the time is before the start".into());
        }
        self.0.borrow_mut().playhead = Micros(time_us);
        Ok(())
    }

    fn play(&mut self) -> Result<(), String> {
        Err(NO_SCREEN.into())
    }

    fn pause(&mut self) -> Result<(), String> {
        Err(NO_SCREEN.into())
    }

    fn look(&mut self, time_us: Option<i64>, short_side: Option<u32>) -> Result<Frame, String> {
        let mut state = self.0.borrow_mut();
        let time = time_us.map_or(state.playhead, Micros);
        let range = TimeRange::new(time.0, 1);
        let missing = state.picture_note(&range);
        let renderer = state.renderer_for(&range);
        let (width, height, jpeg) = cutlass_export::look_picture(&state.sources(renderer.as_deref()), time, short_side)
            .map_err(|e| e.to_string())?;
        let picture = Picture::jpeg(&jpeg);
        state.looked = Some(jpeg);
        Ok(Frame { time_us: time.0, width, height, picture, missing })
    }
}

/// Reads a file's header for its length, size and streams.
pub struct Probe;

impl Media for Probe {
    fn probe(&mut self, path: &str) -> Result<MediaInfo, String> {
        match cutlass_probe::probe(Path::new(path)).map_err(|e| format!("{path}: {e}"))? {
            cutlass_probe::Probed::Video { meta, width, height, duration, has_audio } => {
                let mut streams = vec!["video".to_owned()];
                if has_audio {
                    streams.push("audio".to_owned());
                }
                Ok(MediaInfo { kind: meta.as_str().to_owned(), duration_us: duration, width, height, streams })
            }
            cutlass_probe::Probed::Audio { duration } => Ok(MediaInfo {
                kind: cutlass_model::MetaType::Music.as_str().to_owned(),
                duration_us: duration,
                width: 0,
                height: 0,
                streams: vec!["audio".to_owned()],
            }),
        }
    }
}

const NO_SPEECH: &str = "Studio has no speech or voice model set up yet";

impl Speech for Host {
    fn start(&mut self, _ask: &HearAsk) -> Result<String, String> {
        Err(NO_SPEECH.into())
    }

    fn poll(&mut self, _job_id: &str) -> Result<Option<String>, String> {
        Err(NO_SPEECH.into())
    }

    /// Measures the clip before it answers, as Normalize loudness does.
    fn loudness(&mut self, segment_id: &SegmentId) -> Result<f64, String> {
        let state = self.0.borrow();
        cutlass_export::clip_loudness(&state.draft, segment_id, &state.readers, Some(&state.root))
            .map_err(|e| e.to_string())
    }
}

impl Tracking for Host {
    fn start(&mut self, _ask: &TrackAsk) -> Result<String, String> {
        Err("Studio does not track motion yet".into())
    }

    fn poll(&mut self, _job_id: &str) -> Result<Option<TrackPath>, String> {
        Err("Studio does not track motion yet".into())
    }

    fn clip_path(&self, _draft: &Draft, _clip: &SegmentId, _path: &TrackPath) -> Option<TrackPath> {
        None
    }
}

impl Export for Host {
    /// Writes the file before it answers: a `.png` is the frame at the playhead, a `.mp4`, `.mov` or `.m4v` the
    /// whole edit as H.264 with AAC sound, at the size asked or the canvas's own. An existing file is replaced only
    /// when the call said so.
    fn start(&mut self, ask: &ExportAsk) -> Result<String, String> {
        let path = PathBuf::from(ask.path.trim());
        if ask.path.trim().is_empty() {
            return Err("name the file to export to".into());
        }
        if path.is_dir() {
            return Err(format!("{} is a folder", path.display()));
        }
        let mut state = self.0.borrow_mut();
        if path.exists() && state.may_replace.as_deref() != Some(path.as_path()) {
            return Err(format!("{} already exists; export to another file, or replace it", path.display()));
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("making {}: {e}", parent.display()))?;
        }
        let png = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"));
        let written = if png { write_png(&state, &path) } else { write_movie(&state, ask, &path) };
        if written.is_ok() {
            let (_, loudness) = ask.sound.over(&state.draft.mastering);
            remember_export(&state.root, &path, if png { None } else { loudness });
        }
        let id = format!("export-{}", state.next_export);
        state.next_export += 1;
        state.exports.insert(id.clone(), written.clone());
        written.map(|_| id)
    }

    fn poll(&mut self, job_id: &str) -> Result<Option<String>, String> {
        match self.0.borrow().exports.get(job_id) {
            Some(Ok(wrote)) => Ok(Some(wrote.clone())),
            Some(Err(why)) => Err(why.clone()),
            None => Err(format!("no export {job_id}; export_start names its job")),
        }
    }

    fn measure(&mut self, sound: &SoundAsk) -> Result<String, String> {
        let state = self.0.borrow();
        let (ceiling, loudness) = sound.over(&state.draft.mastering);
        let range = TimeRange::new(0, state.cut_end());
        let read = |ceiling, loudness| {
            let request = cutlass_export::mix_request(&state.draft, range.clone(), audio(ceiling, loudness));
            let audio = cutlass_export::file_audio(&state.readers, &state.draft, Some(&state.root));
            cutlass_export::measure_sound(&state.draft, &request, audio, None).map_err(|e| e.to_string())
        };
        let raw = read(None, None)?;
        let mastered = read(ceiling, loudness)?;
        let target = match loudness {
            Some(t) => format!("{:+.1} dB to {t:.1} LUFS", mastered.gain_db),
            None => "no loudness target".into(),
        };
        let limiter = match ceiling {
            Some(c) => format!("limiter at {c:.1} dBTP"),
            None => "limiter off".into(),
        };
        Ok(format!(
            "loudness of the whole mix ({:.1} s). As it sums: {}. As the export masters it ({target}, then the {limiter}): {}",
            raw.levels.seconds,
            levels(&raw.levels),
            levels(&mastered.levels)
        ))
    }
}

fn levels(l: &cutlass_export::Levels) -> String {
    let integrated = match l.integrated {
        Some(v) if v.is_finite() => format!("integrated {v:.1} LUFS"),
        Some(_) => "silent".into(),
        None if l.seconds < 0.4 => "integrated: too short to read".into(),
        None => "integrated: silent".into(),
    };
    let db = |peak: f64| if peak > 0.0 { format!("{:+.1}", 20.0 * peak.log10()) } else { "-inf".into() };
    let over = if l.over > 0 { format!(", {} samples past full scale", l.over) } else { String::new() };
    format!("{integrated}, true peak {} dBTP, sample peak {} dBFS{over}", db(l.true_peak), db(l.sample_peak))
}

/// AAC stereo at 48 kHz, mastered with `ceiling` and `loudness`.
fn audio(ceiling: Option<f32>, loudness: Option<f32>) -> AudioExport {
    AudioExport { codec: CodecId::Aac, bitrate: 192_000, sample_rate: 48_000, channels: 2, ceiling, loudness }
}

fn wrote(state: &State, path: &Path, range: &TimeRange) -> String {
    let mut text = match state.left_out(range) {
        missing if missing.is_empty() => format!("wrote {}", path.display()),
        missing => format!("wrote {}, but {missing}", path.display()),
    };
    if !state.render_note.is_empty() {
        text = format!("{text}. {}", state.render_note);
    }
    text
}

fn write_png(state: &State, path: &Path) -> Result<String, String> {
    let range = TimeRange::new(state.playhead.0, 1);
    let renderer = state.renderer_for(&range);
    cutlass_export::write_still(
        &state.sources(renderer.as_deref()),
        state.playhead,
        cutlass_export::StillFormat::Png,
        path,
    )
    .map_err(|e| e.to_string())?;
    Ok(wrote(state, path, &TimeRange::new(state.playhead.0, 1)))
}

/// The file in an edit's folder that lists what was exported from it, for the Exports panel.
pub const EXPORTS_RECORD: &str = "leeway-exports.json";

/// Notes in the edit's folder that `file` was exported from it, with the loudness it was mastered to.
fn remember_export(edit: &Path, file: &Path, loudness: Option<f32>) {
    let record = edit.join(EXPORTS_RECORD);
    let mut list: Vec<serde_json::Value> =
        std::fs::read(&record).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    list.retain(|e| e.get("file").and_then(|f| f.as_str()) != Some(&*file.to_string_lossy()));
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    list.push(serde_json::json!({"file": file.to_string_lossy(), "at": at, "lufs": loudness}));
    if let Ok(text) = serde_json::to_vec_pretty(&list) {
        let _ = std::fs::write(&record, text);
    }
}

/// Movies being written: file → (the edit's folder, how far along).
static RUNNING: std::sync::Mutex<BTreeMap<PathBuf, (PathBuf, f32)>> = std::sync::Mutex::new(BTreeMap::new());

pub(crate) fn running() -> Vec<(PathBuf, PathBuf, f32)> {
    RUNNING.lock().map(|r| r.iter().map(|(f, (e, d))| (f.clone(), e.clone(), *d)).collect()).unwrap_or_default()
}

/// Keeps `path` in [`RUNNING`] while it is written.
struct Writing(PathBuf);

impl Writing {
    fn start(path: &Path, edit: &Path) -> Writing {
        if let Ok(mut r) = RUNNING.lock() {
            r.insert(path.to_path_buf(), (edit.to_path_buf(), 0.0));
        }
        Writing(path.to_path_buf())
    }

    fn at(&self, done: u64, total: u64) {
        if let Ok(mut r) = RUNNING.lock() {
            if let Some(entry) = r.get_mut(&self.0) {
                entry.1 = if total == 0 { 0.0 } else { (done as f64 / total as f64).clamp(0.0, 1.0) as f32 };
            }
        }
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        if let Ok(mut r) = RUNNING.lock() {
            r.remove(&self.0);
        }
    }
}

fn write_movie(state: &State, ask: &ExportAsk, path: &Path) -> Result<String, String> {
    let format = cutlass_export::MovieFormat::of_path(path).ok_or("a movie is written as .mp4, .mov or .m4v")?;
    let canvas = &state.draft.canvas_config;
    let short_side = ask.short_side.unwrap_or_else(|| cutlass_export::canvas_short_side(canvas.width, canvas.height));
    let end = state.cut_end();
    if end <= 0 {
        return Err("the edit is empty: add a clip before exporting a movie".into());
    }
    let (ceiling, loudness) = ask.sound.over(&state.draft.mastering);
    let range = TimeRange::new(0, end);
    let request = ExportRequest {
        range: range.clone(),
        short_side,
        codec: CodecId::H264,
        bitrate: cutlass_export::video_bitrate(short_side),
        frame_rate: state.draft.frame_rate().unwrap_or(FrameRate::FPS_30),
        container: format.container(),
        audio: Some(audio(ceiling, loudness)),
        sidecar: None,
        late_by: 0,
        constant_rate: false,
        prores: ProresProfile::Standard,
    };
    if request.container != ContainerId::Isobmff {
        return Err("a movie is written as .mp4, .mov or .m4v".into());
    }
    cutlass_export::validate(&request).map_err(|e| e.to_string())?;
    let writing = Writing::start(path, &state.root);
    let renderer = state.renderer_for(&range);
    cutlass_export::write_movie(&state.sources(renderer.as_deref()), &request, path, &mut |done, total| {
        writing.at(done, total);
        true
    })
    .map_err(|e| e.to_string())?;
    drop(writing);
    Ok(wrote(state, path, &range))
}

/// The effects, filters, transitions and animations Cutlass ships.
pub struct Bundled;

impl Catalog for Bundled {
    fn search(&mut self, query: &str) -> Result<Vec<String>, String> {
        Ok(cutlass_editor::catalog_search(query))
    }
}

impl Packages for Bundled {
    fn ensure(&mut self, package_id: &str) -> Result<(), String> {
        if cutlass_editor::is_bundled(package_id) {
            Ok(())
        } else {
            Err(format!(
                "Studio has no package `{package_id}`; every package ships with it, and catalog_search lists their ids"
            ))
        }
    }
}

/// Scripts and MCP servers are not run from Studio's edit tools.
pub struct Off;

impl Sandbox for Off {
    fn run(&mut self, _source: &str, _input_json: &str) -> Result<String, SandboxError> {
        Err(SandboxError::Executor("Studio does not run scripts".into()))
    }
}

impl McpTransport for Off {
    fn call(&mut self, server_name: &str, _tool: &str, _arguments: &str) -> Result<String, McpError> {
        Err(McpError::Unknown { name: server_name.to_owned() })
    }
}

/// Allows replacing the one file the person's tool call named, and nothing else.
pub struct Allow(pub Shared);

impl Approver for Allow {
    fn decide(&mut self, action: &ApprovalAction) -> bool {
        match action {
            ApprovalAction::ExportReplace { path } => self.0.borrow().may_replace.as_deref() == Some(Path::new(path)),
            _ => false,
        }
    }
}
