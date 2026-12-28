//! Studio's engine: one thread that holds the open edits and runs Cutlass's agent tools on them. Cutlass's tools are
//! not made to be shared between threads, so every call is sent to this one thread and answered from it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};

use cutlass_agent::{DraftTools, FollowUp, McpClient, Registry, SettingsTool, ToolCall, ToolSink};
use cutlass_encode::EncodeFactory;
use cutlass_eval::ReaderFactory;
use cutlass_model::{Draft, Micros, Segment};

use crate::edit::Open;
use crate::fonts::FaceTable;
use crate::host::{Allow, Bundled, Host, Off, Probe, State};
use crate::render::{self, Device, RenderOn};

/// What a call is run with, besides its tool and arguments.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Where to draw pictures and effect clips.
    pub render: RenderOn,
    /// The one file an export may replace.
    pub replace: Option<PathBuf>,
    /// Cutlass's settings file (which skills, mastering defaults and the like), read when the edit opens.
    pub settings: PathBuf,
}

/// What a call answered.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub text: String,
    pub is_error: bool,
    /// The picture the call drew to look at, as JPEG.
    pub picture: Option<Vec<u8>>,
}

impl Answer {
    fn failed(text: impl Into<String>) -> Answer {
        Answer { text: text.into(), is_error: true, picture: None }
    }
}

/// Run Cutlass's agent tool `tool` (`draft.query`, `player.look`, `export.start` …) with its argument text on the
/// edit in `edit`, opening it first when it is not open. Waits for the answer.
pub fn call(edit: &Path, tool: &str, args: &str, options: Options) -> Answer {
    ask_engine(|reply| Job::Call {
        edit: edit.to_path_buf(),
        tool: tool.to_owned(),
        args: args.to_owned(),
        options,
        reply,
    })
}

/// What the Edit panel asks of an edit (see [`crate::panel`]).
#[derive(Clone, Debug)]
pub enum Ask {
    /// Its lanes and clips.
    State,
    /// The frame at `time`, its short side `short_side` pixels at most.
    Frame { time: i64, short_side: u32 },
    /// Its sound from `from` for `length` microseconds.
    Sound { from: i64, length: i64 },
    /// Its sound from `from` for `length` microseconds as one channel at [`crate::speech::HEARING_RATE`], to hear.
    Mix { from: i64, length: i64 },
    /// A change the person made, on the edit as it was at `revision`. Answered with the edit's lanes and clips after.
    Change { revision: u64, change: crate::panel::Change },
    /// The pictures and sound waves of the clips the timeline shows (see [`crate::panel::looks`]), at `scale` pixels
    /// a microsecond, tiles `height` pixels tall; pictures whose keys are in `have` are left out. Pictures are kept on
    /// disk under `cache`.
    Looks { clips: Vec<crate::panel::LookClip>, scale: f64, height: u32, have: Vec<String>, cache: Option<PathBuf> },
}

/// What the panel gets back.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// The edit's lanes and clips, as JSON.
    State(serde_json::Value),
    /// A JPEG, its size, and what it leaves out (effect clips with no device to draw them), or empty.
    Frame { jpeg: Vec<u8>, width: u32, height: u32, missing: String },
    /// A WAV file: 16-bit stereo.
    Sound(Vec<u8>),
    /// Mono samples at [`crate::speech::HEARING_RATE`].
    Mix(Vec<f32>),
    /// Clips' pictures and sound waves, as JSON.
    Looks(serde_json::Value),
}

/// Answer the Edit panel's `ask` on the edit in `edit`, opening it first when it is not open.
pub fn panel(edit: &Path, ask: Ask, options: Options) -> Result<Reply, String> {
    ask_engine(|reply| Job::Panel { edit: edit.to_path_buf(), ask, options, reply })
}

/// Let go of the edit in `edit`, if it is open, so another program may write it.
pub fn close(edit: &Path) {
    ask_engine(|reply| Job::Close { edit: edit.to_path_buf(), reply });
}

fn ask_engine<T: Send + 'static>(job: impl FnOnce(Sender<T>) -> Job) -> T {
    let (reply, answer) = channel();
    let sent = jobs().lock().map(|s| s.send(job(reply)).is_ok()).unwrap_or(false);
    assert!(sent, "Studio's engine thread stopped");
    answer.recv().expect("Studio's engine thread stopped")
}

enum Job {
    Call { edit: PathBuf, tool: String, args: String, options: Options, reply: Sender<Answer> },
    Close { edit: PathBuf, reply: Sender<()> },
    Panel { edit: PathBuf, ask: Ask, options: Options, reply: Sender<Result<Reply, String>> },
}

fn jobs() -> &'static Mutex<Sender<Job>> {
    static JOBS: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    JOBS.get_or_init(|| {
        let (send, receive) = channel::<Job>();
        std::thread::Builder::new()
            .name("leeway-studio".into())
            .spawn(move || {
                let mut engine = Engine::new();
                for job in receive {
                    match job {
                        Job::Call { edit, tool, args, options, reply } => {
                            let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                engine.call(&edit, &tool, &args, &options)
                            }))
                            .unwrap_or_else(|_| {
                                // A panic may have left the edit half-changed in memory; read it again next time.
                                engine.edits.remove(&edit);
                                Answer::failed(format!(
                                    "{tool} stopped on an internal error; the edit was read again from disk"
                                ))
                            });
                            let _ = reply.send(answer);
                        }
                        Job::Panel { edit, ask, options, reply } => {
                            let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                engine.panel(&edit, ask, &options)
                            }))
                            .unwrap_or_else(|_| {
                                engine.edits.remove(&edit);
                                Err("Studio stopped on an internal error; the edit was read again from disk".into())
                            });
                            let _ = reply.send(answer);
                        }
                        Job::Close { edit, reply } => {
                            engine.edits.remove(&edit);
                            let _ = reply.send(());
                        }
                    }
                }
            })
            .expect("starting Studio's engine thread");
        Mutex::new(send)
    })
}

type Tools = Registry<Host, Probe, Host, Bundled, Bundled, Host, Off, Allow, Off, Host>;

struct Edit {
    open: Open,
    tools: Tools,
    state: Rc<RefCell<State>>,
    /// The Edit panel's last frames and the movies behind them, kept open so the next frame is a step, not a seek.
    frames: cutlass_playback::FrameCache,
    /// Whether its movies are read with the platform's codecs (on the GPU) or Cutlass's (on the CPU).
    hardware: bool,
}

struct Engine {
    edits: HashMap<PathBuf, Edit>,
    /// Cutlass's own codecs, for the CPU.
    readers: ReaderFactory,
    encoders: EncodeFactory,
    /// The platform's codecs first, for the GPU.
    hardware_readers: ReaderFactory,
    hardware_encoders: EncodeFactory,
    face: Arc<FaceTable>,
    /// The device opened for the last choice, opened when a call first draws.
    device: Option<(RenderOn, Device)>,
    /// The timeline's picture and sound wave readers, started on the first look.
    looks: Option<crate::panel::Looks>,
    next_id: u64,
}

impl Engine {
    fn new() -> Engine {
        let (decoders, encoders) = crate::codecs::register(false);
        let (hardware_decoders, hardware_encoders) = crate::codecs::register(true);
        Engine {
            edits: HashMap::new(),
            readers: crate::codecs::readers(decoders),
            encoders,
            hardware_readers: crate::codecs::readers(hardware_decoders),
            hardware_encoders,
            face: crate::fonts::installed(),
            device: None,
            looks: None,
            next_id: 1,
        }
    }

    /// The edit in `path`, opened when it is not open, with its tools' state brought up to date: the draft as it
    /// stands, what the call may replace and where it draws.
    fn ready(&mut self, path: &Path, options: &Options) -> Result<&mut Edit, String> {
        let key = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if !self.edits.contains_key(&key) {
            let edit = self.open(&key, &options.settings).map_err(|e| format!("{e:#}"))?;
            self.edits.insert(key.clone(), edit);
        }
        if self.device.as_ref().is_none_or(|(on, _)| *on != options.render) {
            self.device = Some((options.render, render::open(options.render)));
        }
        let device = self.device.as_ref().map(|(_, d)| d).ok_or("no device")?;
        let hardware = device.gpu.is_some();
        let (readers, encoders) =
            if hardware { (&self.hardware_readers, &self.hardware_encoders) } else { (&self.readers, &self.encoders) };
        let edit = self.edits.get_mut(&key).ok_or("the edit did not open")?;
        if edit.hardware != hardware {
            // Its open movies were read with the other codecs: start them again.
            edit.frames = cutlass_playback::FrameCache::new();
            edit.hardware = hardware;
        }
        {
            let mut state = edit.state.borrow_mut();
            state.draft = edit.tools.draft.session().draft().clone();
            state.may_replace = options.replace.clone();
            state.looked = None;
            state.gpu = device.gpu.clone();
            state.render_note = device.note.clone();
            state.readers = readers.clone();
            state.encoders = encoders.clone();
        }
        Ok(edit)
    }

    fn call(&mut self, path: &Path, tool: &str, args: &str, options: &Options) -> Answer {
        let id = format!("studio-{}", self.next_id);
        self.next_id += 1;
        let edit = match self.ready(path, options) {
            Ok(edit) => edit,
            Err(e) => return Answer::failed(e),
        };
        let outcome = edit.tools.run_tool(&ToolCall { id, name: tool.to_owned(), arguments: args.to_owned() });
        let picture = edit.state.borrow_mut().looked.take().filter(|_| outcome.picture.is_some());
        if let Err(e) = edit.open.save(edit.tools.draft.session()) {
            return Answer::failed(format!("the change was made but the edit was not saved: {e:#}"));
        }
        Answer { text: outcome.content, is_error: outcome.is_error, picture }
    }

    fn panel(&mut self, path: &Path, ask: Ask, options: &Options) -> Result<Reply, String> {
        let id = format!("studio-{}", self.next_id);
        self.next_id += 1;
        let edit = self.ready(path, options)?;
        let state_now = |edit: &Edit| {
            let session = edit.tools.draft.session();
            Reply::State(crate::panel::state(
                session.draft(),
                session.revision(),
                session.can_undo(),
                session.can_redo(),
            ))
        };
        match ask {
            Ask::State => Ok(state_now(edit)),
            Ask::Frame { time, short_side } => {
                let state = edit.state.borrow();
                let time = Micros(time.max(0));
                let missing = state.picture_note(&cutlass_model::TimeRange::new(time.0, 1));
                let (jpeg, width, height) = crate::panel::frame(
                    &mut edit.frames,
                    edit.tools.draft.session(),
                    &state,
                    time,
                    short_side.max(16),
                )?;
                Ok(Reply::Frame { jpeg, width, height, missing })
            }
            Ask::Sound { from, length } => {
                let state = edit.state.borrow();
                let rate = cutlass_playback::PREVIEW_RATE;
                let job = cutlass_playback::MixJob {
                    draft: state.draft.clone(),
                    revision: edit.tools.draft.session().revision(),
                    root: Some(state.root.clone()),
                    start: Micros(from.max(0)),
                    end: Micros(from.max(0).saturating_add(length.max(0))),
                    mastering: cutlass_playback::PlayMastering::of(&state.draft, 0.0),
                };
                let frames = (length.max(0) as i128 * i128::from(rate) / 1_000_000) as usize;
                let pcm = cutlass_playback::mastered_mix(&job, &state.readers, frames);
                Ok(Reply::Sound(crate::panel::wav(&pcm, rate)))
            }
            Ask::Mix { from, length } => {
                let state = edit.state.borrow();
                let rate = cutlass_playback::PREVIEW_RATE;
                let from = from.max(0);
                let end = from.saturating_add(length.max(0));
                let mut out = Vec::new();
                // Thirty seconds at a time, so an hour never sits in memory at the mix's own rate.
                let mut at = from;
                while at < end {
                    let to = (at + 30_000_000).min(end);
                    let job = cutlass_playback::MixJob {
                        draft: state.draft.clone(),
                        revision: edit.tools.draft.session().revision(),
                        root: Some(state.root.clone()),
                        start: Micros(at),
                        end: Micros(to),
                        mastering: cutlass_playback::PlayMastering::of(&state.draft, 0.0),
                    };
                    let frames = ((to - at) as i128 * i128::from(rate) / 1_000_000) as usize;
                    let stereo = cutlass_playback::mastered_mix(&job, &state.readers, frames);
                    let mono: Vec<f32> = stereo.chunks_exact(2).map(|p| (p[0] + p[1]) * 0.5).collect();
                    let pcm = cutlass_transcription::fit(
                        cutlass_transcription::Pcm { sample_rate: rate, samples: mono },
                        crate::speech::HEARING_RATE,
                    )
                    .map_err(|e| format!("the sound couldn't be prepared: {e:?}"))?;
                    out.extend(pcm.samples);
                    at = to;
                }
                Ok(Reply::Mix(out))
            }
            Ask::Looks { clips, scale, height, have, cache } => {
                let (draft, root) = {
                    let state = edit.state.borrow();
                    (state.draft.clone(), state.root.clone())
                };
                let readers = &self.readers;
                let looks = self.looks.get_or_insert_with(|| crate::panel::Looks::start(readers, cache.as_deref()));
                let have = have.into_iter().collect();
                Ok(Reply::Looks(crate::panel::looks(&draft, &root, looks, &clips, scale, height, &have)))
            }
            Ask::Change { revision, change } => {
                let session = edit.tools.draft.session();
                if session.revision() != revision {
                    return Err("the edit changed since the panel read it; try again".into());
                }
                let (tool, args) = crate::panel::tool_call(session.draft(), revision, &change)?;
                let outcome = edit.tools.run_tool(&ToolCall { id, name: tool.to_owned(), arguments: args });
                edit.open
                    .save(edit.tools.draft.session())
                    .map_err(|e| format!("the change was made but the edit was not saved: {e:#}"))?;
                if outcome.is_error {
                    return Err(outcome.content);
                }
                Ok(state_now(edit))
            }
        }
    }

    fn open(&self, path: &Path, settings: &Path) -> anyhow::Result<Edit> {
        let (open, session) = Open::read(path, self.face.name())?;
        let state = Rc::new(RefCell::new(State::new(
            path,
            session.draft().clone(),
            self.readers.clone(),
            self.encoders.clone(),
            Arc::clone(&self.face),
        )));
        let settings = SettingsTool::open(settings).map_err(|e| anyhow::anyhow!("reading Studio's settings: {e}"))?;
        let host = Host(Rc::clone(&state));
        let tools = Registry::new(
            DraftTools::new(session).with_follow_up(camera_follow_up(Arc::clone(&self.face))),
            settings,
            host.clone(),
            Probe,
            host.clone(),
            Bundled,
            (Bundled, host.clone(), Off, Allow(Rc::clone(&state)), McpClient::new(Off), host),
        );
        Ok(Edit { open, tools, state, frames: cutlass_playback::FrameCache::new(), hardware: false })
    }
}

/// Each camera a change adds or moves keeps the pictures that filled the frame filling it, as Cutlass's own edits do.
fn camera_follow_up(face: Arc<FaceTable>) -> FollowUp {
    FollowUp::new(move |before, after| {
        cutlass_editor::camera_covers(
            &cutlass_editor::camera_shots(before),
            after,
            &FaceSizes { draft: after, fonts: &*face },
        )
    })
}

struct FaceSizes<'a> {
    draft: &'a Draft,
    fonts: &'a dyn cutlass_eval::Fonts,
}

impl cutlass_editor::TextSizes for FaceSizes<'_> {
    fn text_size(&self, segment: &Segment, time: Micros) -> Option<(f64, f64)> {
        let (w, h) = cutlass_eval::text_size_at(self.draft, self.fonts, segment, time)?;
        Some((f64::from(w), f64::from(h)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn revision(text: &str) -> u64 {
        text.strip_prefix("revision=")
            .and_then(|r| r.split_whitespace().next())
            .and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("no revision in {text}"))
    }

    #[test]
    fn edits_looks_exports_and_undoes() {
        let dir = tempfile::tempdir().unwrap();
        let edit = crate::edit::create(dir.path(), "Test").unwrap();
        let options = Options { render: RenderOn::Cpu, replace: None, settings: dir.path().join("settings.json") };
        let run = |tool: &str, args: &str| call(&edit, tool, args, options.clone());

        let opened = revision(&run("draft.query", "project").text);
        let red = json!({"expected_revision": opened, "requests": [{
            "op": "add_color", "track_id": "tint", "segment_id": "red", "material_id": "red-colour",
            "start": 0, "duration": 1_000_000, "color": "#FF0000"}]});
        let applied = run("draft.apply", &red.to_string());
        assert!(!applied.is_error, "{}", applied.text);
        assert_eq!(applied.text, format!("revision={} committed=true", opened + 1));

        let looked = run("player.look", "500000 size=64");
        assert!(!looked.is_error, "{}", looked.text);
        let jpeg = looked.picture.expect("a picture");
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);

        let still = dir.path().join("exports/still.png");
        let wrote = run("export.start", &format!("new {}", still.display()));
        assert!(!wrote.is_error && wrote.text.contains("finished"), "{}", wrote.text);
        assert!(still.is_file());
        // An existing file is kept unless the call said it may be replaced.
        assert!(run("export.start", &format!("new {}", still.display())).is_error);
        assert!(run("export.start", &format!("replace {}", still.display())).is_error);
        let replaced = call(
            &edit,
            "export.start",
            &format!("replace {}", still.display()),
            Options { replace: Some(still.clone()), ..options.clone() },
        );
        assert!(!replaced.is_error, "{}", replaced.text);

        let movie = dir.path().join("exports/movie.mp4");
        let wrote = run("export.start", &format!("new {} size=480", movie.display()));
        assert!(!wrote.is_error && wrote.text.contains("finished"), "{}", wrote.text);
        let probed = run("media.probe", &movie.display().to_string());
        assert!(!probed.is_error && probed.text.contains("height=480"), "{}", probed.text);

        // Saved after each change: the clip is there when the edit is read again.
        close(&edit);
        let segments = |e: &Path| {
            cutlass_store::open(e).unwrap().folder.draft.tracks.iter().map(|t| t.segments.len()).sum::<usize>()
        };
        assert_eq!(segments(&edit), 1);
        let now = revision(&run("draft.query", "project").text);
        let undone = run("draft.undo", &now.to_string());
        assert!(!undone.is_error, "{}", undone.text);
        close(&edit);
        assert_eq!(segments(&edit), 0);
    }

    #[test]
    fn panel_reads_draws_sounds_and_changes() {
        use crate::panel::{Change, Edge, Moved};
        let dir = tempfile::tempdir().unwrap();
        let edit = crate::edit::create(dir.path(), "Panel").unwrap();
        let options = Options { render: RenderOn::Cpu, replace: None, settings: dir.path().join("settings.json") };
        let opened = revision(&call(&edit, "draft.query", "project", options.clone()).text);
        let clips = json!({"expected_revision": opened, "requests": [
            {"op": "add_color", "track_id": "tint", "segment_id": "red", "material_id": "red-colour", "start": 0, "duration": 1_000_000, "color": "#FF0000"},
            {"op": "add_color", "track_id": "tint", "segment_id": "blue", "material_id": "blue-colour", "start": 1_000_000, "duration": 1_000_000, "color": "#0000FF"}]});
        assert!(!call(&edit, "draft.apply", &clips.to_string(), options.clone()).is_error);

        let state = |reply: Reply| match reply {
            Reply::State(v) => v,
            other => panic!("not a state: {other:?}"),
        };
        let ask = |a: Ask| panel(&edit, a, options.clone());
        let now = state(ask(Ask::State).unwrap());
        assert_eq!(now["duration"], 2_000_000);
        assert_eq!(now["can_undo"], true);
        let lane = &now["lanes"][0];
        assert_eq!(lane["id"], "tint");
        assert_eq!(lane["clips"].as_array().unwrap().len(), 2);
        let change = |now: &serde_json::Value, change: Change| {
            state(ask(Ask::Change { revision: now["revision"].as_u64().unwrap(), change }).unwrap())
        };

        // Move: the blue clip leaves a one-second gap.
        let moved = change(
            &now,
            Change::Move { moves: vec![Moved { clip: "blue".into(), lane: "tint".into(), start: 2_000_000 }] },
        );
        assert_eq!(moved["duration"], 3_000_000);
        // A change on an old revision is refused.
        assert!(ask(Ask::Change { revision: now["revision"].as_u64().unwrap(), change: Change::Undo }).is_err());
        // Trim, split, turn off, ripple delete.
        let trimmed = change(&moved, Change::Trim { clip: "red".into(), edge: Edge::End, time: 500_000 });
        assert_eq!(trimmed["lanes"][0]["clips"][0]["duration"], 500_000);
        let split = change(&trimmed, Change::Split { clips: vec!["blue".into(), "red".into()], at: 2_500_000 });
        assert_eq!(split["lanes"][0]["clips"].as_array().unwrap().len(), 3);
        let off = change(&split, Change::Enable { clips: vec!["red".into()], on: false });
        assert_eq!(off["lanes"][0]["clips"][0]["on"], false);
        let gone = change(&off, Change::Delete { clips: vec!["red".into()], ripple: true });
        assert_eq!(gone["lanes"][0]["clips"].as_array().unwrap().len(), 2);
        assert_eq!(gone["lanes"][0]["clips"][0]["start"], 1_500_000);
        // Undo is shared with the agent's tools.
        let back = change(&gone, Change::Undo);
        assert_eq!(back["lanes"][0]["clips"].as_array().unwrap().len(), 3);
        assert_eq!(back["can_redo"], true);

        match ask(Ask::Frame { time: 100_000, short_side: 90 }).unwrap() {
            Reply::Frame { jpeg, height, .. } => {
                assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
                assert!(height > 0 && height <= 90, "{height}");
            }
            other => panic!("not a frame: {other:?}"),
        }
        match ask(Ask::Sound { from: 0, length: 500_000 }).unwrap() {
            Reply::Sound(wav) => {
                assert_eq!(&wav[..4], b"RIFF");
                assert_eq!(wav.len(), 44 + 24_000 * 4);
            }
            other => panic!("not sound: {other:?}"),
        }
    }

    #[test]
    fn panel_adds_media_and_notes_exports() {
        use crate::panel::Change;
        let dir = tempfile::tempdir().unwrap();
        let options = Options { render: RenderOn::Cpu, replace: None, settings: dir.path().join("settings.json") };
        // An export from one edit is noted in that edit's folder.
        let first = crate::edit::create(dir.path(), "First").unwrap();
        let opened = revision(&call(&first, "draft.query", "project", options.clone()).text);
        let red = json!({"expected_revision": opened, "requests": [
            {"op": "add_color", "track_id": "tint", "segment_id": "red", "material_id": "red-colour", "start": 0, "duration": 1_000_000, "color": "#FF0000"}]});
        assert!(!call(&first, "draft.apply", &red.to_string(), options.clone()).is_error);
        let movie = dir.path().join("exports/red.mp4");
        let wrote = call(&first, "export.start", &format!("new {} size=480", movie.display()), options.clone());
        assert!(!wrote.is_error, "{}", wrote.text);
        let noted: serde_json::Value =
            serde_json::from_slice(&std::fs::read(first.join(crate::EXPORTS_RECORD)).unwrap()).unwrap();
        assert_eq!(noted[0]["file"], movie.display().to_string());
        assert!(crate::exports_running().is_empty());
        close(&first);
        // Saving the edit keeps the note.
        assert!(first.join(crate::EXPORTS_RECORD).is_file());

        // Another edit takes the movie twice (one material) and a recording on a lane of its own.
        let second = crate::edit::create(dir.path(), "Second").unwrap();
        let sound = dir.path().join("tone.wav");
        // Synthetic test tone: nonzero PCM, unlike a silent fixture that only proves the WAV header is valid.
        let pcm: Vec<f32> = (0..48_000)
            .flat_map(|i| {
                let sample = 0.2 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin();
                [sample, sample]
            })
            .collect();
        std::fs::write(&sound, crate::panel::wav(&pcm, 48_000)).unwrap();
        let state = |reply: Reply| match reply {
            Reply::State(v) => v,
            other => panic!("not a state: {other:?}"),
        };
        let ask = |a: Ask| panel(&second, a, options.clone());
        let add = |now: &serde_json::Value, path: &Path| {
            state(
                ask(Ask::Change {
                    revision: now["revision"].as_u64().unwrap(),
                    change: Change::Add { path: path.display().to_string(), at: None, lane: None },
                })
                .unwrap(),
            )
        };
        let now = state(ask(Ask::State).unwrap());
        let once = add(&now, &movie);
        let twice = add(&once, &movie);
        let main = twice["lanes"].as_array().unwrap().iter().find(|l| l["main"] == true).unwrap();
        let clips = main["clips"].as_array().unwrap();
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[1]["start"], clips[0]["duration"]);
        let with_sound = add(&twice, &sound);
        let audio = with_sound["lanes"].as_array().unwrap().iter().find(|l| l["kind"] == "audio").unwrap();
        assert_eq!(audio["clips"][0]["duration"], 1_000_000);
        // The actual timeline preview mixer, not just the input file, must deliver nonzero PCM.
        match ask(Ask::Sound { from: 100_000, length: 200_000 }).unwrap() {
            Reply::Sound(wav) => {
                assert_eq!(&wav[..4], b"RIFF");
                assert_eq!(&wav[8..12], b"WAVE");
                assert_eq!(wav.len(), 44 + 9_600 * 4);
                let peak = wav[44..]
                    .chunks_exact(2)
                    .map(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs())
                    .max()
                    .unwrap_or(0);
                assert!(peak > 100, "timeline preview PCM is silent (peak={peak})");
            }
            other => panic!("not sound: {other:?}"),
        }
        assert!(ask(Ask::Change {
            revision: with_sound["revision"].as_u64().unwrap(),
            change: Change::Add { path: dir.path().join("nope.mp4").display().to_string(), at: None, lane: None }
        })
        .is_err());
        let change = |now: &serde_json::Value, change: Change| {
            ask(Ask::Change { revision: now["revision"].as_u64().unwrap(), change }).map(state)
        };

        // A file dropped at a time over the main lane's clips goes on a lane of its own there.
        let main_id = main["id"].as_str().unwrap().to_owned();
        let dropped = change(
            &with_sound,
            Change::Add { path: movie.display().to_string(), at: Some(250_000), lane: Some(main_id) },
        )
        .unwrap();
        let placed: Vec<&serde_json::Value> = dropped["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|l| l["clips"].as_array().unwrap())
            .filter(|c| c["start"] == 250_000)
            .collect();
        assert_eq!(placed.len(), 1);
        assert_eq!(dropped["lanes"].as_array().unwrap().iter().filter(|l| l["kind"] == "video").count(), 2);

        // A transition on the cut between the two main clips, made shorter, then taken off.
        let first_clip = clips[0]["id"].as_str().unwrap().to_owned();
        assert!(crate::panel::transitions().iter().any(|t| t["id"] == "dissolve"));
        let blended =
            change(&dropped, Change::Transition { clip: first_clip.clone(), name: "dissolve".into() }).unwrap();
        let bar = &blended["transitions"][0];
        assert_eq!((bar["clip"].as_str(), bar["name"].as_str()), (Some(first_clip.as_str()), Some("Dissolve")));
        let shorter =
            change(&blended, Change::TransitionLength { clip: first_clip.clone(), duration: 200_000 }).unwrap();
        let bar = &shorter["transitions"][0];
        assert_eq!(bar["end"].as_i64().unwrap() - bar["start"].as_i64().unwrap(), 200_000);
        let plain = change(&shorter, Change::RemoveTransition { clip: first_clip.clone() }).unwrap();
        assert!(plain["transitions"].as_array().unwrap().is_empty());
        assert!(change(&plain, Change::RemoveTransition { clip: first_clip.clone() }).is_err());
        assert!(change(&plain, Change::Transition { clip: first_clip, name: "no-such".into() }).is_err());

        // A title at the playhead goes on a title lane, and a second one there on another.
        let titled = change(&plain, Change::Title { text: "Summer trip".into(), at: 500_000 }).unwrap();
        let texts = |v: &serde_json::Value| {
            v["lanes"].as_array().unwrap().iter().filter(|l| l["kind"] == "text").cloned().collect::<Vec<_>>()
        };
        assert_eq!(texts(&titled)[0]["clips"][0]["name"], "Summer trip");
        assert_eq!(texts(&titled)[0]["clips"][0]["start"], 500_000);
        let two = change(&titled, Change::Title { text: "Day one".into(), at: 1_000_000 }).unwrap();
        assert_eq!(texts(&two).len(), 2);
        assert!(change(&two, Change::Title { text: "  ".into(), at: 0 }).is_err());

        // The movie's codecs and frame rate.
        assert_eq!(
            crate::details::details(&movie),
            crate::details::Details { video: Some("H.264".into()), audio: Some("AAC".into()), fps: Some(30.0) }
        );

        // The timeline's pictures and waves come once the workers have read them, then only new ones are sent.
        let clip_ids: Vec<String> = with_sound["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|l| l["clips"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap().to_owned()))
            .collect();
        let scale = 100.0 / 1_000_000.0; // a second is 100 pixels
        let clips: Vec<crate::panel::LookClip> = clip_ids
            .iter()
            .map(|id| crate::panel::LookClip { id: id.clone(), width: 100.0, from: 0.0, to: 100.0 })
            .collect();
        let cache = dir.path().join("film-cache");
        let look = |have: Vec<String>| match ask(Ask::Looks {
            clips: clips.clone(),
            scale,
            height: 28,
            have,
            cache: Some(cache.clone()),
        })
        .unwrap()
        {
            Reply::Looks(v) => v,
            other => panic!("not looks: {other:?}"),
        };
        let mut seen = look(Vec::new());
        for _ in 0..200 {
            if seen["pending"] == false {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            seen = look(Vec::new());
        }
        assert_eq!(seen["pending"], false, "{seen}");
        let looked = seen["clips"].as_array().unwrap();
        let movie_clip = &looked[0];
        let tile = &movie_clip["tiles"][0];
        assert!(tile["picture"].as_str().unwrap().starts_with("data:image/jpeg;base64,"), "{movie_clip}");
        assert!(tile["width"].as_f64().unwrap() > 10.0);
        let sound_clip = looked.iter().find(|c| c["wave"]["under"] == false).expect("the recording's wave");
        assert!(
            sound_clip["wave"]["levels"].as_array().unwrap().iter().any(|l| l.as_u64().unwrap() > 0),
            "{sound_clip}"
        );
        let key = tile["key"].as_str().unwrap().to_owned();
        let again = look(vec![key.clone()]);
        let same = again["clips"][0]["tiles"].as_array().unwrap().iter().find(|t| t["key"] == key.as_str()).unwrap();
        assert!(same["picture"].is_null());
        close(&second);
        let draft = cutlass_store::open(&second).unwrap().folder.draft;
        assert_eq!(draft.materials.videos.len(), 1);
    }
}
