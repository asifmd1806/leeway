//! Small helpers shared by the crates.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since the Unix epoch.
pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Keep the head and tail of `text` within `limit` characters, with a marker saying how much was cut and where the
/// full text is.
pub fn truncate_middle(text: &str, limit: usize, full_path: Option<&str>) -> String {
    let total = text.chars().count();
    if limit == 0 || total <= limit {
        return text.to_string();
    }
    let head = limit / 2;
    let tail = limit - head;
    let removed = total - head - tail;
    let head_s: String = text.chars().take(head).collect();
    let tail_s: String = text.chars().skip(total - tail).collect();
    let where_ = full_path.map(|p| format!("; full output: {p}")).unwrap_or_default();
    format!("{head_s}\n…[{removed} chars truncated{where_}]…\n{tail_s}")
}

/// The MIME type of image bytes (png, jpeg, gif, webp), or None.
pub fn image_mime(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Read an image file and return (mime, base64 data).
pub fn load_image(path: &Path, max_bytes: u64) -> Result<(String, String), String> {
    use base64::Engine;
    let meta = std::fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if meta.len() > max_bytes {
        return Err(format!("{} is {} bytes, over the {max_bytes}-byte image limit", path.display(), meta.len()));
    }
    let data = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mime = image_mime(&data).ok_or_else(|| format!("{} is not a png, jpeg, gif or webp image", path.display()))?;
    Ok((mime.to_string(), base64::engine::general_purpose::STANDARD.encode(&data)))
}

/// A new session id: time-ordered and unique enough for one machine.
pub fn new_session_id() -> String {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs();
    let (y, mo, da, h, mi, s) = civil(secs);
    let nanos = d.subsec_nanos() ^ (std::process::id().wrapping_mul(2654435761));
    format!("{y:04}{mo:02}{da:02}-{h:02}{mi:02}{s:02}-{:06x}", nanos & 0xff_ffff)
}

/// UTC calendar fields for a Unix time (days-from-civil, inverted).
pub fn civil(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d, (rem / 3600) as u32, ((rem % 3600) / 60) as u32, (rem % 60) as u32)
}

/// `name` found on the PATH (with the PATHEXT endings on Windows), or a path that exists.
pub fn on_path(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if p.components().count() > 1 {
        return p.is_file().then(|| p.to_path_buf());
    }
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into()).split(';').map(str::to_string).collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&std::env::var_os("PATH")?) {
        for e in &exts {
            let f = dir.join(format!("{name}{e}"));
            if f.is_file() {
                return Some(f);
            }
        }
    }
    None
}

/// The program to start for `name`: `python3` falls back to `python` (and `py` on Windows), where Python is usually
/// installed under another name.
pub fn program(name: &str) -> String {
    if name == "python3" && on_path(name).is_none() {
        for alt in ["python", "py"] {
            if on_path(alt).is_some() {
                return alt.to_string();
            }
        }
    }
    name.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_in_the_middle() {
        let t = "a".repeat(10) + &"b".repeat(10);
        let out = truncate_middle(&t, 4, Some("/tmp/x"));
        assert!(out.starts_with("aa\n…[16 chars truncated; full output: /tmp/x]…\nbb"));
        assert_eq!(truncate_middle("short", 100, None), "short");
        // multibyte text is cut on character boundaries
        let out = truncate_middle(&"é".repeat(50), 10, None);
        assert!(out.contains("40 chars truncated"));
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(civil(1_796_731_200), (2026, 12, 8, 12, 0, 0));
    }

    #[test]
    fn detects_images() {
        assert_eq!(image_mime(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(image_mime(b"hello"), None);
    }
}
