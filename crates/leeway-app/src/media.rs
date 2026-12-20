//! Serving artifact files to the window, so images, video and audio play and PDFs open in place.
//!
//! The window's content security policy lets it load nothing from disk, so files come through an address of their
//! own: `leeway-media://localhost/<session>/<artifact>` in the desktop app (a protocol it registers;
//! `http://leeway-media.localhost/...` on Windows), and `/media/<session>/<artifact>` from `leeway serve`. Both
//! answer with [`serve`]. Only files on a session's artifact list are served, looked up by id, so a page can't ask
//! for any other file. Byte ranges are answered, so video can seek without loading the whole file.
//!
//! The open session's own pictures, recordings and videos (the Files view's previews, and pictures in a reply's
//! Markdown) come the same way under `file/`: `leeway-media://localhost/file/<root>/<path>`, answered by
//! [`serve_file`] from the session's folders only.

use crate::files;
use leeway_core::artifact::{Index, Kind};
use leeway_core::session::Session;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The most bytes one answer carries: a player asks for the rest in further ranges.
const CHUNK: u64 = 4 << 20;
/// A request without a range gets the whole file up to this size, and the first [`CHUNK`] beyond it.
const WHOLE: u64 = 64 << 20;

/// An answer to a request for an artifact's file.
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn text(status: u16, body: &str) -> Reply {
        Reply {
            status,
            headers: vec![("Content-Type", "text/plain; charset=utf-8".into())],
            body: body.as_bytes().to_vec(),
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// Answer a request for `path` (`/<session>/<artifact>`, anything after `?` ignored), with the request's `Range`
/// header if it had one, from the sessions under `root`.
pub fn serve(root: &Path, path: &str, range: Option<&str>) -> Reply {
    let path = path.split(['?', '#']).next().unwrap_or("");
    let mut parts = path.trim_start_matches('/').split('/');
    let (Some(session), Some(id), None) = (parts.next(), parts.next(), parts.next()) else {
        return Reply::text(404, "not found");
    };
    let Some(s) = Session::find_exact(root, session) else { return Reply::text(404, "no such session") };
    let index = Index::load(&s.dir);
    let Some(a) = index.get(id) else { return Reply::text(404, "no such artifact") };
    let file = a.path(&s.dir);
    let Ok(f) = std::fs::File::open(&file) else { return Reply::text(404, "the file is no longer there") };
    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    // A page or a drawing could run scripts as the window: open it with none, in an origin of its own.
    let sandbox = a.kind == Kind::Html || a.mime.starts_with("image/svg");
    answer(f, size, &a.mime, sandbox, range)
}

/// Answer for one of the open session's own files (`/<root>/<path>`, or `/abs/<absolute path>`, the path
/// percent-encoded), for the Files view's previews and the pictures a reply shows. Only pictures, recordings and
/// videos are served (see [`files::media_type`]), and only from the session's folders, links included. A file on
/// another computer is read whole (up to [`REMOTE_LIMIT`]) and kept a little while in `cache`, so a player's ranges
/// don't each read it again.
pub fn serve_file(roots: &[files::Root], path: &str, range: Option<&str>, cache: &Cache) -> Reply {
    let (r, parts, mime) = match place(roots, path) {
        Ok(p) => p,
        Err(reply) => return reply,
    };
    let sandbox = mime.starts_with("image/svg");
    match r.host.local_file(&r.path, &parts) {
        Ok(Some(file)) => {
            let Ok(f) = std::fs::File::open(&file) else { return Reply::text(404, "the file is no longer there") };
            let size = f.metadata().map(|m| m.len()).unwrap_or(0);
            answer(f, size, mime, sandbox, range)
        }
        Ok(None) => match remote_bytes(r, &parts, cache) {
            Ok(bytes) => {
                let size = bytes.len() as u64;
                answer(std::io::Cursor::new(bytes.as_slice()), size, mime, sandbox, range)
            }
            Err(reply) => reply,
        },
        Err(e) => Reply::text(404, &e),
    }
}

/// The type of the file a [`serve_file`] path names, from its name alone: what this computer needs to answer for a
/// file that the session's host reads (see [`file_part`]).
pub fn file_type(path: &str) -> Option<&'static str> {
    let path = path.split(['?', '#']).next().unwrap_or("");
    let (_, enc) = path.trim_start_matches('/').split_once('/')?;
    files::media_type(&decode(enc)?)
}

/// Up to `length` bytes (at most [`CHUNK`]) from `from` of the file a [`serve_file`] path names, with the file's
/// size: how the computer a session runs on answers the window's previews when the window is on another computer,
/// which plays them with [`serve_read`].
pub fn file_part(
    roots: &[files::Root],
    path: &str,
    from: u64,
    length: u64,
    cache: &Cache,
) -> Result<(u64, Vec<u8>), String> {
    let why = |r: Reply| String::from_utf8_lossy(&r.body).to_string();
    let (r, parts, _) = place(roots, path).map_err(why)?;
    let length = length.min(CHUNK);
    match r.host.local_file(&r.path, &parts)? {
        Some(file) => {
            let mut f = std::fs::File::open(&file).map_err(|_| "the file is no longer there".to_string())?;
            let size = f.metadata().map(|m| m.len()).unwrap_or(0);
            let mut bytes = vec![];
            if from < size && length > 0 {
                f.seek(SeekFrom::Start(from)).map_err(|e| e.to_string())?;
                f.take(length).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            }
            Ok((size, bytes))
        }
        None => {
            let bytes = remote_bytes(r, &parts, cache).map_err(why)?;
            let size = bytes.len() as u64;
            let start = from.min(size) as usize;
            let end = (from.saturating_add(length)).min(size) as usize;
            Ok((size, bytes[start..end].to_vec()))
        }
    }
}

/// The root, path and type of the file a [`serve_file`] path names, or the answer that says why there is none.
fn place<'a>(roots: &'a [files::Root], path: &str) -> Result<(&'a files::Root, Vec<String>, &'static str), Reply> {
    let path = path.split(['?', '#']).next().unwrap_or("");
    let Some((root, enc)) = path.trim_start_matches('/').split_once('/') else {
        return Err(Reply::text(404, "not found"));
    };
    let Some(want) = decode(enc) else { return Err(Reply::text(400, "bad path")) };
    let (id, rel) = if root == "abs" {
        match files::locate(roots, &want) {
            Some(found) => found,
            None => return Err(Reply::text(404, "not in this session's folders")),
        }
    } else {
        match root.parse::<usize>() {
            Ok(id) => (id, want),
            Err(_) => return Err(Reply::text(404, "not found")),
        }
    };
    let Some(mime) = files::media_type(&rel) else { return Err(Reply::text(415, "not a picture, recording or video")) };
    let Some(r) = roots.get(id) else { return Err(Reply::text(404, "no such folder")) };
    let Ok(parts) = files::components(&rel) else { return Err(Reply::text(404, "not found")) };
    if parts.is_empty() {
        return Err(Reply::text(404, "not found"));
    }
    Ok((r, parts, mime))
}

/// A file on another computer, read whole (up to [`REMOTE_LIMIT`]) or taken from `cache`.
fn remote_bytes(r: &files::Root, parts: &[String], cache: &Cache) -> Result<Arc<Vec<u8>>, Reply> {
    let key = format!("{}\n{}", r.info.label, parts.join("/"));
    Ok(match cache.get(&key) {
        Some(b) => b,
        None => match r.host.read(&r.path, parts, REMOTE_LIMIT + 1) {
            Ok(b) if b.size as usize > REMOTE_LIMIT || b.bytes.len() > REMOTE_LIMIT => {
                return Err(Reply::text(413, "too big to show from the other computer"));
            }
            Ok(b) => cache.put(key, b.bytes),
            Err(e) => return Err(Reply::text(404, &e)),
        },
    })
}

/// A picture, recording or video at `file` on this computer, of type `mime`.
pub fn serve_path(file: &Path, mime: &str, range: Option<&str>) -> Reply {
    let Ok(f) = std::fs::File::open(file) else { return Reply::text(404, "the file is no longer there") };
    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    answer(f, size, mime, mime.starts_with("image/svg"), range)
}

/// A picture, recording or video on another computer, of type `mime`, read with `read(from, length)`, which gives
/// the file's size and up to `length` bytes from `from`: only the range asked for is read, and a request without a
/// range gets the whole file up to [`REMOTE_LIMIT`].
pub fn serve_read(mime: &str, range: Option<&str>, read: impl Fn(u64, u64) -> Result<(u64, Vec<u8>), String>) -> Reply {
    serve_read_as(mime, mime.starts_with("image/svg"), range, read)
}

/// [`serve_read`] for any file the window shows, `sandbox` when it could run scripts as the window (a page or a
/// drawing): an artifact of a chat on another computer.
pub fn serve_read_as(
    mime: &str,
    sandbox: bool,
    range: Option<&str>,
    read: impl Fn(u64, u64) -> Result<(u64, Vec<u8>), String>,
) -> Reply {
    let (size, first) = match read(0, if range.is_some() { 0 } else { CHUNK }) {
        Ok(r) => r,
        Err(e) => return Reply::text(404, &e),
    };
    let (start, end) = match range.map(|r| parse_range(r, size)) {
        Some(Some(r)) => r,
        Some(None) => {
            let mut headers = media_headers(mime, sandbox);
            headers.push(("Content-Range", format!("bytes */{size}")));
            return Reply { status: 416, headers, body: vec![] };
        }
        None => {
            if size as usize > REMOTE_LIMIT {
                return Reply::text(413, "too big to show from the other computer");
            }
            let mut body = first;
            while (body.len() as u64) < size {
                match read(body.len() as u64, CHUNK) {
                    Ok((_, more)) if !more.is_empty() => body.extend(more),
                    Ok(_) => break,
                    Err(e) => return Reply::text(404, &e),
                }
            }
            let mut headers = media_headers(mime, sandbox);
            headers.push(("Content-Length", body.len().to_string()));
            return Reply { status: 200, headers, body };
        }
    };
    let end = end.min(start + CHUNK - 1).min(size.saturating_sub(1));
    let body = match read(start, end + 1 - start) {
        Ok((_, b)) => b,
        Err(e) => return Reply::text(404, &e),
    };
    let mut headers = media_headers(mime, sandbox);
    headers.push(("Content-Range", format!("bytes {start}-{}/{size}", start + body.len().max(1) as u64 - 1)));
    headers.push(("Content-Length", body.len().to_string()));
    Reply { status: 206, headers, body }
}

/// The most a file on another computer can be to be previewed: it is read whole, over SSH.
pub const REMOTE_LIMIT: usize = 64 << 20;

/// Files read from another computer, kept for a short while so a player's ranges are answered from memory: the
/// last few, by root and path.
#[derive(Default)]
pub struct Cache(Mutex<Vec<Cached>>);

/// A file in the [`Cache`]: its root and path, when it was read, and its bytes.
type Cached = (String, Instant, Arc<Vec<u8>>);

const CACHE_KEEP: Duration = Duration::from_secs(60);
const CACHE_FILES: usize = 2;

impl Cache {
    fn get(&self, key: &str) -> Option<Arc<Vec<u8>>> {
        let mut c = self.0.lock().ok()?;
        c.retain(|(_, at, _)| at.elapsed() < CACHE_KEEP);
        c.iter().find(|(k, _, _)| k == key).map(|(_, _, b)| b.clone())
    }

    fn put(&self, key: String, bytes: Vec<u8>) -> Arc<Vec<u8>> {
        let b = Arc::new(bytes);
        if let Ok(mut c) = self.0.lock() {
            c.retain(|(k, _, _)| *k != key);
            c.insert(0, (key, Instant::now(), b.clone()));
            c.truncate(CACHE_FILES);
        }
        b
    }
}

/// `s` with its `%XX` escapes decoded, as UTF-8; None when it isn't.
pub fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The answer for a file of `size` bytes read from `f`: the whole of it, or the range asked for.
fn media_headers(mime: &str, sandbox: bool) -> Vec<(&'static str, String)> {
    let mut headers: Vec<(&'static str, String)> = vec![
        ("Content-Type", mime.to_string()),
        ("Accept-Ranges", "bytes".into()),
        ("Cache-Control", "no-store".into()),
        ("X-Content-Type-Options", "nosniff".into()),
    ];
    if sandbox {
        headers.push((
            "Content-Security-Policy",
            "sandbox; default-src 'none'; img-src data: 'self'; style-src 'unsafe-inline'; media-src 'self'".into(),
        ));
    }
    headers
}

fn answer(mut f: impl Read + Seek, size: u64, mime: &str, sandbox: bool, range: Option<&str>) -> Reply {
    let mut headers = media_headers(mime, sandbox);
    let (start, end) = match range.map(|r| parse_range(r, size)) {
        Some(Some(r)) => r,
        Some(None) => {
            headers.push(("Content-Range", format!("bytes */{size}")));
            return Reply { status: 416, headers, body: vec![] };
        }
        None if size <= WHOLE => {
            let mut body = Vec::with_capacity(size as usize);
            if f.read_to_end(&mut body).is_err() {
                return Reply::text(500, "could not read the file");
            }
            headers.push(("Content-Length", body.len().to_string()));
            return Reply { status: 200, headers, body };
        }
        None => (0, size - 1),
    };
    let end = end.min(start + CHUNK - 1).min(size.saturating_sub(1));
    let mut body = vec![0; (end + 1 - start) as usize];
    if f.seek(SeekFrom::Start(start)).and_then(|_| f.read_exact(&mut body)).is_err() {
        return Reply::text(500, "could not read the file");
    }
    headers.push(("Content-Range", format!("bytes {start}-{end}/{size}")));
    headers.push(("Content-Length", body.len().to_string()));
    Reply { status: 206, headers, body }
}

/// The first range of a `Range: bytes=...` header as inclusive offsets within `size`; None when it can't be served.
fn parse_range(h: &str, size: u64) -> Option<(u64, u64)> {
    let spec = h.trim().strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = spec.split_once('-')?;
    if size == 0 {
        return None;
    }
    let (start, end) = match (a.trim(), b.trim()) {
        ("", n) => {
            let n: u64 = n.parse().ok()?;
            (size.saturating_sub(n), size - 1)
        }
        (s, "") => (s.parse().ok()?, size - 1),
        (s, e) => (s.parse().ok()?, e.parse::<u64>().ok()?.min(size - 1)),
    };
    (start <= end && start < size).then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use leeway_core::artifact::{add, Add, How, MadeBy};

    fn setup() -> (tempfile::TempDir, String, String) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("sessions");
        let s = Session::create(&root, tmp.path(), &leeway_core::Config::default()).unwrap();
        let id = s.load_meta().unwrap().session_id;
        let f = tmp.path().join("clip.webm");
        std::fs::write(&f, (0..100u8).collect::<Vec<_>>()).unwrap();
        let opts =
            Add { title: None, kind: None, how: How::Saved, made_by: MadeBy::default(), turn: 0, copy_max: 1 << 20 };
        let (a, _) = add(&s.dir, &f, &opts).unwrap();
        (tmp, id, a.id)
    }

    #[test]
    fn a_file_on_another_computer_is_read_a_range_at_a_time() {
        let file: Vec<u8> = (0..100u8).collect();
        let asked = Mutex::new(Vec::new());
        let read = |from: u64, length: u64| {
            asked.lock().unwrap().push((from, length));
            let from = (from as usize).min(file.len());
            let to = (from + length as usize).min(file.len());
            Ok((file.len() as u64, file[from..to].to_vec()))
        };
        let r = serve_read("video/mp4", Some("bytes=10-19"), read);
        assert_eq!(
            (r.status, r.body.clone(), r.header("content-range")),
            (206, (10..20u8).collect::<Vec<_>>(), Some("bytes 10-19/100"))
        );
        assert_eq!(asked.lock().unwrap().last(), Some(&(10, 10)), "only the range is read");
        let r = serve_read("image/png", None, read);
        assert_eq!((r.status, r.body.len()), (200, 100));
        assert_eq!(serve_read("video/mp4", Some("bytes=200-"), read).status, 416);
        assert_eq!(serve_read("video/mp4", None, |_, _| Err("gone".into())).status, 404);
    }

    #[test]
    fn serves_whole_files_and_ranges() {
        let (tmp, s, a) = setup();
        let root = tmp.path().join("sessions");
        let r = serve(&root, &format!("/{s}/{a}"), None);
        assert_eq!((r.status, r.body.len(), r.header("content-type")), (200, 100, Some("video/webm")));
        let r = serve(&root, &format!("/{s}/{a}?x=1"), Some("bytes=10-19"));
        assert_eq!((r.status, r.body.clone()), (206, (10..20u8).collect::<Vec<_>>()));
        assert_eq!(r.header("content-range"), Some("bytes 10-19/100"));
        let r = serve(&root, &format!("/{s}/{a}"), Some("bytes=90-"));
        assert_eq!((r.status, r.body.len()), (206, 10));
        let r = serve(&root, &format!("/{s}/{a}"), Some("bytes=-5"));
        assert_eq!(r.body, (95..100u8).collect::<Vec<_>>());
        assert_eq!(serve(&root, &format!("/{s}/{a}"), Some("bytes=200-")).status, 416);
    }

    #[test]
    fn serves_only_listed_artifacts() {
        let (tmp, s, a) = setup();
        let root = tmp.path().join("sessions");
        assert_eq!(serve(&root, &format!("/{s}/000000000000"), None).status, 404);
        assert_eq!(serve(&root, &format!("/../{a}"), None).status, 404);
        assert_eq!(serve(&root, &format!("/{s}/../../etc/passwd"), None).status, 404);
        assert_eq!(serve(&root, "/nope/x", None).status, 404);
    }

    #[test]
    fn serves_the_sessions_own_media_only() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("app");
        std::fs::create_dir_all(dir.join("docs/shots")).unwrap();
        std::fs::write(dir.join("docs/shots/a b.png"), (0..50u8).collect::<Vec<_>>()).unwrap();
        std::fs::write(dir.join("notes.txt"), "secret").unwrap();
        std::fs::write(tmp.path().join("outside.png"), "x").unwrap();
        let roots = files::roots(&[(leeway_core::project::Folder::local(&dir), "working")]);
        let cache = Cache::default();
        let r = serve_file(&roots, "/0/docs%2Fshots%2Fa%20b.png", None, &cache);
        assert_eq!((r.status, r.body.len(), r.header("content-type")), (200, 50, Some("image/png")));
        let r = serve_file(&roots, "/0/docs%2Fshots%2Fa%20b.png?v=1", Some("bytes=10-19"), &cache);
        assert_eq!((r.status, r.body.clone()), (206, (10..20u8).collect::<Vec<_>>()));
        let abs = dir.join("docs/shots/a b.png").display().to_string().replace(' ', "%20");
        assert_eq!(serve_file(&roots, &format!("/abs/{abs}"), None, &cache).status, 200);
        // Only pictures, recordings and videos, and only inside the folders.
        assert_eq!(serve_file(&roots, "/0/notes.txt", None, &cache).status, 415);
        assert_eq!(serve_file(&roots, "/0/..%2Foutside.png", None, &cache).status, 404);
        let out = tmp.path().join("outside.png").display().to_string();
        assert_eq!(serve_file(&roots, &format!("/abs/{out}"), None, &cache).status, 404);
        assert_eq!(serve_file(&roots, "/3/a.png", None, &cache).status, 404);
        assert_eq!(serve_file(&roots, "/0/%ZZ.png", None, &cache).status, 400);
        let svg = {
            std::fs::write(dir.join("d.svg"), "<svg/>").unwrap();
            serve_file(&roots, "/0/d.svg", None, &cache)
        };
        assert!(svg.header("content-security-policy").is_some_and(|c| c.starts_with("sandbox")));
    }

    /// Runs the remote host's scripts here, standing in for SSH.
    struct HereSh;
    impl files::Exec for HereSh {
        fn label(&self) -> String {
            "ssh here".into()
        }
        fn run(&self, script: &str, args: &[&str], _stdin: &[u8]) -> Result<Vec<u8>, String> {
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg(script)
                .arg("sh")
                .args(args)
                .output()
                .map_err(|e| e.to_string())?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
            }
            Ok(out.stdout)
        }
    }

    #[cfg(unix)]
    #[test]
    fn serves_media_from_another_computer_by_ranges_from_one_read() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("clip.webm"), (0..100u8).collect::<Vec<_>>()).unwrap();
        let path = tmp.path().display().to_string();
        let info = files::RootInfo {
            id: 0,
            name: "w".into(),
            label: format!("box:{path}"),
            role: "working".into(),
            host: "ssh box".into(),
        };
        let roots = vec![files::Root { info, path, host: Box::new(files::Remote { exec: HereSh }) }];
        let cache = Cache::default();
        let r = serve_file(&roots, "/0/clip.webm", Some("bytes=90-"), &cache);
        assert_eq!(
            (r.status, r.body.clone(), r.header("content-type")),
            (206, (90..100u8).collect::<Vec<_>>(), Some("video/webm"))
        );
        // The next range comes from memory: the file is gone from the other computer, and it still answers.
        std::fs::remove_file(tmp.path().join("clip.webm")).unwrap();
        assert_eq!(serve_file(&roots, "/0/clip.webm", Some("bytes=0-9"), &cache).body, (0..10u8).collect::<Vec<_>>());
        assert_eq!(serve_file(&roots, "/0/other.png", None, &cache).status, 404);
    }
}
