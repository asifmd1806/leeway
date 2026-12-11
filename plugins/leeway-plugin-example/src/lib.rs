//! An example plugin that shows every extension point. Enable it with `--plugin example` or
//! `"plugins": ["example"]`, and configure it under the `example` key of config.json:
//!
//! ```json
//! {"plugins": ["example"],
//!  "example": {
//!     "audit_log": "/tmp/leeway-audit.jsonl",
//!     "skills_dir": "~/my-distilled-skills",
//!     "setup": "git init -q",
//!     "check": "cargo test --quiet"
//!  }}
//! ```
//!
//! * a tool, `clock`, that tells the model the current UTC time;
//! * a hook that appends every tool call to a JSONL audit log;
//! * a skill source that offers the skills in one more directory;
//! * an environment that runs a setup command in the working directory before the first turn;
//! * an evaluator that runs a check command after a headless run and passes when it exits 0.

use leeway_core::eval::{Environment, Evaluation, Evaluator, RunOutcome};
use leeway_core::hooks::{Hook, ToolEvent, ToolOutcome};
use leeway_core::plugin::{Plugin, Registry};
use leeway_core::skills::DirSkillSource;
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use leeway_core::Config;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

pub struct ExamplePlugin;

impl Plugin for ExamplePlugin {
    fn name(&self) -> &str {
        "example"
    }

    fn description(&self) -> &str {
        "clock tool, audit-log hook, extra skills directory, setup command and check command"
    }

    fn register(&self, r: &mut Registry, config: &Config) -> anyhow::Result<()> {
        let settings = config.plugin_setting("example").cloned().unwrap_or(Value::Null);
        let get = |k: &str| settings.get(k).and_then(Value::as_str).map(str::to_string);
        r.add_tool(Arc::new(ClockTool));
        if let Some(path) = get("audit_log") {
            r.add_hook(Arc::new(AuditHook { path: expand(&path), lock: Mutex::new(()) }));
        }
        if let Some(dir) = get("skills_dir") {
            r.add_skill_source(Arc::new(DirSkillSource { dirs: vec![expand(&dir)] }));
        }
        if let Some(cmd) = get("setup") {
            r.add_environment(Arc::new(SetupCommand { command: cmd }));
        }
        if let Some(cmd) = get("check") {
            r.add_evaluator(Arc::new(CheckCommand { command: cmd }));
        }
        Ok(())
    }
}

fn expand(p: &str) -> PathBuf {
    match (p.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(p),
    }
}

/// A tool: the current UTC time.
pub struct ClockTool;

impl Tool for ClockTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "clock".into(),
            description: "The current date and time in UTC.".into(),
            parameters: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        }
    }

    fn call(&self, _args: &Value, _ctx: &ToolContext<'_>) -> Result<String, String> {
        let secs = leeway_core::util::now() as u64;
        let (y, mo, d, h, mi, s) = leeway_core::util::civil(secs);
        Ok(format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z"))
    }
}

/// A hook: one JSON line per tool call.
pub struct AuditHook {
    pub path: PathBuf,
    lock: Mutex<()>,
}

impl AuditHook {
    pub fn new(path: PathBuf) -> AuditHook {
        AuditHook { path, lock: Mutex::new(()) }
    }
}

impl Hook for AuditHook {
    fn post_tool(&self, ev: &ToolEvent<'_>, o: &ToolOutcome<'_>) {
        let _g = self.lock.lock();
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.path) {
            let line = json!({"t": leeway_core::util::now(), "session": ev.session, "tool": ev.tool, "args": ev.args,
                              "ok": o.ok, "duration_s": o.duration_s});
            let _ = writeln!(f, "{line}");
        }
    }
}

/// An environment: run a setup command in the working directory before the first turn.
pub struct SetupCommand {
    pub command: String,
}

impl Environment for SetupCommand {
    fn name(&self) -> &str {
        "setup-command"
    }

    fn prepare(&self, workdir: &Path) -> anyhow::Result<()> {
        std::fs::create_dir_all(workdir)?;
        let out = Command::new("bash").arg("-lc").arg(&self.command).current_dir(workdir).output()?;
        if !out.status.success() {
            anyhow::bail!("`{}` failed: {}", self.command, String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(())
    }

    fn describe(&self) -> Option<String> {
        Some(format!("prepared with: {}", self.command))
    }
}

/// An evaluator: run a check command after the run; pass when it exits 0.
pub struct CheckCommand {
    pub command: String,
}

impl Evaluator for CheckCommand {
    fn name(&self) -> &str {
        "check-command"
    }

    fn evaluate(&self, o: &RunOutcome<'_>) -> Evaluation {
        let result = Command::new("bash").arg("-lc").arg(&self.command).current_dir(o.workdir).output();
        let (passed, feedback) = match result {
            Ok(out) => {
                let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
                let tail: String = text.trim().chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect();
                (out.status.success(), format!("`{}` exited {}{}", self.command, out.status.code().unwrap_or(-1),
                    if tail.is_empty() { String::new() } else { format!(": {tail}") }))
            }
            Err(e) => (false, format!("`{}` could not run: {e}", self.command)),
        };
        Evaluation { evaluator: self.name().into(), score: if passed { 1.0 } else { 0.0 }, passed, feedback }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leeway_core::session::Session;
    use leeway_core::testing::{call, reply, ScriptedProvider};
    use leeway_core::{Agent, Item, RunStatus};

    #[test]
    fn plugin_parts_work_in_a_run() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("work");
        let audit = tmp.path().join("audit.jsonl");
        let cfg = Config::layered(&[json!({
            "status_line": false,
            "example": {"audit_log": audit, "setup": "echo seeded > seed.txt", "check": "test -f done.txt"}
        })])
        .unwrap();
        let session = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
        let mut reg = Registry::core(&cfg, &work);
        reg.install(&ExamplePlugin, &cfg).unwrap();
        let provider = ScriptedProvider::new(vec![
            call("c1", "clock", json!({})),
            call("c2", "bash", json!({"command": "cat seed.txt && touch done.txt", "description": "Mark done"})),
            reply("Created done.txt."),
        ]);
        let mut agent = Agent::with_provider(cfg, session.clone(), reg, Box::new(provider.clone())).unwrap();
        let (status, summary) = agent.run("Make done.txt").unwrap();
        assert_eq!(status, RunStatus::Done);
        assert_eq!(summary, "Created done.txt.");
        // the clock tool answered with a timestamp
        let clock = agent.items.iter().find_map(|i| match i {
            Item::ToolResult { call_id, output } if call_id == "c1" => Some(output.clone()),
            _ => None,
        });
        assert!(clock.unwrap().ends_with('Z'));
        // the setup command ran before the first turn
        assert!(agent.items.iter().any(|i| leeway_core::util::strip_output_header(&i.text()).starts_with("seeded")));
        // both calls were audited
        assert_eq!(std::fs::read_to_string(&audit).unwrap().lines().count(), 2);
        // the evaluator passed, and result.md says so
        let result = std::fs::read_to_string(session.result_path()).unwrap();
        assert!(result.contains("check-command: score 1.00, passed"), "{result}");
        // the default prompt names bash only, word for word; the clock tool reaches the model in the tool list
        assert!(agent.prompt().contains("Tool: bash."));
    }
}
