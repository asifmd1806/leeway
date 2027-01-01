//! The Studio workbench's panels on a project's edits (see `leeway_workbench_studio::panel::answer`), on this
//! computer or, for a project on an SSH host, on the host: the host's Leeway runs the engine, and only what the panels
//! show (frames, a stretch of sound, the lanes and clips) comes back. The project's own files play in the panels
//! through `file/p/<project>/<path>` (see [`Backend::serve_project_file`]), and **Download** copies an export from
//! the host to this computer.

use super::*;
use crate::media::{self, Reply};

/// The most one `read` gives: a player asks for a range at a time.
const READ_MOST: u64 = 4 << 20;

impl Backend {
    /// `edits`, `state`, `frame`, `sound`, `change`, `media` and `exports`, each with `project` and, but for `edits`
    /// and `exports`, `edit` (see `leeway_workbench_studio::panel::answer`); `read {project, path, from, length}`, a
    /// stretch of one of the project's files as `{size, data}` (base64, at most 4 MB); and `download {project,
    /// path}`, which copies a file of a project on a host into this computer's Downloads folder and answers
    /// `{saved}`, where it went.
    pub fn studio(&self, action: &str, args: Value) -> Res<Value> {
        let project = args.get("project").and_then(Value::as_str).filter(|s| !s.is_empty());
        let space = args.get("space").and_then(Value::as_str).filter(|s| !s.is_empty());
        let owner = leeway_core::config::WorkspaceOwner::checked(project, space).map_err(err)?;
        if let leeway_core::config::WorkspaceOwner::Space(id) = owner {
            let s = self.load_space(id)?;
            let dir = s.workdir.local_path().ok_or("remote Studio Space is not supported")?;
            return match action {
                "read" => read(dir, &args),
                "download" => Err("the file is on this computer already".into()),
                _ => studio_here(dir, action, &args),
            };
        }
        let project = project.ok_or("Studio needs a Space or bot project")?.to_string();
        let p = Projects::load(&project::default_path())
            .map_err(err)?
            .get(&project)
            .cloned()
            .ok_or("there's no such project")?;
        if let Some(key) = p.workdir.machine() {
            if action == "download" {
                return self.studio_download(&key, &p, &args);
            }
            return self.studio_on_host(&key, &p, action, args);
        }
        let dir = p.workdir.local_path().ok_or("the project's folder is on another computer")?;
        match action {
            "read" => read(dir, &args),
            "download" => Err("the file is on this computer already".into()),
            _ => studio_here(dir, action, &args),
        }
    }

    /// Run a panel's `action` on the host the project is on, in the host's copy of the project.
    fn studio_on_host(&self, key: &str, p: &Project, action: &str, mut args: Value) -> Res<Value> {
        let relay = self.relay_of(key)?;
        let theirs = self.their_project(key, &relay, p)?;
        args["project"] = json!(theirs);
        self.host_call(key, "studio", json!({"action": action, "args": args}))
    }

    /// Copy `path`, a file of project `p` on host `key`, into this computer's Downloads folder, a stretch at a time.
    fn studio_download(&self, key: &str, p: &Project, args: &Value) -> Res<Value> {
        let path =
            args.get("path").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or("download needs path")?;
        let name = Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.starts_with('.'))
            .ok_or("that is not a file's name")?;
        save_to_downloads(name, |from| {
            let got = self.studio_on_host(key, p, "read", json!({"path": path, "from": from, "length": READ_MOST}))?;
            unpack(&got)
        })
    }

    /// Media of the explicit local Space; no fallback to the Project store.
    pub(super) fn serve_space_file(&self, id: &str, enc: &str, range: Option<&str>) -> Reply {
        let fail = |status: u16, text: &str| Reply {
            status,
            headers: vec![("Content-Type", "text/plain; charset=utf-8".into())],
            body: text.as_bytes().to_vec(),
        };
        let Some(path) = media::decode(enc) else { return fail(400, "bad path") };
        let Some(mime) = crate::files::media_type(&path) else { return fail(415, "not a picture, recording or video") };
        let Ok(space) = self.load_space(id) else { return fail(404, "no such Space") };
        let Some(dir) = space.workdir.local_path() else { return fail(404, "remote Space is not supported") };
        match inside(dir, &path) {
            Ok(file) => media::serve_path(&file, mime, range),
            Err(e) => fail(404, &e),
        }
    }

    /// A picture, recording or video of project `project`'s folder for the Studio panels (`path` absolute or under
    /// the folder, percent-encoded): from the file here, or a range at a time from the host the project is on.
    pub(super) fn serve_project_file(&self, project: &str, enc: &str, range: Option<&str>) -> Reply {
        let fail = |status: u16, text: &str| Reply {
            status,
            headers: vec![("Content-Type", "text/plain; charset=utf-8".into())],
            body: text.as_bytes().to_vec(),
        };
        let Some(path) = media::decode(enc) else { return fail(400, "bad path") };
        let Some(mime) = crate::files::media_type(&path) else { return fail(415, "not a picture, recording or video") };
        let Some(p) = Projects::load(&project::default_path()).ok().and_then(|ps| ps.get(project).cloned()) else {
            return fail(404, "no such project");
        };
        match p.workdir.machine() {
            None => {
                let Some(dir) = p.workdir.local_path() else { return fail(404, "no such folder") };
                match inside(dir, &path) {
                    Ok(file) => media::serve_path(&file, mime, range),
                    Err(e) => fail(404, &e),
                }
            }
            Some(key) => media::serve_read(mime, range, |from, length| {
                let got =
                    self.studio_on_host(&key, &p, "read", json!({"path": path, "from": from, "length": length}))?;
                unpack(&got)
            }),
        }
    }
}

/// A panel's `action` on the edits of the project in `dir`, here.
fn studio_here(dir: &Path, action: &str, args: &Value) -> Res<Value> {
    #[cfg(feature = "studio")]
    {
        leeway_workbench_studio::panel::answer(dir, action, args)
    }
    #[cfg(not(feature = "studio"))]
    {
        let _ = (dir, action, args);
        Err("this build of Leeway has no Studio".into())
    }
}

/// `{size, data}` of a `read` as the file's size and the bytes.
pub(super) fn unpack(v: &Value) -> Res<(u64, Vec<u8>)> {
    use base64::Engine as _;
    let size = v["size"].as_u64().ok_or("the other computer gave no size")?;
    let data = base64::engine::general_purpose::STANDARD
        .decode(v["data"].as_str().unwrap_or(""))
        .map_err(|e| format!("not base64: {e}"))?;
    Ok((size, data))
}

/// `path` (absolute, or under `dir`) when it is a file in `dir`, links followed.
fn inside(dir: &Path, path: &str) -> Res<PathBuf> {
    let want = Path::new(path);
    let full = if want.is_absolute() { want.to_path_buf() } else { dir.join(want) };
    let (Ok(full), Ok(root)) = (full.canonicalize(), dir.canonicalize()) else {
        return Err("the file isn't there".into());
    };
    if !full.starts_with(&root) {
        return Err("that file isn't in the project's folder".into());
    }
    if !full.is_file() {
        return Err("that is not a file".into());
    }
    Ok(full)
}

/// `read {path, from, length}` on the project in `dir`: the file's size and up to 4 MB of it from `from`.
fn read(dir: &Path, args: &Value) -> Res<Value> {
    use std::io::{Read, Seek, SeekFrom};
    let path = args.get("path").and_then(Value::as_str).ok_or("read needs path")?;
    let file = inside(dir, path)?;
    let from = args.get("from").and_then(Value::as_u64).unwrap_or(0);
    let length = args.get("length").and_then(Value::as_u64).unwrap_or(READ_MOST).min(READ_MOST);
    let mut f = std::fs::File::open(&file).map_err(|e| format!("could not open the file: {e}"))?;
    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut bytes = Vec::new();
    if from < size && length > 0 {
        f.seek(SeekFrom::Start(from)).map_err(|e| e.to_string())?;
        f.take(length).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    }
    Ok(json!({"size": size, "data": b64(&bytes)}))
}

/// Copy a file on another computer named `name`, read with `read(from)` (its size and the next stretch from
/// `from`), into this computer's Downloads folder, and answer `{saved}`, where it went. A file of that name there
/// already is kept: the copy gets a number.
pub(super) fn save_to_downloads(name: &str, read: impl Fn(u64) -> Res<(u64, Vec<u8>)>) -> Res<Value> {
    let dir = downloads();
    std::fs::create_dir_all(&dir).map_err(|e| format!("could not make {}: {e}", dir.display()))?;
    let dest = free_name(&dir, name);
    let part = dir.join(format!(".{}.part", dest.file_name().and_then(|n| n.to_str()).unwrap_or(name)));
    let copied = (|| -> Res<()> {
        let mut out = std::fs::File::create(&part).map_err(|e| format!("could not write {}: {e}", part.display()))?;
        let mut from = 0u64;
        loop {
            let (size, bytes) = read(from)?;
            std::io::Write::write_all(&mut out, &bytes)
                .map_err(|e| format!("could not write {}: {e}", part.display()))?;
            from += bytes.len() as u64;
            if from >= size || bytes.is_empty() {
                return Ok(());
            }
        }
    })();
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, &dest).map_err(|e| format!("could not finish {}: {e}", dest.display()))?;
    Ok(json!({"saved": dest.to_string_lossy()}))
}

/// This computer's Downloads folder.
fn downloads() -> PathBuf {
    dirs_home().join("Downloads")
}

/// `name` in `dir`, or `name (2)`, `name (3)`... when a file has it.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    (2..).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|p| !p.exists()).unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_stays_in_the_project_and_gives_a_stretch() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        std::fs::create_dir_all(dir.join("exports")).unwrap();
        std::fs::write(dir.join("exports/cut.mp4"), b"0123456789").unwrap();
        std::fs::write(tmp.path().join("secret.txt"), b"no").unwrap();
        let got = read(&dir, &json!({"path": "exports/cut.mp4", "from": 3, "length": 4})).unwrap();
        assert_eq!(unpack(&got).unwrap(), (10, b"3456".to_vec()));
        let abs = dir.join("exports/cut.mp4");
        assert_eq!(unpack(&read(&dir, &json!({"path": abs, "from": 8})).unwrap()).unwrap(), (10, b"89".to_vec()));
        assert!(read(&dir, &json!({"path": "../secret.txt"})).is_err());
        assert!(read(&dir, &json!({"path": tmp.path().join("secret.txt")})).is_err());
    }

    #[test]
    fn a_download_keeps_a_file_of_the_same_name() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(free_name(tmp.path(), "cut.mp4"), tmp.path().join("cut.mp4"));
        std::fs::write(tmp.path().join("cut.mp4"), b"").unwrap();
        std::fs::write(tmp.path().join("cut (2).mp4"), b"").unwrap();
        assert_eq!(free_name(tmp.path(), "cut.mp4"), tmp.path().join("cut (3).mp4"));
    }
}
