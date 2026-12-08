//! The one built-in tool: run a bash command with a timeout the model chooses.

use crate::tool::{Tool, ToolContext, ToolSpec};
use crate::util::{now, truncate_middle};
use serde_json::{json, Value};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// Output beyond this many bytes is read from the head and tail only.
const READ_LIMIT: u64 = 4_000_000;

#[derive(Default)]
pub struct BashTool {
    /// The account named in the description; None = `$USER`.
    pub user: Option<String>,
}

impl Tool for BashTool {
    fn spec(&self) -> ToolSpec {
        let user = self.user.clone().or_else(|| std::env::var("USER").ok()).unwrap_or_else(|| "the current user".into());
        ToolSpec {
            name: "bash".into(),
            description: format!(
                "Run a bash command (bash -lc) as {user} in the working directory. Returns combined stdout+stderr \
                 and the exit code; the process group is killed after timeout_s seconds (default from config.json). \
                 For a job that should keep running, start it detached and log to a file: \
                 nohup CMD > LOG 2>&1 &  then read LOG later."
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "command": {"type": "string"},
                    "timeout_s": {"type": "integer", "description": "seconds before the command is killed"},
                    "description": {
                        "type": "string",
                        "description": "Required: a clear, concise description of what this command does, in active \
                            voice and in the person's language, without echoing the command's text, flags or paths. \
                            Keep it to about 5-10 words for simple commands (git status -> 'Show working tree \
                            status'); add context for commands that are hard to read at a glance."
                    }
                },
                "required": ["command", "description"],
                "additionalProperties": false
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let cmd = args.get("command").and_then(Value::as_str).unwrap_or("").to_string();
        let timeout = match args.get("timeout_s") {
            None | Some(Value::Null) => ctx.config.bash_timeout_s as f64,
            Some(v) => match v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())) {
                Some(t) => t.trunc(),
                None => {
                    return Err(format!(
                        "bash: timeout_s must be a number of seconds, got {}; the command was not run",
                        v.to_string().chars().take(200).collect::<String>()
                    ))
                }
            },
        };
        if !(1.0..=86400.0).contains(&timeout) {
            return Err(format!("bash: timeout_s must be between 1 and 86400 seconds, got {timeout}; the command was not run"));
        }
        std::fs::create_dir_all(ctx.workdir).map_err(|e| format!("bash: cannot create the working directory: {e}"))?;
        if let Some(parent) = ctx.output_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut out = File::options()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(&ctx.output_path)
            .map_err(|e| format!("bash: cannot open the output file: {e}"))?;
        let base_env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
        let mut env = crate::shellenv::filter_env(base_env, ctx.config.shell_environment_policy.as_ref());
        env.insert("LEEWAY_SESSION".into(), ctx.session_dir.display().to_string());
        let shell = which("bash").or_else(|| which("sh")).unwrap_or_else(|| "bash".into());
        let started = now();
        let mut child = Command::new(&shell)
            .arg("-lc")
            .arg(&cmd)
            .current_dir(ctx.workdir)
            .env_clear()
            .envs(&env)
            .stdin(Stdio::null())
            .stdout(Stdio::from(out.try_clone().map_err(|e| e.to_string())?))
            .stderr(Stdio::from(out.try_clone().map_err(|e| e.to_string())?))
            .process_group(0)
            .spawn()
            .map_err(|e| format!("bash: could not start {shell}: {e}"))?;
        let pid = child.id() as i32;
        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
        let mut killed = false;
        let mut cancelled = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) => {
                    if ctx.cancel.load(Ordering::SeqCst) {
                        cancelled = true;
                    } else if Instant::now() >= deadline {
                        killed = true;
                    }
                    if cancelled || killed {
                        kill_group(pid);
                        break child.wait().ok();
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                Err(e) => return Err(format!("bash: waiting for the command failed: {e}")),
            }
        };
        let dur = now() - started;
        if cancelled {
            return Err("[interrupted by the user before this finished]".into());
        }
        let rc = status.and_then(|s| s.code()).unwrap_or(-1);
        let size = out.metadata().map(|m| m.len()).unwrap_or(0);
        let mut raw = Vec::new();
        out.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        if size <= READ_LIMIT {
            out.read_to_end(&mut raw).map_err(|e| e.to_string())?;
        } else {
            let half = READ_LIMIT / 2;
            let mut head = vec![0u8; half as usize];
            out.read_exact(&mut head).map_err(|e| e.to_string())?;
            raw.extend(head);
            raw.extend(
                format!("\n…[{} bytes omitted here; full output: {}]…\n", size - READ_LIMIT, ctx.output_path.display())
                    .into_bytes(),
            );
            out.seek(SeekFrom::Start(size - half)).map_err(|e| e.to_string())?;
            out.read_to_end(&mut raw).map_err(|e| e.to_string())?;
        }
        let text = String::from_utf8_lossy(&raw).to_string();
        let shown = truncate_middle(&text, ctx.config.tool_output_max_chars, Some(&ctx.output_path.display().to_string()));
        let tail = if killed { format!("[killed after {timeout}s timeout]") } else { format!("[exit {rc}, {dur:.1}s]") };
        let body = if shown.trim().is_empty() { String::new() } else { format!("{}\n", shown.trim_end_matches('\n')) };
        let result = body + &tail;
        if killed || rc != 0 {
            Err(result)
        } else {
            Ok(result)
        }
    }
}

fn kill_group(pid: i32) {
    // SAFETY: kill(2) with a negative pid signals the process group the child leads; it has no memory effects.
    unsafe {
        libc::kill(-pid, libc::SIGKILL);
    }
}

fn which(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file()).map(|p| p.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    fn run(args: Value, cfg: &Config) -> Result<String, String> {
        let dir = tempfile::tempdir().unwrap();
        let ctx = ToolContext {
            workdir: dir.path(),
            session_dir: dir.path(),
            output_path: dir.path().join("out.txt"),
            config: cfg,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        BashTool::default().call(&args, &ctx)
    }

    #[test]
    fn runs_and_reports_exit_code() {
        let cfg = Config::default();
        let out = run(json!({"command": "echo hi; echo err >&2; echo $LEEWAY_SESSION | grep -c /", "description": "x"}), &cfg).unwrap();
        assert!(out.starts_with("hi\nerr\n1\n[exit 0, "), "{out}");
        let out = run(json!({"command": "exit 3", "description": "x"}), &cfg).unwrap_err();
        assert!(out.starts_with("[exit 3, "), "{out}");
    }

    #[test]
    fn kills_after_timeout_and_checks_timeout_values() {
        let cfg = Config::default();
        let t0 = Instant::now();
        let out = run(json!({"command": "sleep 30 & sleep 30", "timeout_s": 1, "description": "x"}), &cfg).unwrap_err();
        assert_eq!(out, "[killed after 1s timeout]");
        assert!(t0.elapsed() < Duration::from_secs(10));
        let out = run(json!({"command": "true", "timeout_s": 0, "description": "x"}), &cfg).unwrap_err();
        assert!(out.contains("between 1 and 86400"));
        let out = run(json!({"command": "true", "timeout_s": "soon", "description": "x"}), &cfg).unwrap_err();
        assert!(out.contains("must be a number"));
    }

    #[test]
    fn truncates_long_output() {
        let cfg = Config { tool_output_max_chars: 100, ..Config::default() };
        let out = run(json!({"command": "seq 1 10000", "description": "x"}), &cfg).unwrap();
        assert!(out.contains("chars truncated; full output:"));
        assert!(out.ends_with("s]"));
    }
}
