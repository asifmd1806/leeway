//! The open session's artifacts: the side panel's list, serving one to the window, and opening one in another app.

use super::*;

impl Backend {
    /// The session an artifact request is about: the one it names, else the open one. None: the open session has no
    /// id yet (nothing was sent), so it has no artifacts.
    pub(super) fn artifact_session(&self, args: &Value) -> Res<Option<Session>> {
        let id = match args.get("session").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            Some(s) => Some(s.to_string()),
            None => match self.pool.open().as_ref() {
                Some(open) => open.session_id(),
                None => None,
            },
        };
        match id {
            Some(id) => Session::find_exact(&Session::root(), &id).map(Some).ok_or_else(|| format!("no session {id}")),
            None => Ok(None),
        }
    }

    /// The side panel's Artifacts view and the project's Artifacts tab (see [`leeway_core::artifact`]):
    /// `list {session?}` (newest first), `text {session?, id}` (a text artifact's start, up to 1 MB, for the viewer),
    /// `pdf {session?, id}` (a PDF's bytes as base64, for the PDF viewer, up to 64 MB),
    /// `canvas {session?, id}` (a canvas page with its media, tables and plan filled in, see
    /// [`leeway_core::canvas::shown`]), `remove {session?, id}` and `project {project}` (every artifact of the
    /// project's chats and threads, newest first, each with `chat` and `gone`). Without `session`, the open session's.
    /// `part {session?, id, from, length}` gives a stretch of an artifact's file (`{size, data, mime, sandbox, name}`,
    /// at most 4 MB) for a window on another computer, and `download {session?, id}` copies an artifact of a chat on
    /// a host into this computer's Downloads folder (`{saved}`). A chat on a host has its artifacts there: every
    /// action but `project`, `download` and `jobs_done` is the host's.
    ///
    /// A chat's media jobs (Studio's `media_generate`) show with its artifacts: `jobs {session?}` lists them, oldest
    /// first, with `now` by the clock of the computer they run on; `stop_job {session?, id}` cancels one; and
    /// `jobs_done {since?}` gives the jobs of this computer's chats that finished after `since`, each with its
    /// `session`, and `now` to ask from next.
    pub fn artifacts(&self, action: &str, args: Value) -> Res<Value> {
        use leeway_core::artifact;
        if action == "jobs_done" {
            return jobs_done(&args);
        }
        if action == "space" {
            let id = args.get("space").and_then(Value::as_str).ok_or("space needs a Space id")?;
            let s = self.load_space(id)?;
            if !s.workdir.is_local() { return Err("Space artifacts are on another computer".into()); }
            return Ok(json!({"space": id, "artifacts": artifact::in_space(&Session::root(), id)}));
        }
        if action == "project" {
            let project = args
                .get("project")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
                .ok_or("project needs a project id")?;
            // A project on a host (a bot's Library) has its chats there.
            let p = Projects::load(&project::default_path()).ok().and_then(|s| s.find(project).ok().cloned());
            if let Some(on) = p.as_ref().and_then(|p| self.on_its_host(p)) {
                let (key, theirs) = on?;
                let mut v =
                    self.host_call(&key, "artifacts", json!({"action": "project", "args": {"project": theirs}}))?;
                v["project"] = json!(project);
                return Ok(v);
            }
            return Ok(json!({"project": project, "artifacts": artifact::in_project(&Session::root(), project)}));
        }
        if let Some(key) = self.artifact_host(&args) {
            if action == "download" {
                return self.artifact_download(&key, &args);
            }
            return self.host_call(&key, "artifacts", json!({"action": action, "args": args}));
        }
        let session = self.artifact_session(&args)?;
        match action {
            "list" => {
                let Some(s) = session else { return Ok(json!({"session": null, "artifacts": []})) };
                let mut list = artifact::Index::load(&s.dir).artifacts;
                list.reverse();
                let missing: Vec<&str> =
                    list.iter().filter(|a| !a.path(&s.dir).is_file()).map(|a| a.id.as_str()).collect();
                let id = s.load_meta().map(|m| m.session_id).unwrap_or_default();
                Ok(json!({"session": id, "artifacts": list, "missing": missing}))
            }
            "text" => {
                let s = session.ok_or("the session has no artifacts")?;
                let id = args.get("id").and_then(Value::as_str).ok_or("text needs an id")?;
                let index = artifact::Index::load(&s.dir);
                let a = index.get(id).ok_or_else(|| format!("no artifact {id}"))?;
                if !artifact::is_text(&a.mime) {
                    return Err(format!("{} isn't a text file", a.title));
                }
                let mut buf = vec![];
                let f = std::fs::File::open(a.path(&s.dir)).map_err(|e| format!("{}: {e}", a.title))?;
                std::io::Read::read_to_end(&mut std::io::Read::take(f, TEXT_SHOW_MAX + 1), &mut buf).map_err(err)?;
                let cut = buf.len() as u64 > TEXT_SHOW_MAX;
                buf.truncate(TEXT_SHOW_MAX as usize);
                Ok(json!({"text": String::from_utf8_lossy(&buf), "cut": cut}))
            }
            "pdf" => {
                let s = session.ok_or("the session has no artifacts")?;
                let id = args.get("id").and_then(Value::as_str).ok_or("pdf needs an id")?;
                let index = artifact::Index::load(&s.dir);
                let a = index.get(id).ok_or_else(|| format!("no artifact {id}"))?;
                let mut buf = vec![];
                let f = std::fs::File::open(a.path(&s.dir)).map_err(|e| format!("{}: {e}", a.title))?;
                let limit = crate::files::PDF_LIMIT as u64;
                std::io::Read::read_to_end(&mut std::io::Read::take(f, limit + 1), &mut buf).map_err(err)?;
                if buf.len() as u64 > limit {
                    return Err(format!("{} is over {} MB, too big to show here", a.title, limit >> 20));
                }
                if !crate::files::looks_like_pdf(&buf) {
                    return Err(format!("{} isn't a PDF", a.title));
                }
                Ok(json!({"data": b64(&buf)}))
            }
            "canvas" => {
                let s = session.ok_or("the session has no artifacts")?;
                let id = args.get("id").and_then(Value::as_str).ok_or("canvas needs an id")?;
                leeway_core::canvas::shown(&s.dir, id, TEXT_SHOW_MAX).ok_or_else(|| format!("no canvas {id}"))
            }
            "remove" => {
                let s = session.ok_or("the session has no artifacts")?;
                let id = args.get("id").and_then(Value::as_str).ok_or("remove needs an id")?;
                Ok(json!(artifact::remove(&s.dir, id)?))
            }
            "part" => {
                use std::io::{Read, Seek, SeekFrom};
                let s = session.ok_or("the session has no artifacts")?;
                let id = args.get("id").and_then(Value::as_str).ok_or("part needs an id")?;
                let index = artifact::Index::load(&s.dir);
                let a = index.get(id).ok_or_else(|| format!("no artifact {id}"))?;
                let path = a.path(&s.dir);
                let mut f = std::fs::File::open(&path).map_err(|_| format!("{} is no longer there", a.title))?;
                let size = f.metadata().map(|m| m.len()).unwrap_or(0);
                let from = args.get("from").and_then(Value::as_u64).unwrap_or(0);
                let length = args.get("length").and_then(Value::as_u64).unwrap_or(ARTIFACT_PART).min(ARTIFACT_PART);
                let mut bytes = Vec::new();
                if from < size && length > 0 {
                    f.seek(SeekFrom::Start(from)).map_err(err)?;
                    f.take(length).read_to_end(&mut bytes).map_err(err)?;
                }
                // The name the file had where it was made; the copy here is named by its content.
                let name = Path::new(&a.source)
                    .file_name()
                    .or_else(|| path.file_name())
                    .and_then(|n| n.to_str())
                    .unwrap_or("artifact");
                let sandbox = a.kind == artifact::Kind::Html || a.mime.starts_with("image/svg");
                Ok(json!({"size": size, "data": b64(&bytes), "mime": a.mime, "sandbox": sandbox, "name": name}))
            }
            "download" => Err("the file is on this computer already".into()),
            "jobs" => {
                let Some(s) = session else { return Ok(json!({"jobs": [], "now": 0})) };
                Ok(jobs_of(&s.dir))
            }
            "stop_job" => {
                let s = session.ok_or("the chat has no media jobs")?;
                let id = args.get("id").and_then(Value::as_str).ok_or("stop_job needs an id")?;
                self.stop_job(&s, id)
            }
            other => Err(format!("unknown artifacts action {other}")),
        }
    }

    /// Cancel the media job `id` of session `s`, with the provider keys a new chat in its folder would have.
    fn stop_job(&self, s: &Session, id: &str) -> Res<Value> {
        #[cfg(feature = "studio")]
        {
            let dir = s.load_meta().map(|m| m.cwd).unwrap_or_else(|_| PathBuf::from("."));
            let config = self.new_config(&DesktopSettings::load(&home()), &dir).map_err(err)?;
            let job = leeway_workbench_studio::jobs::stop(&s.dir, &config, id)?;
            Ok(json!({"job": job}))
        }
        #[cfg(not(feature = "studio"))]
        {
            let _ = (s, id);
            Err("this build of Leeway has no Studio".into())
        }
    }

    /// The host whose chat an artifact request is about: the session it names is one of the host's, or the open
    /// chat runs on a host and the session it names isn't here (another chat of the host's project). None: here.
    pub(super) fn artifact_host(&self, args: &Value) -> Option<String> {
        let open = || self.on_host.open().map(|(key, _)| key);
        match args.get("session").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => self
                .session_on_host(id)
                .or_else(|| Session::find_exact(&Session::root(), id).is_none().then(open).flatten()),
            None => open(),
        }
    }

    /// Copy an artifact of a chat on host `key` into this computer's Downloads folder, a stretch at a time.
    pub(super) fn artifact_download(&self, key: &str, args: &Value) -> Res<Value> {
        let part = |from: u64, length: u64| {
            let mut ask = args.clone();
            ask["from"] = json!(from);
            ask["length"] = json!(length);
            self.host_call(key, "artifacts", json!({"action": "part", "args": ask}))
        };
        let first = part(0, 0)?;
        let name = first["name"]
            .as_str()
            .map(|n| Path::new(n).file_name().and_then(|n| n.to_str()).unwrap_or("").to_string())
            .filter(|n| !n.is_empty() && !n.starts_with('.'))
            .unwrap_or_else(|| "artifact".into());
        studio::save_to_downloads(&name, |from| studio::unpack(&part(from, ARTIFACT_PART)?))
    }

    /// An artifact's file for the window's images, players and viewers (`path` is `/<session>/<artifact>`; see
    /// [`crate::media::serve`]): from the session's folder here, or a range at a time from the host a chat runs on.
    pub fn serve_artifact(&self, path: &str, range: Option<&str>) -> crate::media::Reply {
        use crate::media::Reply;
        let clean = path.split(['?', '#']).next().unwrap_or("");
        let mut parts = clean.trim_start_matches('/').split('/');
        if let (Some(session), Some(id), None) = (parts.next(), parts.next(), parts.next()) {
            if let Some(key) = self.artifact_host(&json!({"session": session})) {
                let part = |from: u64, length: u64| {
                    self.host_call(&key, "artifacts", json!({"action": "part", "args": {"session": session, "id": id, "from": from, "length": length}}))
                };
                let first = match part(0, 0) {
                    Ok(v) => v,
                    Err(e) => return Reply::text(404, &e),
                };
                let mime = first["mime"].as_str().unwrap_or("application/octet-stream").to_string();
                let sandbox = first["sandbox"].as_bool().unwrap_or(true);
                return crate::media::serve_read_as(&mime, sandbox, range, |from, length| {
                    studio::unpack(&part(from, length)?)
                });
            }
        }
        crate::media::serve(&Session::root(), path, range)
    }

    /// Open an artifact in the computer's default app for its kind, or, with `reveal`, show it in the file manager.
    /// Desktop only, like [`Backend::open_folder`]: only files on the session's artifact list can be opened. An
    /// artifact of a chat on a host is downloaded instead (`artifacts download`).
    pub fn open_artifact(&self, session: &str, id: &str, reveal: bool) -> Res<()> {
        if let Some(key) = self.artifact_host(&json!({"session": session})) {
            return Err(format!("The file is on {key}; download it to open it here."));
        }
        let s = self.artifact_session(&json!({"session": session}))?.ok_or("no session is open")?;
        let index = leeway_core::artifact::Index::load(&s.dir);
        let a = index.get(id).ok_or_else(|| format!("no artifact {id}"))?;
        let path = a.path(&s.dir);
        if !path.is_file() {
            return Err(format!("{} is no longer there", path.display()));
        }
        if reveal {
            crate::reveal::open(path.parent().unwrap_or(&s.dir))
        } else {
            crate::reveal::open(&path)
        }
    }
}

/// The media jobs of the chat in `session_dir`, and the time now by this computer's clock.
fn jobs_of(session_dir: &Path) -> Value {
    #[cfg(feature = "studio")]
    {
        use leeway_workbench_studio::jobs;
        json!({"jobs": jobs::load(session_dir), "now": jobs::clock()})
    }
    #[cfg(not(feature = "studio"))]
    {
        let _ = session_dir;
        json!({"jobs": [], "now": 0})
    }
}

/// The media jobs of this computer's chats that finished after `since` (none when it isn't given: the window's first
/// ask only learns the time).
fn jobs_done(args: &Value) -> Res<Value> {
    #[cfg(feature = "studio")]
    {
        use leeway_workbench_studio::jobs;
        let now = jobs::clock();
        let done: Vec<Value> = match args.get("since").and_then(Value::as_f64) {
            Some(since) => jobs::finished_since(since)
                .into_iter()
                .map(|(session, job)| json!({"session": session, "job": job}))
                .collect(),
            None => vec![],
        };
        Ok(json!({"done": done, "now": now}))
    }
    #[cfg(not(feature = "studio"))]
    {
        let _ = args;
        Ok(json!({"done": [], "now": 0}))
    }
}
