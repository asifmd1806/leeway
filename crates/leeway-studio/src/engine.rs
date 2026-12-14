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
    ask(|reply| Job::Call { edit: edit.to_path_buf(), tool: tool.to_owned(), args: args.to_owned(), options, reply })
}

/// Let go of the edit in `edit`, if it is open, so another program may write it.
pub fn close(edit: &Path) {
    ask(|reply| Job::Close { edit: edit.to_path_buf(), reply });
}

fn ask<T: Send + 'static>(job: impl FnOnce(Sender<T>) -> Job) -> T {
    let (reply, answer) = channel();
    let sent = jobs().lock().map(|s| s.send(job(reply)).is_ok()).unwrap_or(false);
    assert!(sent, "Studio's engine thread stopped");
    answer.recv().expect("Studio's engine thread stopped")
}

enum Job {
    Call { edit: PathBuf, tool: String, args: String, options: Options, reply: Sender<Answer> },
    Close { edit: PathBuf, reply: Sender<()> },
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
                            let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.call(&edit, &tool, &args, &options)))
                                .unwrap_or_else(|_| {
                                    // A panic may have left the edit half-changed in memory; read it again next time.
                                    engine.edits.remove(&edit);
                                    Answer::failed(format!("{tool} stopped on an internal error; the edit was read again from disk"))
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
}

struct Engine {
    edits: HashMap<PathBuf, Edit>,
    readers: ReaderFactory,
    encoders: EncodeFactory,
    face: Arc<FaceTable>,
    /// The device opened for the last choice, opened when a call first draws.
    device: Option<(RenderOn, Device)>,
    next_id: u64,
}

impl Engine {
    fn new() -> Engine {
        let (decoders, encoders) = crate::codecs::register();
        Engine { edits: HashMap::new(), readers: crate::codecs::readers(decoders), encoders, face: crate::fonts::installed(), device: None, next_id: 1 }
    }

    fn call(&mut self, path: &Path, tool: &str, args: &str, options: &Options) -> Answer {
        let key = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if !self.edits.contains_key(&key) {
            match self.open(&key, &options.settings) {
                Ok(edit) => {
                    self.edits.insert(key.clone(), edit);
                }
                Err(e) => return Answer::failed(format!("{e:#}")),
            }
        }
        let draws = matches!(tool, "player.look" | "export.start");
        if draws && self.device.as_ref().is_none_or(|(on, _)| *on != options.render) {
            self.device = Some((options.render, render::open(options.render)));
        }
        let device = self.device.as_ref().map(|(_, d)| d);
        let id = format!("studio-{}", self.next_id);
        self.next_id += 1;
        let Some(edit) = self.edits.get_mut(&key) else { return Answer::failed("the edit did not open") };
        {
            let mut state = edit.state.borrow_mut();
            state.draft = edit.tools.draft.session().draft().clone();
            state.may_replace = options.replace.clone();
            state.looked = None;
            if let Some(device) = device {
                state.renderer = device.renderer.clone();
                state.render_about = device.about.clone();
            }
        }
        let outcome = edit.tools.run_tool(&ToolCall { id, name: tool.to_owned(), arguments: args.to_owned() });
        let picture = edit.state.borrow_mut().looked.take().filter(|_| outcome.picture.is_some());
        if let Err(e) = edit.open.save(edit.tools.draft.session()) {
            return Answer::failed(format!("the change was made but the edit was not saved: {e:#}"));
        }
        Answer { text: outcome.content, is_error: outcome.is_error, picture }
    }

    fn open(&self, path: &Path, settings: &Path) -> anyhow::Result<Edit> {
        let (open, session) = Open::read(path, self.face.name())?;
        let state = Rc::new(RefCell::new(State::new(path, session.draft().clone(), self.readers.clone(), self.encoders.clone(), Arc::clone(&self.face))));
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
        Ok(Edit { open, tools, state })
    }
}

/// Each camera a change adds or moves keeps the pictures that filled the frame filling it, as Cutlass's own edits do.
fn camera_follow_up(face: Arc<FaceTable>) -> FollowUp {
    FollowUp::new(move |before, after| cutlass_editor::camera_covers(&cutlass_editor::camera_shots(before), after, &FaceSizes { draft: after, fonts: &*face }))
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
        text.strip_prefix("revision=").and_then(|r| r.split_whitespace().next()).and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("no revision in {text}"))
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
        let replaced = call(&edit, "export.start", &format!("replace {}", still.display()), Options { replace: Some(still.clone()), ..options.clone() });
        assert!(!replaced.is_error, "{}", replaced.text);

        let movie = dir.path().join("exports/movie.mp4");
        let wrote = run("export.start", &format!("new {} size=480", movie.display()));
        assert!(!wrote.is_error && wrote.text.contains("finished"), "{}", wrote.text);
        let probed = run("media.probe", &movie.display().to_string());
        assert!(!probed.is_error && probed.text.contains("height=480"), "{}", probed.text);

        // Saved after each change: the clip is there when the edit is read again.
        close(&edit);
        let segments = |e: &Path| cutlass_store::open(e).unwrap().folder.draft.tracks.iter().map(|t| t.segments.len()).sum::<usize>();
        assert_eq!(segments(&edit), 1);
        let now = revision(&run("draft.query", "project").text);
        let undone = run("draft.undo", &now.to_string());
        assert!(!undone.is_error, "{}", undone.text);
        close(&edit);
        assert_eq!(segments(&edit), 0);
    }
}
