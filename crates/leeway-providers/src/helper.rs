//! Keys and headers that a command prints, fetched when a call needs them: a provider's `api_key_command` prints its
//! API key, its `headers_command` prints extra headers. What a command printed is reused for `key_command_ttl_s`
//! (an hour by default), and dropped when the API turns it down (HTTP 401 or 403), so the next call runs the command
//! again. A command that renews a sign-in before printing a token thus asks for approval when a message is sent.
//!
//! The command runs in the shell (`sh -c`, or `cmd /C` on Windows) with no input. It may open a browser or a
//! system dialog to ask for approval, or the terminal directly (`/dev/tty`) when Leeway runs in one; Leeway waits up
//! to five minutes for it. When it fails, the error says what it wrote on its standard error.

use crate::http;
use leeway_core::provider::ProviderError;
use leeway_core::Config;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long a command's output is reused when the provider doesn't say.
pub const DEFAULT_TTL: Duration = Duration::from_secs(3600);

/// How long a command may take, approval prompts included.
const TIMEOUT: Duration = Duration::from_secs(300);

type Slot = Arc<Mutex<Option<(String, Instant)>>>;

/// The last output of each command, by command line. Each has its own lock, so calls that need the same command at
/// the same moment wait for one run, while other commands run freely.
fn slot(command: &str) -> Slot {
    static SLOTS: OnceLock<Mutex<HashMap<String, Slot>>> = OnceLock::new();
    let mut slots = SLOTS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    slots.entry(command.to_string()).or_default().clone()
}

/// What `command` prints: its last output while that is younger than `ttl`, else a new run's.
pub fn output(command: &str, ttl: Duration) -> Result<String, String> {
    let slot = slot(command);
    let mut held = slot.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((out, at)) = held.as_ref() {
        if at.elapsed() < ttl {
            return Ok(out.clone());
        }
    }
    let out = run(command)?;
    *held = Some((out.clone(), Instant::now()));
    Ok(out)
}

/// Drop `command`'s last output, so the next call runs it again.
pub fn forget(command: &str) {
    *slot(command).lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn shell(command: &str) -> Command {
    if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", command]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        c
    }
}

/// The last `n` characters of `text`, trimmed.
fn tail(text: &str, n: usize) -> String {
    let t = text.trim();
    let count = t.chars().count();
    if count <= n {
        t.to_string()
    } else {
        format!("…{}", t.chars().skip(count - n).collect::<String>())
    }
}

/// Run `command` and return what it printed, trimmed.
pub fn run(command: &str) -> Result<String, String> {
    run_with_timeout(command, TIMEOUT)
}

fn run_with_timeout(command: &str, timeout: Duration) -> Result<String, String> {
    let mut child = shell(command)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("couldn't run `{command}`: {e}"))?;
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            String::from_utf8_lossy(&buf).into_owned()
        })
    };
    let out = read(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = read(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if started.elapsed() < timeout => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("`{command}` didn't finish within {} seconds", timeout.as_secs()));
            }
            Err(e) => return Err(format!("couldn't wait for `{command}`: {e}")),
        }
    };
    let stdout = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();
    if !status.success() {
        let said = if stderr.trim().is_empty() { tail(&stdout, 400) } else { tail(&stderr, 400) };
        let code = status.code().map(|c| format!("exit code {c}")).unwrap_or_else(|| "stopped by a signal".into());
        return Err(if said.is_empty() {
            format!("`{command}` failed ({code})")
        } else {
            format!("`{command}` failed ({code}): {said}")
        });
    }
    let printed = stdout.trim();
    if printed.is_empty() {
        return Err(format!("`{command}` printed nothing"));
    }
    Ok(printed.to_string())
}

/// Headers from a command's output: a JSON object of strings, or one `Name: value` per line.
pub fn parse_headers(text: &str) -> Result<Vec<(String, String)>, String> {
    let text = text.trim();
    if text.starts_with('{') {
        let v: Value =
            serde_json::from_str(text).map_err(|e| format!("its output isn't a JSON object of headers: {e}"))?;
        let o = v.as_object().ok_or("its output isn't a JSON object of headers")?;
        return o
            .iter()
            .map(|(k, v)| match v.as_str() {
                Some(s) => Ok((k.trim().to_string(), s.trim().to_string())),
                None => Err(format!("header {k} isn't a string")),
            })
            .filter(|r| r.as_ref().map(|(k, _)| !k.is_empty()).unwrap_or(true))
            .collect();
    }
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| match l.split_once(':') {
            Some((k, v)) if !k.trim().is_empty() => Ok((k.trim().to_string(), v.trim().to_string())),
            _ => Err(format!("{l:?} isn't a \"Name: value\" header")),
        })
        .collect()
}

/// How a provider gets its API key and extra headers: from commands when it has them, else from the saved key or
/// the environment variable, and the `headers` it is configured with.
#[derive(Clone, Debug, Default)]
pub struct Auth {
    pub key_env: String,
    provider: String,
    key_command: Option<String>,
    headers: BTreeMap<String, String>,
    headers_command: Option<String>,
    ttl: Duration,
}

fn non_empty(s: &Option<String>) -> Option<String> {
    s.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

impl Auth {
    /// The provider's sign-in from `c`, with its key in `key_env` when no command prints it.
    pub fn new(c: &Config, key_env: impl Into<String>) -> Auth {
        Auth {
            key_env: key_env.into(),
            provider: c.provider.trim().to_string(),
            key_command: non_empty(&c.api_key_command),
            headers: c.headers.clone(),
            headers_command: non_empty(&c.headers_command),
            ttl: c.key_command_ttl_s.map(Duration::from_secs).unwrap_or(DEFAULT_TTL),
        }
    }

    /// " for NAME", naming the provider in an error, when it is known.
    fn for_provider(&self) -> String {
        if self.provider.is_empty() {
            String::new()
        } else {
            format!(" for {}", self.provider)
        }
    }

    /// Whether the key comes from a command.
    pub fn key_from_command(&self) -> bool {
        self.key_command.is_some()
    }

    /// Whether the key or the headers come from a command.
    pub fn runs_commands(&self) -> bool {
        self.key_command.is_some() || self.headers_command.is_some()
    }

    /// The API key: the key command's output, else the key saved or in the environment under `key_env`.
    pub fn key(&self) -> Result<Option<String>, ProviderError> {
        match &self.key_command {
            Some(cmd) => output(cmd, self.ttl)
                .map(Some)
                .map_err(|e| ProviderError::Other(format!("couldn't get the API key{}: {e}", self.for_provider()))),
            None => Ok(http::api_key(&self.key_env)),
        }
    }

    /// The extra headers: the configured ones with their variables filled in, then the headers command's, which win
    /// over a configured header of the same name.
    pub fn headers(&self) -> Result<Vec<(String, String)>, ProviderError> {
        let mut out = http::extra_headers(&self.headers);
        if let Some(cmd) = &self.headers_command {
            let fail =
                |e: String| ProviderError::Other(format!("couldn't get the headers{}: {e}", self.for_provider()));
            let text = output(cmd, self.ttl).map_err(fail)?;
            for (k, v) in parse_headers(&text).map_err(|e| fail(format!("`{cmd}`: {e}")))? {
                out.retain(|(h, _)| !h.eq_ignore_ascii_case(&k));
                out.push((k, v));
            }
        }
        Ok(out)
    }

    /// Drop what the commands printed, after the API turned it down.
    pub fn forget(&self) {
        for cmd in [&self.key_command, &self.headers_command].into_iter().flatten() {
            forget(cmd);
        }
    }
}

/// Whether `key` looks like a signed token (a JWT, such as a Microsoft Entra ID or other OAuth access token) rather
/// than a plain API key.
pub fn is_token(key: &str) -> bool {
    let parts: Vec<&str> = key.split('.').collect();
    parts.len() == 3
        && key.starts_with("eyJ")
        && parts.iter().all(|p| {
            !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'=')
        })
}

/// Whether an error is the API turning the key or headers down.
pub fn refused(e: &ProviderError) -> bool {
    matches!(e.status(), Some(401 | 403))
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    #[test]
    fn output_is_kept_until_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let count = dir.path().join("count");
        let cmd = format!("echo x >> '{0}'; printf 'key-%s' \"$(wc -l < '{0}' | tr -d ' ')\"", count.display());
        assert_eq!(output(&cmd, DEFAULT_TTL).unwrap(), "key-1");
        assert_eq!(output(&cmd, DEFAULT_TTL).unwrap(), "key-1");
        forget(&cmd);
        assert_eq!(output(&cmd, DEFAULT_TTL).unwrap(), "key-2");
        assert_eq!(output(&cmd, Duration::ZERO).unwrap(), "key-3");
    }

    #[test]
    fn failures_say_why() {
        let e = run("echo 'certificate expired' >&2; exit 3").unwrap_err();
        assert!(e.contains("exit code 3") && e.contains("certificate expired"), "{e}");
        assert!(run("true").unwrap_err().contains("printed nothing"));
        let e = run_with_timeout("sleep 5", Duration::from_millis(200)).unwrap_err();
        assert!(e.contains("didn't finish"), "{e}");
    }

    #[test]
    fn headers_come_as_json_or_lines() {
        let want =
            vec![("Authorization".to_string(), "Bearer t".to_string()), ("X-Team".to_string(), "a: b".to_string())];
        assert_eq!(parse_headers(r#"{"Authorization": "Bearer t", "X-Team": "a: b"}"#).unwrap(), want);
        assert_eq!(parse_headers("Authorization: Bearer t\n\nX-Team: a: b\n").unwrap(), want);
        assert!(parse_headers("no colon here").is_err());
        assert!(parse_headers(r#"{"X": 1}"#).is_err());
    }

    #[test]
    fn commands_win_over_saved_keys_and_headers() {
        let mut c = Config::default();
        c.headers.insert("X-Team".into(), "configured".into());
        c.api_key_command = Some("printf from-command-7c1e".into());
        c.headers_command = Some(r#"printf '{"x-team": "from-command"}'"#.into());
        let auth = Auth::new(&c, "LEEWAY_TEST_ONLY_KEY_UNUSED_51");
        assert!(auth.runs_commands());
        assert_eq!(auth.key().unwrap().as_deref(), Some("from-command-7c1e"));
        assert_eq!(auth.headers().unwrap(), vec![("x-team".to_string(), "from-command".to_string())]);
        c.api_key_command = Some("exit 1".into());
        let e = Auth::new(&c, "X").key().unwrap_err().to_string();
        assert!(e.starts_with(&format!("couldn't get the API key for {}: `exit 1` failed", c.provider)), "{e}");
    }

    #[test]
    fn tokens_are_told_from_keys() {
        assert!(is_token("eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJ4In0.c2ln-_bmF0"));
        assert!(!is_token("0123456789abcdef0123456789abcdef"));
        assert!(!is_token("sk-proj-abc.def"));
        assert!(!is_token("eyJ.."));
    }
}
