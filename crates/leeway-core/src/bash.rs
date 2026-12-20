//! The one built-in tool: run a bash command with a timeout the model chooses.

use crate::tool::{Tool, ToolContext, ToolSpec};
use crate::util::{now, truncate_middle};
use serde_json::{json, Value};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// Output beyond this many bytes is read from the head and tail only.
const READ_LIMIT: u64 = 4_000_000;

/// What the model is asked to put in the `description` argument (shown to the person in place of the command).
const DESCRIPTION_HELP: &str =
    "Required: a clear, concise description of what this command does, in active voice and in \
    the person's language. Never use words like 'complex' or 'risk'; just describe what it does. Use plain words, not \
    internal reasoning. Do not echo the command's text, flags or file paths: the person often reads this description \
    without seeing the command. For simple commands (git, npm, standard CLI tools), keep it brief (about 5–10 English \
    words, or similarly concise in the person's language): ls → 'List files in current directory'; git status → 'Show \
    working tree status'; npm install → 'Install package dependencies'. For commands harder to parse at a glance \
    (pipes, obscure flags, etc.), add enough context to clarify what they do: find . -name '*.tmp' -delete → 'Find and \
    delete temporary files recursively'; git reset --hard origin/main → 'Discard all local changes and match remote \
    main'; curl -s url | jq '.data[]' → 'Fetch JSON from URL and extract data array elements'.";

/// What the model is told about `outside_sandbox`.
const OUTSIDE_HELP: &str = "Only when the sandbox (named in the environment) blocked something this task needs: run this \
    one command outside it, with no limits on files or network. The person is asked first, and may say no. Leave it out \
    otherwise.";

#[derive(Default)]
pub struct BashTool {
    /// The account named in the description; None = the current user (LOGNAME, USER, LNAME, USERNAME, then the
    /// password database).
    pub user: Option<String>,
}

/// `export PATH=...` putting `dirs` first, as bash sees paths (on Windows, `C:\\x` becomes `/c/x`).
fn path_export(dirs: &[std::path::PathBuf]) -> Option<String> {
    if dirs.is_empty() {
        return None;
    }
    let quoted: Vec<String> = dirs
        .iter()
        .map(|d| {
            let mut s = d.display().to_string();
            if cfg!(windows) {
                let b = s.as_bytes();
                if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
                    s = format!("/{}{}", (b[0] as char).to_ascii_lowercase(), &s[2..]);
                }
                s = s.replace('\\', "/");
            }
            format!("'{}'", s.replace('\'', "'\\''"))
        })
        .collect();
    Some(format!("export PATH={}:\"$PATH\"", quoted.join(":")))
}

/// The name of the account commands run as, or "the current user" when it cannot be found.
fn current_user() -> String {
    for var in ["LOGNAME", "USER", "LNAME", "USERNAME"] {
        if let Ok(v) = std::env::var(var) {
            if !v.is_empty() {
                return v;
            }
        }
    }
    // SAFETY: getpwuid returns null or a pointer to static storage; the name is copied out before any other call.
    #[cfg(unix)]
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if !pw.is_null() && !(*pw).pw_name.is_null() {
            if let Ok(name) = std::ffi::CStr::from_ptr((*pw).pw_name).to_str() {
                if !name.is_empty() {
                    return name.to_string();
                }
            }
        }
    }
    "the current user".into()
}

impl Tool for BashTool {
    fn spec(&self) -> ToolSpec {
        let user = self.user.clone().unwrap_or_else(current_user);
        ToolSpec {
            name: "bash".into(),
            description: format!(
                "Run a bash command (bash -lc) as {user} in the workdir from config.json. Returns combined stdout+stderr and the \
                 exit code; the process group is killed after timeout_s seconds (default from config.json). For a job that \
                 should keep running, start it detached and log to a file: nohup CMD > LOG 2>&1 &  then read LOG later."
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "command": {"type": "string"},
                    "timeout_s": {"type": "integer", "description": "seconds before the command is killed"},
                    "description": {"type": "string", "description": DESCRIPTION_HELP},
                    "outside_sandbox": {"type": "boolean", "description": OUTSIDE_HELP}
                },
                "required": ["command", "description"],
                "additionalProperties": false
            }),
        }
    }

    fn runs_commands(&self) -> bool {
        true
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let cmd = args.get("command").and_then(Value::as_str).unwrap_or("").to_string();
        let timeout = match args.get("timeout_s") {
            None | Some(Value::Null) => {
                (if ctx.config.bash_timeout_s == 0 { 120 } else { ctx.config.bash_timeout_s }) as f64
            }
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
            return Err(format!(
                "bash: timeout_s must be between 1 and 86400 seconds, got {timeout}; the command was not run"
            ));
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
        // The file starts with the command, for the person; it is taken off again before the model sees the output.
        let prefix = format!("$ {cmd}\n");
        out.write_all(prefix.as_bytes()).map_err(|e| format!("bash: cannot write the output file: {e}"))?;
        let base_env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
        let mut env = crate::shellenv::filter_env(base_env, crate::sandbox::env_policy(ctx).as_ref());
        env.extend(crate::sandbox::env_vars(ctx));
        // Variables go in the environment; PATH entries are added inside the script, after the login shell's profile,
        // which may set PATH afresh.
        crate::tool::ToolEnv { vars: ctx.env.vars.clone(), path: vec![] }.apply(&mut env);
        let script = match path_export(&ctx.env.path) {
            Some(export) => format!("{export}\n{cmd}"),
            None => cmd.clone(),
        };
        env.insert("LEEWAY_SESSION".into(), ctx.session_dir.display().to_string());
        let shell = which("bash").or_else(|| which("sh")).unwrap_or_else(|| "bash".into());
        let started = now();
        let mut command = crate::sandbox::command(ctx, &shell, ["-lc", script.as_str()]);
        // SAFETY: setsid(2) is async-signal-safe; the child gets its own session and process group, with no
        // controlling terminal, and kill_group signals that group.
        #[cfg(unix)]
        unsafe {
            command.pre_exec(|| if libc::setsid() == -1 { Err(std::io::Error::last_os_error()) } else { Ok(()) });
        }
        let mut child = command
            .current_dir(ctx.workdir)
            .env_clear()
            .envs(&env)
            .stdin(Stdio::null())
            .stdout(Stdio::from(out.try_clone().map_err(|e| e.to_string())?))
            .stderr(Stdio::from(out.try_clone().map_err(|e| e.to_string())?))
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
            raw.extend(format!("\n…[{} bytes omitted here]…\n", size - READ_LIMIT).into_bytes());
            out.seek(SeekFrom::Start(size - half)).map_err(|e| e.to_string())?;
            out.read_to_end(&mut raw).map_err(|e| e.to_string())?;
        }
        let text = String::from_utf8_lossy(&raw).to_string();
        let text = text.strip_prefix(prefix.as_str()).map(str::to_string).unwrap_or(text);
        let shown = truncate_middle(&text, ctx.config.tool_output_max_chars, None);
        let tail =
            if killed { format!("[killed after {timeout}s timeout]") } else { format!("[exit {rc}, {dur:.1}s]") };
        let body = if shown.trim().is_empty() { String::new() } else { format!("{}\n", shown.trim_end_matches('\n')) };
        let result = crate::sandbox::with_notes(ctx, &cmd, body + &tail, killed || rc != 0);
        if killed || rc != 0 {
            Err(result)
        } else {
            Ok(result)
        }
    }
}

#[cfg(unix)]
pub fn kill_group(pid: i32) {
    // SAFETY: kill(2) with a negative pid signals the process group the child leads; it has no memory effects.
    unsafe {
        libc::kill(-pid, libc::SIGKILL);
    }
}

/// Windows has no process groups to signal; taskkill /T ends the shell and every process it started.
#[cfg(windows)]
pub fn kill_group(pid: i32) {
    let _ = std::process::Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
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
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        BashTool::default().call(&args, &ctx)
    }

    #[test]
    fn sandboxed_commands_change_only_the_allowed_folders() {
        use crate::sandbox::sb;
        let Ok(backend) = sb::backend() else { return };
        let cfg = Config::default();
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let session = dir.path().join("session");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let policy = sb::Policy {
            enabled: true,
            preset: sb::Preset::Custom,
            filesystem: sb::Files { write: vec!["{workdir}".into(), "{session_tmp}".into()], ..sb::Files::workspace() },
            ..Default::default()
        };
        let vars = crate::sandbox::vars(&cfg, &work, &session, &Default::default());
        let confine = crate::sandbox::Confine::start(vars.resolve(&policy), backend.clone()).unwrap();
        let ctx = ToolContext {
            workdir: &work,
            session_dir: &session,
            output_path: session.join("out.txt"),
            config: &cfg,
            cancel: Arc::new(AtomicBool::new(false)),
            env: Default::default(),
            budget: Default::default(),
            sandbox: Some(confine),
        };
        let out = BashTool::default().call(&json!({"command": "echo a > here.txt && echo $TMPDIR"}), &ctx).unwrap();
        assert!(out.contains("session/tmp"), "{out}");
        assert!(work.join("here.txt").is_file());
        let target = other.path().join("x.txt");
        let cmd = format!("echo b > {}", target.display());
        let out = BashTool::default().call(&json!({"command": cmd}), &ctx).unwrap_err();
        assert!(!target.exists());
        assert!(out.contains("[sandbox] blocked: write to"), "{out}");
        assert!(out.contains("outside the folders this session can change"), "{out}");
        // The timeout still ends everything the command started inside the sandbox.
        let t0 = Instant::now();
        let out =
            BashTool::default().call(&json!({"command": "sleep 30 & sleep 30", "timeout_s": 1}), &ctx).unwrap_err();
        assert!(out.starts_with("[killed after 1s timeout]"), "{out}");
        assert!(t0.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn runs_and_reports_exit_code() {
        let cfg = Config::default();
        let out = run(
            json!({"command": "echo hi; echo err >&2; echo $LEEWAY_SESSION | grep -c /", "description": "x"}),
            &cfg,
        )
        .unwrap();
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
    fn tool_env_reaches_the_command() {
        let cfg = Config::default();
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let ctx = ToolContext {
            workdir: dir.path(),
            session_dir: dir.path(),
            output_path: dir.path().join("out.txt"),
            config: &cfg,
            cancel: Arc::new(AtomicBool::new(false)),
            env: crate::tool::ToolEnv {
                vars: vec![("LEEWAY_TEST_VAR".into(), "here".into())],
                path: vec![bin.clone()],
            },
            budget: Default::default(),
            sandbox: None,
        };
        let out = BashTool::default()
            .call(&json!({"command": "echo $LEEWAY_TEST_VAR; echo \"$PATH\" | cut -d: -f1", "description": "x"}), &ctx)
            .unwrap();
        assert!(out.contains("here"), "{out}");
        assert!(out.contains(&bin.display().to_string()), "{out}");
    }

    #[test]
    fn output_file_starts_with_the_command_but_the_model_does_not_see_it() {
        let cfg = Config::default();
        let dir = tempfile::tempdir().unwrap();
        let ctx = ToolContext {
            workdir: dir.path(),
            session_dir: dir.path(),
            output_path: dir.path().join("out.txt"),
            config: &cfg,
            cancel: Arc::new(AtomicBool::new(false)),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        let out = BashTool::default().call(&json!({"command": "echo hi"}), &ctx).unwrap();
        assert!(out.starts_with("hi\n[exit 0, "), "{out}");
        assert_eq!(std::fs::read_to_string(dir.path().join("out.txt")).unwrap(), "$ echo hi\nhi\n");
    }

    #[test]
    fn runs_in_its_own_session() {
        let cfg = Config::default();
        // ps prints the session id of the shell; it equals the shell's own pid when the shell leads a new session.
        let out =
            run(json!({"command": "[ \"$(ps -o sid= -p $$ | tr -d ' ')\" = \"$$\" ] && echo leader"}), &cfg).unwrap();
        assert!(out.starts_with("leader\n"), "{out}");
    }

    #[test]
    fn spec_names_the_account() {
        let spec = BashTool { user: Some("alice".into()) }.spec();
        assert!(spec
            .description
            .starts_with("Run a bash command (bash -lc) as alice in the workdir from config.json."));
        assert_eq!(spec.parameters["required"], json!(["command", "description"]));
        assert!(!current_user().is_empty());
    }

    #[test]
    fn truncates_long_output() {
        let cfg = Config { tool_output_max_chars: 100, ..Config::default() };
        let out = run(json!({"command": "seq 1 10000", "description": "x"}), &cfg).unwrap();
        assert!(out.contains("chars truncated]"));
        assert!(out.ends_with("s]"));
    }
}
