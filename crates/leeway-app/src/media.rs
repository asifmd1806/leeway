//! Serving artifact files to the window, so images, video and audio play and PDFs open in place.
//!
//! The window's content security policy lets it load nothing from disk, so files come through an address of their
//! own: `leeway-media://localhost/<session>/<artifact>` in the desktop app (a protocol it registers;
//! `http://leeway-media.localhost/...` on Windows), and `/media/<session>/<artifact>` from `leeway serve`. Both
//! answer with [`serve`]. Only files on a session's artifact list are served, looked up by id, so a page can't ask
//! for any other file. Byte ranges are answered, so video can seek without loading the whole file.

use leeway_core::artifact::{Index, Kind};
use leeway_core::session::Session;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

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
    fn text(status: u16, body: &str) -> Reply {
        Reply { status, headers: vec![("Content-Type", "text/plain; charset=utf-8".into())], body: body.as_bytes().to_vec() }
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
    let Ok(mut f) = std::fs::File::open(&file) else { return Reply::text(404, "the file is no longer there") };
    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut headers: Vec<(&'static str, String)> = vec![
        ("Content-Type", a.mime.clone()),
        ("Accept-Ranges", "bytes".into()),
        ("Cache-Control", "no-store".into()),
        ("X-Content-Type-Options", "nosniff".into()),
    ];
    // A page or a drawing could run scripts as the window: open it with none, in an origin of its own.
    if a.kind == Kind::Html || a.mime.starts_with("image/svg") {
        headers.push(("Content-Security-Policy", "sandbox; default-src 'none'; img-src data: 'self'; style-src 'unsafe-inline'; media-src 'self'".into()));
    }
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
        let opts = Add { title: None, kind: None, how: How::Saved, made_by: MadeBy::default(), turn: 0, copy_max: 1 << 20 };
        let (a, _) = add(&s.dir, &f, &opts).unwrap();
        (tmp, id, a.id)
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
}
