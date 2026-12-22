//! The scope guardrail: a `pre_tool` hook that stops any call that would reach an out-of-scope or unlisted target.
//!
//! Hooks run before the permission check in every mode, so a stopped call gets no Allow card and Approve all doesn't
//! change it. It checks the calls that can reach the network: `bash`, the browser tools and MCP servers' tools
//! (named `SERVER__TOOL`). Everything in their arguments is read for URLs, host names and IPv4 addresses (a
//! command's text on a best-effort basis); see [`crate::scope`] for what counts as in scope.
//!
//! It also stops a command that names the folder Leeway keeps the engagement in, so the agent reads the engagement
//! and adds targets through the workbench's tools only.

use crate::engagement;
use crate::scope::Scope;
use leeway_core::hooks::{Hook, ToolEvent};
use serde_json::Value;
use std::path::PathBuf;

pub struct Guard {
    /// Leeway's home (where projects' data and sessions are). None: the user's.
    pub home: Option<PathBuf>,
}

/// What the model is told after the reason for an out-of-scope target, so it doesn't look for another way.
const OUT: &str = "Leeway stopped this call before it ran, as it does for every call that names a target the person \
                   listed as out of scope, whatever the approval mode. Don't try to reach it another way. If the client \
                   may want it covered, offer scope_change_draft.";
/// What the model is told after the reason for a target that isn't listed yet.
const UNLISTED: &str =
    "Leeway stopped this call before it ran. If the scope covers it (or the person asked for it), add \
                        it with target_add and run the call again; if you're not sure, ask the person.";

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

    /// The project of session `id`.
    fn project(&self, id: &str) -> Option<String> {
        let dir = self.home().join("sessions").join(id);
        let meta = leeway_core::session::Session { dir }.load_meta().ok()?;
        meta.project.filter(|p| !p.is_empty())
    }

    /// Why this call can't run, or None.
    pub fn check(&self, project: &str, tool: &str, args: &Value) -> Option<String> {
        if !checked(tool) {
            return None;
        }
        let home = self.home();
        let mut texts = vec![];
        strings(args, &mut texts);
        if tool == "bash" {
            if let Ok(dir) = engagement::dir(&home, project) {
                let rel = format!("projects/{project}/security");
                if texts.iter().any(|t| t.contains(&rel) || t.contains(&*dir.to_string_lossy())) {
                    return Some(
                        "the engagement is changed through Leeway, not its file: read it with engagement_get or \
                         target_list, and add targets with target_add."
                            .into(),
                    );
                }
            }
        }
        let e = match engagement::load(&home, project) {
            Ok(e) => e,
            Err(err) => {
                return Some(format!(
                "Leeway can't read this engagement's scope ({err}), so it can't tell whether this call stays in scope"
            ))
            }
        };
        Scope::new(&e).stop(&texts).map(|(out, why)| format!("Stopped: {why}. {}", if out { OUT } else { UNLISTED }))
    }
}

/// The sandbox's side of the scope: with the sandbox on, a project's commands reach only its in-scope targets (and
/// the sites the project page adds), never an out-of-scope one. When the engagement can't be read, the network is
/// off.
pub struct ScopeNet {
    /// Leeway's home. None: the user's.
    pub home: Option<PathBuf>,
}

impl leeway_core::sandbox::NetLimit for ScopeNet {
    fn sites(&self, project: &str) -> Result<Vec<String>, String> {
        let home = self.home.clone().unwrap_or_else(leeway_core::config::home);
        let e = engagement::load(&home, project).map_err(|e| e.to_string())?;
        Ok(Scope::new(&e).sites())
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
        let project = self.project(ev.session)?;
        self.check(&project, ev.tool, ev.args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engagement::{Engagement, Target};
    use serde_json::json;

    fn setup() -> (tempfile::TempDir, Guard) {
        let home = tempfile::tempdir().unwrap();
        let e = Engagement {
            targets: vec![
                Target {
                    value: "app.northwind.example".into(),
                    kind: "web".into(),
                    in_scope: true,
                    notes: String::new(),
                },
                Target {
                    value: "payments.northwind.example".into(),
                    kind: "web".into(),
                    in_scope: false,
                    notes: String::new(),
                },
            ],
            ..Default::default()
        };
        engagement::save(home.path(), "p1", e, None).unwrap();
        let g = Guard { home: Some(home.path().to_path_buf()) };
        (home, g)
    }

    #[test]
    fn stops_out_of_scope_calls_whatever_the_tool() {
        let (_h, g) = setup();
        let why =
            g.check("p1", "browser_navigate", &json!({"url": "https://payments.northwind.example/login"})).unwrap();
        assert!(why.starts_with("Stopped: payments.northwind.example is out of scope"), "{why}");
        assert!(g.check("p1", "bash", &json!({"command": "curl -I https://www.northwind.example"})).is_some());
        assert!(g.check("p1", "web__fetch", &json!({"input": {"urls": ["http://10.9.9.9"]}})).is_some());
        assert_eq!(g.check("p1", "bash", &json!({"command": "curl -I https://app.northwind.example"})), None);
        assert_eq!(g.check("p1", "bash", &json!({"command": "curl https://nvd.nist.gov/"})), None);
    }

    #[test]
    fn leaves_other_tools_alone() {
        let (_h, g) = setup();
        // The workbench's own tools and the agent's notes may name out-of-scope targets.
        assert_eq!(g.check("p1", "scope_check", &json!({"target": "payments.northwind.example"})), None);
        assert_eq!(g.check("p1", "update_plan", &json!({"steps": ["skip payments.northwind.example"]})), None);
    }

    #[test]
    fn the_agent_cant_change_the_engagement() {
        let (h, g) = setup();
        let path = engagement::dir(h.path(), "p1").unwrap().join("engagement.json");
        let why = g.check("p1", "bash", &json!({"command": format!("echo '{{}}' > {}", path.display())})).unwrap();
        assert!(why.contains("target_add"), "{why}");
        assert!(g
            .check("p1", "bash", &json!({"command": "cat ~/.leeway/projects/p1/security/engagement.json"}))
            .is_some());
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
