//! Running one hook's command and collecting what it printed.

use super::*;

/// Run one hook command with `payload` on stdin, and `env` added to its environment, for at most `limit` seconds
/// (the handler's `timeout`, or 600, when `None`).
pub fn exec(
    h: &Handler,
    payload: &Value,
    cwd: &Path,
    vars: &Vars,
    env: &[(String, String)],
    limit: Option<f64>,
) -> Ran {
    let limit = limit.or(h.timeout_s).unwrap_or(600.0);
    run_command(h, payload, cwd, vars, env, Some(limit), None)
}

/// [`exec`] with no limit when `limit` is `None`, stopped when `stop` is set.
pub(super) fn run_command(
    h: &Handler,
    payload: &Value,
    cwd: &Path,
    vars: &Vars,
    env: &[(String, String)],
    limit: Option<f64>,
    stop: Option<&AtomicBool>,
) -> Ran {
    let t0 = Instant::now();
    let limit_s = limit.unwrap_or(0.0);
    let failed = |e: String| Ran { start_error: Some(e), took: t0.elapsed(), limit_s, ..Ran::default() };
    let mut vars = vars.clone();
    if vars.project.is_none() {
        vars.project = Some(cwd.to_path_buf());
    }
    let mut cmd = command(h, &vars);
    for (k, v) in vars.env().into_iter().chain(env.iter().cloned()) {
        cmd.env(k, v);
    }
    if cwd.is_dir() {
        cmd.current_dir(cwd);
    }
    // Files, not pipes: a background process the hook starts would keep a pipe open after the hook exits.
    let (Ok(mut stdin), Ok(mut out), Ok(mut err)) = (temp(), temp(), temp()) else {
        return failed("could not make temporary files".into());
    };
    let _ = stdin.write_all(format!("{payload}\n").as_bytes());
    let _ = stdin.rewind();
    let (Ok(o2), Ok(e2)) = (out.try_clone(), err.try_clone()) else {
        return failed("could not make temporary files".into());
    };
    cmd.stdin(Stdio::from(stdin)).stdout(Stdio::from(o2)).stderr(Stdio::from(e2));
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return failed(format!("could not start: {e}")),
    };
    let deadline = limit.map(|l| t0 + Duration::from_secs_f64(l));
    let read = |f: &mut std::fs::File| {
        let mut s = String::new();
        let _ = f.rewind();
        let _ = f.take(256 * 1024).read_to_string(&mut s);
        s
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if deadline.is_some_and(|d| Instant::now() >= d) => {
                let _ = child.kill();
                let _ = child.wait();
                return Ran { timed_out: true, stderr: read(&mut err), took: t0.elapsed(), limit_s, ..Ran::default() };
            }
            Ok(None) if stop.is_some_and(|s| s.load(Ordering::SeqCst)) => {
                let _ = child.kill();
                let _ = child.wait();
                return Ran {
                    cancelled: true,
                    stdout: read(&mut out),
                    stderr: read(&mut err),
                    took: t0.elapsed(),
                    limit_s,
                    ..Ran::default()
                };
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return failed(e.to_string()),
        }
    };
    Ran {
        code: Some(status.code().unwrap_or(-1)),
        stdout: read(&mut out),
        stderr: read(&mut err),
        took: t0.elapsed(),
        limit_s,
        ..Ran::default()
    }
}

/// The process a hook runs as: its program with `args` and no shell; otherwise its command in the shell it names, or
/// by default `sh` (on Windows Git Bash, or PowerShell when that isn't there, or `cmd` for a
/// `commandWindows`).
fn command(h: &Handler, vars: &Vars) -> Command {
    if let Some(args) = &h.args {
        let mut c = Command::new(vars.expand(&h.command));
        c.args(args.iter().map(|a| vars.expand(a)));
        return c;
    }
    let powershell = |line: String| {
        let mut c = Command::new(if cfg!(windows) { "powershell" } else { "pwsh" });
        c.args(["-NoProfile", "-NonInteractive", "-Command"]).arg(line);
        c
    };
    match (h.shell, &h.command_windows) {
        (Some(Shell::PowerShell), _) => powershell(vars.expand(&h.command)),
        (None, Some(win)) if cfg!(windows) => {
            let mut c = Command::new("cmd");
            c.arg("/C").arg(vars.expand(win));
            c
        }
        (shell, _) if cfg!(windows) => match git_bash() {
            Some(bash) => {
                let mut c = Command::new(bash);
                c.arg("-c").arg(vars.expand(&h.command));
                c
            }
            None if shell == Some(Shell::Bash) => {
                let mut c = Command::new("bash.exe");
                c.arg("-c").arg(vars.expand(&h.command));
                c
            }
            None => powershell(vars.expand(&h.command)),
        },
        _ => {
            let mut c = Command::new("sh");
            c.arg("-c").arg(vars.expand(&h.command));
            c
        }
    }
}

/// Git Bash on Windows: `LEEWAY_GIT_BASH_PATH`, or the `bash.exe` beside the `git` on PATH, or the usual install.
fn git_bash() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("LEEWAY_GIT_BASH_PATH").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let from_git = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path).find_map(|d| {
            let git = d.join("git.exe");
            git.is_file()
                .then(|| d.parent().map(|root| root.join("bin").join("bash.exe")))
                .flatten()
                .filter(|b| b.is_file())
        })
    });
    from_git.or_else(|| {
        let p = PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_else(|| "C:\\Program Files".into()))
            .join("Git")
            .join("bin")
            .join("bash.exe");
        p.is_file().then_some(p)
    })
}

/// Read a hook's exit code and output for an event with no session behind it (tests, `leeway
/// hooks test`).
pub fn verdict(event: &str, code: i32, stdout: &str, stderr: &str) -> HookResponse {
    let h = Handler { command: "hook".into(), ..Handler::default() };
    let m = Moment { event, subject: None, source: "test", ask_label: "[settings]", dir: None };
    respond(&m, &h, &Ran { code: Some(code), stdout: stdout.into(), stderr: stderr.into(), ..Ran::default() })
}

fn temp() -> std::io::Result<std::fs::File> {
    let dir = std::env::temp_dir();
    for attempt in 0..100u32 {
        let p: PathBuf =
            dir.join(format!("leeway-phook-{}-{}-{attempt}", std::process::id(), leeway_core::util::now()));
        match std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&p) {
            Ok(f) => {
                let _ = std::fs::remove_file(&p);
                return Ok(f);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("no temporary file"))
}
