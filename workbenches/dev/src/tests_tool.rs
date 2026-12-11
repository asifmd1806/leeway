//! The `run_tests` tool and the Tests panel.

use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use leeway_workbench::view::{Action, Item, List, Status};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const MAX_RUNS: usize = 10;

/// One run of the tests, as kept in `tests.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    pub command: String,
    pub cwd: String,
    pub exit: i64,
    pub ok: bool,
    pub timed_out: bool,
    pub started: f64,
    pub duration: f64,
    pub passed: Option<u64>,
    pub failed: Option<u64>,
    pub failures: Vec<String>,
    pub tail: String,
    pub log: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Runs {
    #[serde(default)]
    runs: Vec<Run>,
}

fn state_dir(session: &Path) -> PathBuf {
    leeway_workbench::state_dir(session, crate::NAME)
}

fn load_runs(session: &Path) -> Vec<Run> {
    std::fs::read(state_dir(session).join("tests.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Runs>(&b).ok())
        .map(|r| r.runs)
        .unwrap_or_default()
}

fn save_runs(session: &Path, mut runs: Vec<Run>) -> std::io::Result<()> {
    let d = state_dir(session);
    std::fs::create_dir_all(&d)?;
    if runs.len() > MAX_RUNS {
        runs.drain(..runs.len() - MAX_RUNS);
    }
    let p = d.join("tests.json");
    let tmp = d.join(format!("tests.json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec_pretty(&Runs { runs }).unwrap_or_default())?;
    std::fs::rename(tmp, p)
}

/// The usual test command for the project in `dir`, or None.
pub fn detect(dir: &Path) -> Option<String> {
    let has = |f: &str| dir.join(f).is_file();
    if has("Cargo.toml") {
        return Some("cargo test".into());
    }
    if has("package.json") {
        let pkg: Value = std::fs::read(dir.join("package.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let test = &pkg["scripts"]["test"];
        if test.as_str().is_some_and(|s| !s.is_empty()) {
            return Some("npm test --silent".into());
        }
    }
    if has("go.mod") {
        return Some("go test ./...".into());
    }
    let python_setup = ["pytest.ini", "pyproject.toml", "setup.cfg", "tox.ini"].iter().any(|f| has(f));
    if (python_setup || dir.join("tests").is_dir()) && (has("pytest.ini") || has_py(&dir.join("tests"))) {
        let py = if leeway_core::util::on_path("python3").is_some() { "python3" } else { "python" };
        return Some(format!("{py} -m pytest -q"));
    }
    if has("Makefile") {
        let text = std::fs::read_to_string(dir.join("Makefile")).unwrap_or_default();
        if Regex::new(r"(?m)^test\s*:").unwrap().is_match(&text) {
            return Some("make test".into());
        }
    }
    None
}

fn has_py(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    rd.filter_map(Result::ok).any(|e| {
        let p = e.path();
        if p.is_dir() {
            has_py(&p)
        } else {
            p.extension().is_some_and(|x| x == "py")
        }
    })
}

/// (passed, failed, failing tests) read from the output of the common test runners: cargo, jest, pytest and go.
pub fn count(text: &str) -> (Option<u64>, Option<u64>, Vec<String>) {
    let re = |p: &str| Regex::new(p).unwrap();
    let num = |m: Option<regex::Match>| m.and_then(|m| m.as_str().parse::<u64>().ok()).unwrap_or(0);
    let (mut passed, mut failed, mut found) = (0, 0, false);
    for c in re(r"test result: \w+\. (\d+) passed; (\d+) failed").captures_iter(text) {
        passed += num(c.get(1));
        failed += num(c.get(2));
        found = true;
    }
    if !found {
        if let Some(c) = re(r"Tests:\s+(?:(\d+) failed, )?(?:\d+ skipped, )?(?:\d+ todo, )?(\d+) passed").captures(text) {
            (failed, passed, found) = (num(c.get(1)), num(c.get(2)), true);
        }
    }
    if !found {
        let start = text.char_indices().rev().nth(2999).map(|(i, _)| i).unwrap_or(0);
        let tail = &text[start..];
        let p = re(r"(\d+) passed").captures_iter(tail).last().map(|c| num(c.get(1)));
        let f = re(r"(\d+) failed").captures_iter(tail).last().map(|c| num(c.get(1)));
        if p.is_some() || f.is_some() {
            (passed, failed, found) = (p.unwrap_or(0), f.unwrap_or(0), true);
        }
    }
    if !found && re(r"(?m)^(ok|FAIL|---)\s").is_match(text) {
        let n = |p: &str| re(p).find_iter(text).count() as u64;
        passed = Some(n(r"(?m)^--- PASS")).filter(|n| *n > 0).unwrap_or_else(|| n(r"(?m)^ok\s"));
        failed = Some(n(r"(?m)^--- FAIL")).filter(|n| *n > 0).unwrap_or_else(|| n(r"(?m)^FAIL\s"));
        found = true;
    }
    let mut failures: Vec<String> = vec![];
    for pat in [r"(?m)^test (\S+) \.\.\. FAILED", r"(?m)^FAILED (\S+)", r"(?m)^--- FAIL: (\S+)", r"(?m)^[ \t]+[✕×] (.+?)(?: \(\d+ ?m?s\))?$"] {
        for c in re(pat).captures_iter(text) {
            let name = c[1].trim().to_string();
            if !failures.contains(&name) {
                failures.push(name);
            }
        }
    }
    failures.truncate(50);
    if found {
        (Some(passed), Some(failed), failures)
    } else {
        (None, None, failures)
    }
}

/// The `run_tests` tool.
pub struct RunTests;

impl Tool for RunTests {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "run_tests".into(),
            description: "Run the project's tests in the working folder and report counts, failing tests and the output. \
                Without \"command\" it uses the project's usual runner (cargo test, npm test, go test, pytest or make test). \
                The result shows in the Tests panel beside the chat."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "command": {"type": "string", "description": "Shell command to run instead, such as \"cargo test -p core\" or \"pytest tests/test_api.py -q\"."},
                    "timeout_s": {"type": "integer", "description": "Seconds before the run is stopped (default 600)."}
                }
            }),
        }
    }

    fn runs_commands(&self) -> bool {
        true
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let given = args.get("command").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let Some(command) = given.map(str::to_string).or_else(|| detect(ctx.workdir)) else {
            return Err("I couldn't tell how this project runs its tests (no Cargo.toml, package.json test script, go.mod, \
                pytest setup or Makefile test target here). Pass the command to run as \"command\"."
                .into());
        };
        let timeout = match args.get("timeout_s") {
            Some(Value::Number(n)) => n.as_f64().unwrap_or(600.0),
            Some(Value::String(s)) => s.trim().parse().unwrap_or(600.0),
            _ => 600.0,
        }
        .clamp(10.0, 3600.0) as u64;
        let started = leeway_core::util::now();
        let (code, out, timed_out, cancelled) = run(&command, timeout, ctx)?;
        let duration = leeway_core::util::now() - started;
        let (passed, failed, failures) = count(&out);
        let dir = state_dir(ctx.session_dir);
        let log = std::fs::create_dir_all(&dir).ok().map(|()| dir.join(format!("test-{}.log", started as u64)));
        let log = log.filter(|l| std::fs::write(l, &out).is_ok()).map(|l| l.display().to_string());
        let ok = code == 0 && !timed_out && !cancelled;
        let lines: Vec<&str> = out.trim_end().lines().collect();
        let run = Run {
            command: command.clone(),
            cwd: ctx.workdir.display().to_string(),
            exit: code,
            ok,
            timed_out,
            started,
            duration: (duration * 10.0).round() / 10.0,
            passed,
            failed,
            failures: failures.clone(),
            tail: lines[lines.len().saturating_sub(60)..].join("\n"),
            log: log.clone(),
        };
        let mut runs = load_runs(ctx.session_dir);
        runs.push(run);
        let _ = save_runs(ctx.session_dir, runs);
        let mut head = format!("$ {command}\n");
        head += &if timed_out {
            format!("timed out after {timeout}s")
        } else if cancelled {
            "stopped".into()
        } else {
            format!("exit {code} in {duration:.1}s")
        };
        if let (Some(p), Some(f)) = (passed, failed) {
            head += &format!("; {p} passed, {f} failed");
        }
        if !failures.is_empty() {
            head += &format!("\nfailing: {}", failures.join(", "));
        }
        let total = out.chars().count();
        let body = if total <= 12000 {
            out
        } else {
            let first: String = out.chars().take(3000).collect();
            let last: String = out.chars().skip(total - 6000).collect();
            let full = log.as_deref().unwrap_or("not kept");
            format!("{first}\n…[{} characters cut; full output: {full}]…\n{last}", total - 9000)
        };
        let text = format!("{head}\n\n{}", body.trim_end());
        let text = leeway_core::sandbox::with_notes(ctx, &command, text, !ok);
        if ok {
            Ok(text)
        } else {
            Err(text)
        }
    }
}

/// Run `command` in the shell with stdout and stderr in one stream: (exit code, output, timed out, stopped).
fn run(command: &str, timeout_s: u64, ctx: &ToolContext<'_>) -> Result<(i64, String, bool, bool), String> {
    if let Some(parent) = ctx.output_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file = std::fs::File::create(&ctx.output_path).map_err(|e| format!("run_tests: cannot open the output file: {e}"))?;
    let mut cmd = if cfg!(windows) {
        leeway_core::sandbox::command(ctx, "cmd", ["/C", command])
    } else {
        leeway_core::sandbox::command(ctx, "sh", ["-c", command])
    };
    cmd.envs(leeway_core::sandbox::env_vars(ctx));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    ctx.env.apply_to(&mut cmd);
    cmd.current_dir(ctx.workdir)
        .env("LEEWAY_SESSION", ctx.session_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(file.try_clone().map_err(|e| e.to_string())?))
        .stderr(Stdio::from(file));
    let mut child = cmd.spawn().map_err(|e| format!("run_tests: could not start the shell: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(timeout_s);
    let (mut timed_out, mut cancelled) = (false, false);
    let code = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s.code().unwrap_or(-1) as i64;
        }
        timed_out = Instant::now() >= deadline;
        cancelled = ctx.cancel.load(Ordering::SeqCst);
        if timed_out || cancelled {
            leeway_core::bash::kill_group(child.id() as i32);
            let _ = child.kill();
            let _ = child.wait();
            break -1;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let out = std::fs::read(&ctx.output_path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    Ok((code, out, timed_out, cancelled))
}

/// The Tests panel: this session's runs, newest first.
pub fn tests_panel(session: Option<&Path>) -> List {
    let runs = session.map(load_runs).unwrap_or_default();
    let items = runs
        .iter()
        .rev()
        .map(|r| {
            let counts = match (r.passed, r.failed) {
                (Some(p), f) => format!("{p} passed, {} failed", f.unwrap_or(0)),
                _ if r.timed_out => "timed out".into(),
                _ => format!("exit {}", r.exit),
            };
            let mut body = String::new();
            if !r.failures.is_empty() {
                body = format!("Failing:\n{}\n\n", r.failures.iter().map(|f| format!("  {f}")).collect::<Vec<_>>().join("\n"));
            }
            body += &r.tail;
            Item {
                title: r.command.clone(),
                detail: Some(format!("{counts} · {:.1} s · {}", r.duration, leeway_workbench::ago(r.started))),
                status: Some(if r.ok { Status::Ok } else { Status::Fail }),
                body: Some(body),
                path: r.log.clone(),
                ..Item::default()
            }
        })
        .collect();
    List {
        items,
        empty: Some("No tests run yet in this session.".into()),
        actions: vec![Action::prompt("Run the tests", "Run the tests and fix what fails.")],
        ..List::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leeway_core::tool::ToolEnv;
    use leeway_core::Config;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    #[test]
    fn counting() {
        let cargo = "test a ... ok\ntest b::c ... FAILED\ntest result: FAILED. 1 passed; 1 failed; 0 ignored\n\
                     test result: ok. 3 passed; 0 failed; 0 ignored\n";
        assert_eq!(count(cargo), (Some(4), Some(1), vec!["b::c".to_string()]));
        let jest = "  ✕ adds numbers (5 ms)\nTests:       1 failed, 6 passed, 7 total\n";
        assert_eq!(count(jest), (Some(6), Some(1), vec!["adds numbers".to_string()]));
        let go = "--- FAIL: TestX (0.00s)\n--- PASS: TestY (0.00s)\nFAIL\nFAIL\tpkg\t0.1s\n";
        assert_eq!(count(go), (Some(1), Some(1), vec!["TestX".to_string()]));
        assert_eq!(count("nothing to see"), (None, None, vec![]));
    }

    #[test]
    fn detects_the_runner() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        assert_eq!(detect(d), None);
        std::fs::write(d.join("Makefile"), "test:\n\ttrue\n").unwrap();
        assert_eq!(detect(d).as_deref(), Some("make test"));
        std::fs::create_dir_all(d.join("tests/unit")).unwrap();
        std::fs::write(d.join("tests/unit/test_a.py"), "").unwrap();
        assert!(detect(d).unwrap().ends_with("-m pytest -q"));
        std::fs::write(d.join("go.mod"), "module x\n").unwrap();
        assert_eq!(detect(d).as_deref(), Some("go test ./..."));
        std::fs::write(d.join("package.json"), r#"{"scripts": {"test": "jest"}}"#).unwrap();
        assert_eq!(detect(d).as_deref(), Some("npm test --silent"));
        std::fs::write(d.join("Cargo.toml"), "[package]\n").unwrap();
        assert_eq!(detect(d).as_deref(), Some("cargo test"));
    }

    #[cfg(unix)]
    #[test]
    fn runs_are_recorded_for_the_panel() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("work");
        let session = tmp.path().join("session");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&session).unwrap();
        let config = Config::default();
        let call = |args: Value| {
            let ctx = ToolContext {
                workdir: &work,
                session_dir: &session,
                output_path: session.join("out.txt"),
                config: &config,
                cancel: Arc::new(AtomicBool::new(false)),
                env: ToolEnv::default(),
                budget: Default::default(),
                sandbox: None,
            };
            RunTests.call(&args, &ctx)
        };
        assert!(call(json!({})).unwrap_err().contains("couldn't tell how"));
        let script = "echo 'FAILED tests/test_x.py::test_b - assert 1 == 2'; echo '3 passed, 1 failed in 0.1s' >&2; exit 1";
        let out = call(json!({"command": script})).unwrap_err();
        assert!(out.lines().nth(1).unwrap().contains("3 passed, 1 failed"), "{out}");
        assert!(out.contains("failing: tests/test_x.py::test_b"), "{out}");
        let out = call(json!({"command": "echo 'test result: ok. 4 passed; 0 failed; 0 ignored'", "timeout_s": "30"})).unwrap();
        assert!(out.contains("4 passed, 0 failed"), "{out}");
        let p = serde_json::to_value(tests_panel(Some(&session))).unwrap();
        let items = p["items"].as_array().unwrap();
        assert_eq!(items.iter().map(|i| i["status"].as_str().unwrap()).collect::<Vec<_>>(), ["ok", "fail"]);
        assert!(items[0]["detail"].as_str().unwrap().starts_with("4 passed, 0 failed"));
        assert!(items[1]["body"].as_str().unwrap().contains("tests/test_x.py::test_b"));
        assert!(Path::new(items[1]["path"].as_str().unwrap()).is_file());
        assert_eq!(tests_panel(None).items.len(), 0);
    }
}
