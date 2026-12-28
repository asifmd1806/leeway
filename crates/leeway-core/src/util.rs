//! Small helpers shared by the crates.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Shared SHA-256 encoding from the existing host dependency (also used by its installer).
pub use leeway_host::sha256_hex;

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

/// How the first line of every tool result the model gets starts: `[full output: <path>, <n> bytes]`.
pub const OUTPUT_HEADER_PREFIX: &str = "[full output: ";

/// The first line of a tool result: where the tool's full output is kept and how big that file is. It goes first so
/// that later shortening, which keeps the start of a result, never drops it.
pub fn output_header(path: &Path) -> String {
    let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    format!("{OUTPUT_HEADER_PREFIX}{}, {bytes} bytes]", path.display())
}

/// A tool result split into its header line (when it has one) and the rest.
pub fn split_output_header(text: &str) -> (Option<&str>, &str) {
    if text.starts_with(OUTPUT_HEADER_PREFIX) {
        let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
        if first.ends_with(']') {
            return (Some(first), rest);
        }
    }
    (None, text)
}

/// A tool result without its header line, for showing to the person.
pub fn strip_output_header(text: &str) -> &str {
    split_output_header(text).1
}

/// Shorten a tool result's body to `limit` characters like [`truncate_middle`], keeping its header line whole.
pub fn truncate_tool_output(text: &str, limit: usize) -> String {
    match split_output_header(text) {
        (Some(header), body) => {
            let body = truncate_middle(body, limit, None);
            if body.is_empty() {
                header.to_string()
            } else {
                format!("{header}\n{body}")
            }
        }
        (None, body) => truncate_middle(body, limit, None),
    }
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
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into())
            .split(';')
            .map(str::to_string)
            .collect()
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

/// A plugin, plugin tool, workbench or workbench panel identifier: 1–64 ASCII letters, digits, underscores or hyphens.
/// This is a name syntax rule, not a general path validator or a policy for marketplace ids or agent names.
pub fn valid_extension_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Collapse each run of Unicode whitespace to a single ASCII space, dropping leading and trailing whitespace.
/// Callers that need a bounded preview apply their own character limit afterwards.
pub fn flatten_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_name_syntax() {
        for name in ["A", "9", "-", "_", "Foo_9-bar", &"x".repeat(64)] {
            assert!(valid_extension_name(name), "{name:?}");
        }
        for name in ["", "a.b", "../a", "a/b", "a\\b", "a:b", "a b", " a", "a\u{2003}b", "é", "a\n", &"x".repeat(65)] {
            assert!(!valid_extension_name(name), "{name:?}");
        }
    }

    #[test]
    fn flatten_preserves_words_and_unicode_content() {
        for (input, expected) in [
            ("", ""),
            ("  \t\r\n", ""),
            ("one", "one"),
            ("  one\t two\r\nthree  ", "one two three"),
            ("\u{2003}é\u{a0}世界\u{200b}🙂\u{2028}", "é 世界\u{200b}🙂"),
        ] {
            assert_eq!(flatten_whitespace(input), expected);
        }
        let long = "é".repeat(10_000);
        assert_eq!(flatten_whitespace(&long), long);
    }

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

    #[test]
    fn output_header_names_the_file_and_its_size() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t003_c1.txt");
        std::fs::write(&p, "x".repeat(1234)).unwrap();
        assert_eq!(output_header(&p), format!("[full output: {}, 1234 bytes]", p.display()));
    }

    #[test]
    fn header_survives_shortening() {
        let text = format!(
            "[full output: /s/log/outputs/t003_c1.txt, 120000 bytes]\n{}{}",
            "a".repeat(5000),
            "b".repeat(5000)
        );
        let short = truncate_tool_output(&text, 100);
        let (header, body) = split_output_header(&short);
        assert_eq!(header, Some("[full output: /s/log/outputs/t003_c1.txt, 120000 bytes]"));
        assert!(body.starts_with(&"a".repeat(50)));
        assert!(body.contains("chars truncated"));
        assert!(body.ends_with(&"b".repeat(50)));
        // Short enough already: unchanged.
        assert_eq!(truncate_tool_output("[full output: /x, 2 bytes]\nok", 100), "[full output: /x, 2 bytes]\nok");
        // No header: plain middle cut.
        assert!(truncate_tool_output(&"z".repeat(500), 10).contains("chars truncated"));
    }

    #[test]
    fn only_a_real_header_line_is_stripped() {
        assert_eq!(strip_output_header("[full output: /x, 3 bytes]\nabc"), "abc");
        assert_eq!(strip_output_header("[full output: /x, 3 bytes]"), "");
        assert_eq!(strip_output_header("abc"), "abc");
        assert_eq!(strip_output_header("[full output: not a header\nabc"), "[full output: not a header\nabc");
    }
}
