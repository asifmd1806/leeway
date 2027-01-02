//! Takes secrets out of text before it is written to a log or sent anywhere.
//!
//! Known values (saved keys, and environment variables whose names end in `_KEY`, `_TOKEN`, `_SECRET`,
//! `_PASSWORD` or `_PASSPHRASE`) become `[redacted:NAME]`. Text shaped like a common token (`sk-…`, `Bearer …`,
//! `AKIA…`, `ghp_…`, `xoxb-…`) becomes `[redacted]`. Values shorter than 8 characters are left, since they would
//! match ordinary words.

use regex::Regex;
use std::sync::{OnceLock, RwLock};

static KNOWN: RwLock<Vec<(String, String)>> = RwLock::new(Vec::new());

const SECRET_ENDINGS: [&str; 5] = ["_KEY", "_TOKEN", "_SECRET", "_PASSWORD", "_PASSPHRASE"];

/// Remember a secret's value, under the name it is shown as.
pub fn remember(name: &str, value: &str) {
    let value = value.trim();
    if value.chars().count() < 8 {
        return;
    }
    let mut known = KNOWN.write().unwrap_or_else(|e| e.into_inner());
    if let Some(slot) = known.iter_mut().find(|(n, _)| n == name) {
        slot.1 = value.to_string();
    } else {
        known.push((name.to_string(), value.to_string()));
    }
    // The longest first, so a value that holds another is replaced whole.
    known.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
}

/// Remember every environment variable whose name says it holds a secret.
pub fn remember_environment() {
    for (name, value) in std::env::vars() {
        let upper = name.to_ascii_uppercase();
        if SECRET_ENDINGS.iter().any(|e| upper.ends_with(e)) {
            remember(&name, &value);
        }
    }
}

fn shapes() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            r"(?i:bearer)\s+[A-Za-z0-9._~+/=-]{12,}",
            r"|\bsk-[A-Za-z0-9_-]{16,}",
            r"|\bAKIA[0-9A-Z]{16}\b",
            r"|\bgh[pousr]_[A-Za-z0-9]{20,}",
            r"|\bgithub_pat_[A-Za-z0-9_]{20,}",
            r"|\bxox[abprs]-[A-Za-z0-9-]{10,}",
        ))
        .expect("the token shapes are a valid pattern")
    })
}

/// `text` with every known secret and token shape taken out.
pub fn text(text: &str) -> String {
    let mut out = text.to_string();
    for (name, value) in KNOWN.read().unwrap_or_else(|e| e.into_inner()).iter() {
        if out.contains(value.as_str()) {
            out = out.replace(value.as_str(), &format!("[redacted:{name}]"));
        }
    }
    shapes().replace_all(&out, "[redacted]").into_owned()
}

/// Redaction for execution details in the app, in addition to known secrets and token shapes.
/// Hide credential assignments, request headers, URL userinfo and private key blocks; preserve
/// the surrounding diagnostic/action target. Arbitrary output is still sensitive: the app shows
/// it only on request and never uses it as proof of a side effect.
pub fn ui_text(input: &str) -> String {
    static PATTERNS: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let patterns = PATTERNS.get_or_init(|| {
        [
            (r"(?is)-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----.*?-----END (?:[A-Z0-9]+ )*PRIVATE KEY-----", "[redacted private key]"),
            (r"(?i)(https?://)[^/\s@]+@", "${1}[redacted]@"),
            // Header values may contain spaces; retain the header name but not the value.
            (r#"(?im)(\b(?:authorization|proxy-authorization|cookie|set-cookie|x-api-key)\s*:\s*)[^\r\n'"]+"#, "${1}[redacted]"),
            // Include env-style names (e.g. OPENAI_API_KEY), command options, JSON and query keys.
            (r#"(?i)(\b(?:[a-z0-9_-]*[_-])?(?:api[_-]?key|access[_-]?token|refresh[_-]?token|token|password|passwd|passphrase|client[_-]?secret|secret|private[_-]?key|credential)["']?\s*(?:=|:)\s*)(?:"[^"\r\n]*"|'[^'\r\n]*'|[^\s&,;}]+)"#, "${1}[redacted]"),
            (r#"(?i)(--(?:[a-z0-9_-]*[_-])?(?:api[_-]?key|access[_-]?token|refresh[_-]?token|token|password|passwd|passphrase|client[_-]?secret|secret|private[_-]?key|credential)\s+)(?:"[^"\r\n]*"|'[^'\r\n]*'|[^\s;,]+)"#, "${1}[redacted]"),
            (r#"(?i)(?:--user|-u)\s+(?:"[^"\r\n]*:[^"\r\n]*"|'[^'\r\n]*:[^'\r\n]*'|[^\s:]+:[^\s]+)"#, "--user [redacted]"),
        ].into_iter().map(|(p, replacement)| (Regex::new(p).expect("valid redaction pattern"), replacement)).collect()
    });
    let mut out = text(input);
    for (pattern, replacement) in patterns {
        out = pattern.replace_all(&out, *replacement).into_owned();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values_and_token_shapes_are_taken_out() {
        remember("ACME_API_KEY", "acme-0123456789-secret");
        remember("SHORT_KEY", "abc");
        let t = text("calling with acme-0123456789-secret, abc, Authorization: Bearer abcdefghijklmnop.qrs and sk-proj-AAAAAAAAAAAAAAAAAAAA");
        assert_eq!(t, "calling with [redacted:ACME_API_KEY], abc, Authorization: [redacted] and [redacted]");
        assert_eq!(text("ghp_0123456789abcdefghijABCD AKIAABCDEFGHIJKLMNOP"), "[redacted] [redacted]");
        assert_eq!(text("an ordinary line about skiing and bearers"), "an ordinary line about skiing and bearers");
        // A changed value replaces the old one under its name.
        remember("ACME_API_KEY", "acme-new-value-9876");
        assert_eq!(text("acme-new-value-9876"), "[redacted:ACME_API_KEY]");
    }
}
