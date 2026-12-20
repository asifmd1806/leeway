//! The environment bash commands get (`shell_environment_policy`).
//!
//! Commands are not sandboxed, so this is not a security boundary; it keeps API keys and tokens out of commands for
//! people who ask for that, so the model does not see them in a command's output by accident.

use serde_json::Value;
use std::collections::BTreeMap;

pub const CORE_ENV: &[&str] = &[
    "HOME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "LOGNAME",
    "PATH",
    "SHELL",
    "TERM",
    "TMPDIR",
    "USER",
    "TZ",
    "LEEWAY_HOME",
    "LEEWAY_SESSION",
];
pub const DEFAULT_EXCLUDES: &[&str] = &["*KEY*", "*SECRET*", "*TOKEN*"];

/// Filter `env` by a policy object: `inherit` (all | core | none), `ignore_default_excludes` (false drops
/// *KEY*, *SECRET*, *TOKEN*), `exclude`, `include_only` (glob patterns, case-insensitive) and `set`.
pub fn filter_env(env: BTreeMap<String, String>, policy: Option<&Value>) -> BTreeMap<String, String> {
    let Some(p) = policy.and_then(Value::as_object).filter(|o| !o.is_empty()) else { return env };
    let inherit = p.get("inherit").and_then(Value::as_str).unwrap_or("all").to_lowercase();
    let mut out: BTreeMap<String, String> = match inherit.as_str() {
        "none" => BTreeMap::new(),
        "core" => env.into_iter().filter(|(k, _)| CORE_ENV.contains(&k.as_str())).collect(),
        _ => env,
    };
    let mut excludes: Vec<String> = vec![];
    if p.get("ignore_default_excludes") == Some(&Value::Bool(false)) {
        excludes.extend(DEFAULT_EXCLUDES.iter().map(|s| s.to_string()));
    }
    let strs = |k: &str| -> Vec<String> {
        p.get(k)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_uppercase).collect())
            .unwrap_or_default()
    };
    excludes.extend(strs("exclude"));
    let excludes: Vec<String> = excludes.iter().map(|s| s.to_uppercase()).collect();
    if !excludes.is_empty() {
        out.retain(|k, _| !excludes.iter().any(|pat| glob(pat, &k.to_uppercase())));
    }
    let only = strs("include_only");
    if !only.is_empty() {
        out.retain(|k, _| only.iter().any(|pat| glob(pat, &k.to_uppercase())));
    }
    if let Some(set) = p.get("set").and_then(Value::as_object) {
        for (k, v) in set {
            match v {
                Value::Null => {}
                Value::String(s) => {
                    out.insert(k.clone(), s.clone());
                }
                other => {
                    out.insert(k.clone(), other.to_string());
                }
            }
        }
    }
    out
}

/// Glob match with `*` and `?`.
pub fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti, mut star, mut mark) = (0usize, 0usize, None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn env() -> BTreeMap<String, String> {
        [("PATH", "/bin"), ("OPENAI_API_KEY", "k"), ("MY_TOKEN", "t"), ("FOO", "f")]
            .into_iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn policies() {
        assert_eq!(filter_env(env(), None).len(), 4);
        let out = filter_env(env(), Some(&json!({"ignore_default_excludes": false})));
        assert_eq!(out.keys().cloned().collect::<Vec<_>>(), vec!["FOO", "PATH"]);
        let out = filter_env(env(), Some(&json!({"inherit": "core", "set": {"X": 1}})));
        assert_eq!(out.keys().cloned().collect::<Vec<_>>(), vec!["PATH", "X"]);
        let out = filter_env(env(), Some(&json!({"include_only": ["f*"]})));
        assert_eq!(out.keys().cloned().collect::<Vec<_>>(), vec!["FOO"]);
        assert!(glob("*KEY*", "OPENAI_API_KEY"));
        assert!(!glob("A?C", "ABBC"));
    }
}
