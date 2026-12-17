//! Small helpers: JSON with comments, paths that must stay inside a folder, copying folders, running programs with a
//! time limit, and the variables plugins use in their settings.

use serde_json::Value;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Parse JSON that may have `//` and `/* */` comments and trailing commas (OpenCode's `opencode.jsonc`).
pub fn parse_jsonc(text: &str) -> anyhow::Result<Value> {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut in_str = false;
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                out.push(c);
                i += 1;
            }
            '/' if chars.get(i + 1) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i += 2;
            }
            ',' => {
                // A comma followed only by blanks (or comments) and then } or ] is a trailing comma.
                let mut j = i + 1;
                loop {
                    while j < chars.len() && chars[j].is_whitespace() {
                        j += 1;
                    }
                    if chars.get(j) == Some(&'/') && chars.get(j + 1) == Some(&'/') {
                        while j < chars.len() && chars[j] != '\n' {
                            j += 1;
                        }
                        continue;
                    }
                    if chars.get(j) == Some(&'/') && chars.get(j + 1) == Some(&'*') {
                        j += 2;
                        while j + 1 < chars.len() && !(chars[j] == '*' && chars[j + 1] == '/') {
                            j += 1;
                        }
                        j += 2;
                        continue;
                    }
                    break;
                }
                if !matches!(chars.get(j), Some('}') | Some(']')) {
                    out.push(',');
                }
                i += 1;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    Ok(serde_json::from_str(&out)?)
}

/// Read a JSON file (comments allowed when its name ends in `.jsonc`).
pub fn read_json(path: &Path) -> anyhow::Result<Value> {
    let text = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    let v = if path.extension().and_then(|e| e.to_str()) == Some("jsonc") {
        parse_jsonc(&text)
    } else {
        serde_json::from_str(&text).map_err(anyhow::Error::from)
    };
    v.map_err(|e| anyhow::anyhow!("{}: not valid JSON: {e}", path.display()))
}

/// `rel` inside `root`: relative, with no `..`, and (when it exists) not leading outside through a link.
pub fn inside(root: &Path, rel: &str) -> Option<PathBuf> {
    let rel = rel.trim();
    let rel = rel.strip_prefix("./").unwrap_or(rel);
    if rel.is_empty() || rel == "." {
        return Some(root.to_path_buf());
    }
    let p = Path::new(rel);
    if p.is_absolute() || p.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
        return None;
    }
    let full = root.join(p);
    if let (Ok(r), Ok(f)) = (root.canonicalize(), full.canonicalize()) {
        if !f.starts_with(&r) {
            return None;
        }
    }
    Some(full)
}

/// Copy a folder, leaving out `.git`. Links are copied as the files they point to, when those are inside `from`.
pub fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    let root = from.canonicalize()?;
    copy_inner(&root, &root, to)
}

fn copy_inner(root: &Path, from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let name = e.file_name();
        if name == ".git" {
            continue;
        }
        let src = e.path();
        let real = match src.canonicalize() {
            Ok(r) if r.starts_with(root) => r,
            _ => continue,
        };
        let dest = to.join(&name);
        if real.is_dir() {
            copy_inner(root, &real, &dest)?;
        } else {
            std::fs::copy(&real, &dest)?;
        }
    }
    Ok(())
}

/// Run `cmd` with stdin closed, returning (exit code, stdout, stderr), or an error after `limit`.
pub fn run(mut cmd: Command, limit: Duration) -> anyhow::Result<(i32, String, String)> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let t_out = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(o) = out.as_mut() {
            let _ = o.read_to_string(&mut s);
        }
        s
    });
    let t_err = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = err.as_mut() {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("stopped after {}s", limit.as_secs());
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    Ok((status.code().unwrap_or(-1), t_out.join().unwrap_or_default(), t_err.join().unwrap_or_default()))
}

/// What a plugin's settings may name: its folder, its data folder and the project folder. Hooks that aren't a
/// plugin's (from config.json) leave `root` and `data` empty, and get only the project folder.
#[derive(Clone, Debug, Default)]
pub struct Vars {
    pub root: PathBuf,
    pub data: PathBuf,
    pub project: Option<PathBuf>,
}

impl Vars {
    /// The environment variables a plugin's programs get, under every name the three harnesses use.
    pub fn env(&self) -> Vec<(String, String)> {
        let root = self.root.display().to_string();
        let data = self.data.display().to_string();
        let mut v = if root.is_empty() {
            vec![]
        } else {
            vec![
                ("CLAUDE_PLUGIN_ROOT".to_string(), root.clone()),
                ("CLAUDE_PLUGIN_DATA".to_string(), data.clone()),
                ("PLUGIN_ROOT".to_string(), root.clone()),
                ("PLUGIN_DATA".to_string(), data),
                ("LEEWAY_PLUGIN_DIR".to_string(), root),
            ]
        };
        if let Some(p) = &self.project {
            v.push(("CLAUDE_PROJECT_DIR".to_string(), p.display().to_string()));
        }
        v
    }

    /// Fill in `${CLAUDE_PLUGIN_ROOT}`, `${CLAUDE_PLUGIN_DATA}`, `${PLUGIN_ROOT}`, `${PLUGIN_DATA}`,
    /// `${CLAUDE_PROJECT_DIR}`, `${VAR}` and `${VAR:-default}` from the environment, and OpenCode's `{env:VAR}`.
    /// A variable that is not set is left as written, except that `${VAR:-default}` becomes the default.
    pub fn expand(&self, s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut rest = s;
        while let Some(i) = rest.find("${").or_else(|| rest.find("{env:")) {
            // Take whichever form comes first.
            let j = rest.find("${").unwrap_or(usize::MAX);
            let k = rest.find("{env:").unwrap_or(usize::MAX);
            let i = i.min(j).min(k);
            out.push_str(&rest[..i]);
            let opencode = k == i;
            let start = i + if opencode { 5 } else { 2 };
            let Some(end) = rest[start..].find('}') else {
                out.push_str(&rest[i..]);
                return out;
            };
            let inner = &rest[start..start + end];
            let whole = &rest[i..start + end + 1];
            let (name, default) = match inner.split_once(":-") {
                Some((n, d)) if !opencode => (n, Some(d)),
                _ => (inner, None),
            };
            match self.value(name) {
                Some(v) => out.push_str(&v),
                None => match default {
                    Some(d) => out.push_str(d),
                    None => out.push_str(whole),
                },
            }
            rest = &rest[start + end + 1..];
        }
        out.push_str(rest);
        out
    }

    fn value(&self, name: &str) -> Option<String> {
        match name {
            "CLAUDE_PLUGIN_ROOT" | "PLUGIN_ROOT" if !self.root.as_os_str().is_empty() => {
                Some(self.root.display().to_string())
            }
            "CLAUDE_PLUGIN_DATA" | "PLUGIN_DATA" if !self.data.as_os_str().is_empty() => {
                Some(self.data.display().to_string())
            }
            "CLAUDE_PROJECT_DIR" => self.project.as_ref().map(|p| p.display().to_string()),
            n if !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => std::env::var(n).ok(),
            _ => None,
        }
    }

    /// [`Vars::expand`] on every string in a JSON value.
    pub fn expand_json(&self, v: &Value) -> Value {
        match v {
            Value::String(s) => Value::String(self.expand(s)),
            Value::Array(a) => Value::Array(a.iter().map(|x| self.expand_json(x)).collect()),
            Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), self.expand_json(x))).collect()),
            other => other.clone(),
        }
    }
}

/// Letters, digits, `_` and `-`, which every name Leeway keeps uses.
pub fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
        && !s.starts_with('.')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn jsonc_comments_and_trailing_commas() {
        let v = parse_jsonc("{\n // a comment\n \"a\": \"x // not a comment\", /* b */ \"b\": [1, 2,],\n}").unwrap();
        assert_eq!(v, json!({"a": "x // not a comment", "b": [1, 2]}));
    }

    #[test]
    fn paths_stay_inside() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(inside(t.path(), "./a/b"), Some(t.path().join("a/b")));
        assert_eq!(inside(t.path(), "."), Some(t.path().to_path_buf()));
        assert_eq!(inside(t.path(), "../x"), None);
        assert_eq!(inside(t.path(), "/etc"), None);
    }

    #[test]
    fn variables() {
        let v = Vars { root: "/p".into(), data: "/d".into(), project: Some("/w".into()) };
        std::env::set_var("LEEWAY_MARKET_TEST_VAR", "yes");
        assert_eq!(v.expand("${CLAUDE_PLUGIN_ROOT}/s --data ${PLUGIN_DATA}"), "/p/s --data /d");
        assert_eq!(v.expand("${LEEWAY_MARKET_TEST_VAR} {env:LEEWAY_MARKET_TEST_VAR}"), "yes yes");
        assert_eq!(v.expand("${LEEWAY_MARKET_UNSET:-dflt} ${LEEWAY_MARKET_UNSET}"), "dflt ${LEEWAY_MARKET_UNSET}");
        assert_eq!(v.expand("${user_config.key}"), "${user_config.key}");
        assert_eq!(v.expand("${CLAUDE_PROJECT_DIR}"), "/w");
    }
}
