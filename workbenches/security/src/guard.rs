//! The scope guardrail: a `pre_tool` hook that stops any call that names a target the engagement lists as out of
//! scope (the bullets under `## Out of scope` in `engagement.md`, see [`crate::engagement`]).
//!
//! Hooks run before the permission check in every mode, so a stopped call gets no Allow card and Approve all doesn't
//! change it. It checks the calls that can reach the network: `bash`, the browser tools and MCP servers' tools
//! (named `SERVER__TOOL`). Everything in their arguments is read for URLs, host names and IPv4 addresses (a
//! command's text on a best-effort basis); see [`crate::scope`] for what an out-of-scope target covers. Anything
//! else, listed as a target or not, is left to the agent and the engagement skill.

use crate::engagement;
use crate::scope::Scope;
use leeway_core::hooks::{Hook, ToolEvent};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub struct Guard {
    /// Leeway's home (where projects' data and sessions are). None: the user's.
    pub home: Option<PathBuf>,
}

/// What the model is told after the reason, so it doesn't look for another way.
const AFTER: &str = "Leeway stopped this call before it ran, as it does for every call that names a target the \
                     engagement lists as out of scope, whatever the approval mode. Don't try to reach it another way; \
                     tell the person, and if the client may want it covered, say so.";

/// Whether calls to `tool` can reach a target.
fn checked(tool: &str) -> bool {
    tool == "bash" || tool.starts_with("browser_") || tool.contains("__") || matches!(tool, "web_fetch" | "fetch")
}

/// Every string in `v`.
fn strings<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    match v {
        Value::String(s) => out.push(s),
        Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        Value::Object(o) => o.values().for_each(|x| strings(x, out)),
        _ => {}
    }
}

impl Guard {
    fn home(&self) -> PathBuf {
        self.home.clone().unwrap_or_else(leeway_core::config::home)
    }

    fn meta(&self, id: &str) -> Option<leeway_core::session::Meta> {
        let dir = self.home().join("sessions").join(id);
        leeway_core::session::Session { dir }.load_meta().ok()
    }

    /// Why this call can't run, or None. `workdir` is where the engagement file is when the project list doesn't
    /// say (a project on another computer).
    pub fn check(&self, project: &str, workdir: &Path, tool: &str, args: &Value) -> Option<String> {
        if !checked(tool) {
            return None;
        }
        let home = self.home();
        let dir = engagement::project_dir(&home, project).unwrap_or_else(|| workdir.to_path_buf());
        engagement::migrate(&home, project, &dir);
        self.check_dir(&dir, args)
    }

    fn check_dir(&self, dir: &Path, args: &Value) -> Option<String> {
        let e = engagement::read(dir);
        e.out_of_scope().next()?;
        let mut texts = vec![];
        strings(args, &mut texts);
        Scope::new(&e).stop(&texts).map(|why| format!("Stopped: {why}. {AFTER}"))
    }
}

impl Hook for Guard {
    fn name(&self) -> String {
        "security scope".into()
    }

    fn handles(&self, event: &str) -> bool {
        event == "pre_tool"
    }

    fn pre_tool(&self, ev: &ToolEvent<'_>) -> Option<String> {
        if !checked(ev.tool) {
            return None;
        }
        // A chat outside a project has no engagement to check against.
        let meta = self.meta(ev.session)?;
        match leeway_core::config::WorkspaceOwner::checked(meta.project.as_deref(), meta.space.as_deref()) {
            Ok(leeway_core::config::WorkspaceOwner::Project(id)) => self.check(id, ev.cwd, ev.tool, ev.args),
            Ok(leeway_core::config::WorkspaceOwner::Space(id)) => match engagement::space_dir(&self.home(), id) {
                Some(dir) => self.check_dir(&dir, ev.args),
                None => Some("Stopped: the Space's engagement folder is unavailable.".into()),
            },
            Ok(leeway_core::config::WorkspaceOwner::Standalone) => None,
            Err(_) => Some("Stopped: invalid workspace owner for the engagement.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn setup() -> (tempfile::TempDir, Guard) {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(
            home.path().join(engagement::FILE),
            "# Northwind\n\n## Targets\n\n- app.northwind.example (web)\n\n## Out of scope\n\n- payments.northwind.example\n",
        )
        .unwrap();
        let g = Guard { home: Some(home.path().to_path_buf()) };
        (home, g)
    }

    #[test]
    fn stops_out_of_scope_calls_whatever_the_tool() {
        let (h, g) = setup();
        let w = h.path();
        let why =
            g.check("p1", w, "browser_navigate", &json!({"url": "https://payments.northwind.example/login"})).unwrap();
        assert!(why.starts_with("Stopped: payments.northwind.example is out of scope"), "{why}");
        assert!(g
            .check("p1", w, "web__fetch", &json!({"input": {"urls": ["https://payments.northwind.example"]}}))
            .is_some());
        // Listed or not, anything else goes ahead.
        assert_eq!(g.check("p1", w, "bash", &json!({"command": "curl -I https://app.northwind.example"})), None);
        assert_eq!(g.check("p1", w, "bash", &json!({"command": "curl -I https://www.northwind.example"})), None);
        assert_eq!(g.check("p1", w, "bash", &json!({"command": "ping 10.9.9.9"})), None);
    }

    #[test]
    fn leaves_other_tools_alone() {
        let (h, g) = setup();
        // Writing the engagement or notes may name out-of-scope targets.
        assert_eq!(g.check("p1", h.path(), "edit", &json!({"text": "skip payments.northwind.example"})), None);
        assert_eq!(
            g.check("p1", h.path(), "update_plan", &json!({"steps": ["skip payments.northwind.example"]})),
            None
        );
    }

    #[test]
    fn finds_the_sessions_project() {
        let (h, g) = setup();
        let s = leeway_core::session::Session { dir: h.path().join("sessions").join("s1") };
        std::fs::create_dir_all(s.dir.join(".state")).unwrap();
        s.save_meta(&leeway_core::session::Meta {
            session_id: "s1".into(),
            project: Some("p1".into()),
            ..Default::default()
        })
        .unwrap();
        let args = json!({"command": "curl https://payments.northwind.example"});
        let ev = ToolEvent {
            session: "s1",
            cwd: h.path(),
            tool: "bash",
            args: &args,
            tool_use_id: None,
            info: &leeway_core::hooks::HookInfo::NONE,
        };
        assert!(g.pre_tool(&ev).is_some());
        // A chat without a project: nothing to check.
        let ev = ToolEvent {
            session: "s2",
            cwd: h.path(),
            tool: "bash",
            args: &args,
            tool_use_id: None,
            info: &leeway_core::hooks::HookInfo::NONE,
        };
        assert_eq!(g.pre_tool(&ev), None);
    }
}
