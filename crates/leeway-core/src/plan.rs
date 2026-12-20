//! A session's plan: the steps of its work, which the model keeps with the [`TOOL`] tool and the app shows above the
//! transcript (and, for a thread, on its parent's thread rows as "3 of 5").
//!
//! The plan lives in the session's folder, not in the transcript, so compaction and the model's own transcript edits
//! can't drop it:
//!
//! ```text
//! .state/plan.json   the steps, each pending, in progress or done (no file: no plan)
//! ```
//!
//! The model is shown the plan again when it may have lost it: with each new message while steps are open, and after
//! compaction or an edit of the transcript. When steps stay open through many tool calls without an update, it is
//! reminded to tick them (see [`STALE_CALLS`]).

use crate::tool::{Tool, ToolContext, ToolSpec};
use crate::util::now;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const TOOL: &str = "update_plan";
/// Most steps a plan holds.
pub const MAX_STEPS: usize = 20;
/// Longest step, in characters.
const MAX_TEXT: usize = 200;
/// Tool calls without an update, while steps are open, before the model is reminded to keep the plan current.
pub const STALE_CALLS: u32 = 10;
/// How the note that shows the model its plan starts.
pub const NOTE: &str = "[harness] your plan";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    InProgress,
    Done,
}

impl Status {
    fn parse(s: &str) -> Option<Status> {
        match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "" | "pending" | "todo" | "not_started" => Some(Status::Pending),
            "in_progress" | "doing" | "active" | "current" => Some(Status::InProgress),
            "done" | "completed" | "complete" | "finished" => Some(Status::Done),
            _ => None,
        }
    }

    fn mark(&self) -> &'static str {
        match self {
            Status::Pending => "[ ]",
            Status::InProgress => "[>]",
            Status::Done => "[x]",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub text: String,
    pub status: Status,
}

/// The plan of one session.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// When the model last changed it.
    pub updated: f64,
}

/// How far a plan is, for a thread's row: "3 of 5", and the step in progress.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    /// The step in progress, or else the first one not done.
    pub now: Option<String>,
}

fn path(session_dir: &Path) -> PathBuf {
    session_dir.join(".state").join("plan.json")
}

impl Plan {
    /// The plan of the session in `session_dir`; None when it has none.
    pub fn load(session_dir: &Path) -> Option<Plan> {
        let p: Plan = serde_json::from_slice(&std::fs::read(path(session_dir)).ok()?).ok()?;
        (!p.steps.is_empty()).then_some(p)
    }

    /// Save `plan`, or remove the file when it is None or has no steps.
    pub fn store(session_dir: &Path, plan: Option<&Plan>) -> std::io::Result<()> {
        match plan.filter(|p| !p.steps.is_empty()) {
            Some(p) => {
                std::fs::create_dir_all(session_dir.join(".state"))?;
                let tmp = path(session_dir).with_extension("json.tmp");
                std::fs::write(&tmp, serde_json::to_vec_pretty(p).unwrap_or_default())?;
                std::fs::rename(tmp, path(session_dir))
            }
            None => match std::fs::remove_file(path(session_dir)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        }
    }

    pub fn done(&self) -> usize {
        self.steps.iter().filter(|s| s.status == Status::Done).count()
    }

    /// Steps not done yet.
    pub fn open(&self) -> usize {
        self.steps.len() - self.done()
    }

    pub fn progress(&self) -> Progress {
        let now = self
            .steps
            .iter()
            .find(|s| s.status == Status::InProgress)
            .or_else(|| self.steps.iter().find(|s| s.status != Status::Done))
            .map(|s| s.text.clone());
        Progress { done: self.done(), total: self.steps.len(), now }
    }

    /// The steps, one a line, each with its mark: `[x]` done, `[>]` in progress, `[ ]` not started.
    pub fn render(&self) -> String {
        self.steps.iter().map(|s| format!("{} {}", s.status.mark(), s.text)).collect::<Vec<_>>().join("\n")
    }

    /// The note that shows the model its plan; `why` says why it is shown now.
    pub fn note(&self, why: &str) -> String {
        format!("{NOTE} ({} of {} done{why}):\n{}", self.done(), self.steps.len(), self.render())
    }

    /// A plan from the tool's `steps` argument.
    pub fn parse(args: &Value) -> Result<Plan, String> {
        let Some(list) = args.get("steps").and_then(Value::as_array) else {
            return Err(format!(
                "{TOOL}: `steps` must be a list of {{\"text\", \"status\"}}; the plan was not changed"
            ));
        };
        if list.len() > MAX_STEPS {
            return Err(format!("{TOOL}: at most {MAX_STEPS} steps; the plan was not changed"));
        }
        let mut steps = vec![];
        for (i, v) in list.iter().enumerate() {
            let (text, status) = match v {
                Value::String(s) => (s.as_str(), ""),
                Value::Object(o) => (
                    o.get("text").or_else(|| o.get("step")).and_then(Value::as_str).unwrap_or(""),
                    o.get("status").and_then(Value::as_str).unwrap_or(""),
                ),
                _ => ("", ""),
            };
            let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                return Err(format!("{TOOL}: step {} has no text; the plan was not changed", i + 1));
            }
            let status = Status::parse(status).ok_or_else(|| {
                format!("{TOOL}: step {} has status {status:?}; use pending, in_progress or done", i + 1)
            })?;
            let text = if text.chars().count() > MAX_TEXT {
                format!("{}…", text.chars().take(MAX_TEXT - 1).collect::<String>())
            } else {
                text
            };
            steps.push(Step { text, status });
        }
        if steps.iter().filter(|s| s.status == Status::InProgress).count() > 1 {
            return Err(format!("{TOOL}: only one step can be in_progress at a time; the plan was not changed"));
        }
        Ok(Plan { steps, updated: now() })
    }
}

/// Give the model the plan tool when `plan` is on in its config; take it away otherwise.
pub fn install(registry: &mut crate::plugin::Registry, config: &crate::Config) {
    registry.remove_tool(TOOL);
    if config.plan {
        registry.add_tool(Arc::new(PlanTool));
    }
}

struct PlanTool;

impl Tool for PlanTool {
    /// Only the session's own bookkeeping in Leeway: nothing of the person's can be lost (see [`Tool::harmless`]).
    fn harmless(&self, _args: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: TOOL.into(),
            description: format!(
                "Keep a short plan of the work, shown to the person above the conversation (and, in a thread, to the \
                 session that started it). Use it for work of three or more steps; skip it for quick questions. Send \
                 the whole list each time, in order: each step a few words, status pending, in_progress or done, at \
                 most one in_progress. Update it as you go: mark a step done as soon as it is, and the next one \
                 in_progress. Add, drop or reword steps when the work changes. An empty list removes the plan. At \
                 most {MAX_STEPS} steps."
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "steps": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "text": {"type": "string", "description": "The step, in a few words."},
                                "status": {"type": "string", "enum": ["pending", "in_progress", "done"]}
                            },
                            "required": ["text", "status"]
                        }
                    }
                },
                "required": ["steps"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let plan = Plan::parse(args)?;
        Plan::store(ctx.session_dir, Some(&plan)).map_err(|e| format!("{TOOL}: could not save the plan: {e}"))?;
        if plan.steps.is_empty() {
            return Ok("Plan removed.".into());
        }
        let left = if plan.open() == 0 {
            "all done".to_string()
        } else {
            format!("{} of {} done", plan.done(), plan.steps.len())
        };
        Ok(format!("Plan updated ({left}):\n{}", plan.render()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steps_and_statuses() {
        let p = Plan::parse(&json!({"steps": [
            {"text": "Read the  code", "status": "done"},
            {"text": "Change it", "status": "in_progress"},
            {"text": "Test it", "status": "pending"},
            "Report back"
        ]}))
        .unwrap();
        assert_eq!(p.steps.len(), 4);
        assert_eq!(p.steps[0].text, "Read the code");
        assert_eq!(p.steps[3].status, Status::Pending);
        assert_eq!(p.done(), 1);
        assert_eq!(p.open(), 3);
        assert_eq!(p.progress(), Progress { done: 1, total: 4, now: Some("Change it".into()) });
        assert_eq!(p.render().lines().next(), Some("[x] Read the code"));
    }

    #[test]
    fn refuses_two_in_progress_and_unknown_status() {
        let two = json!({"steps": [{"text": "a", "status": "in_progress"}, {"text": "b", "status": "in_progress"}]});
        assert!(Plan::parse(&two).unwrap_err().contains("only one"));
        let odd = json!({"steps": [{"text": "a", "status": "maybe"}]});
        assert!(Plan::parse(&odd).unwrap_err().contains("maybe"));
        assert!(Plan::parse(&json!({"steps": [{"text": " ", "status": "done"}]})).is_err());
        assert!(Plan::parse(&json!({})).is_err());
    }

    #[test]
    fn stores_and_removes() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Plan::load(dir.path()).is_none());
        let p = Plan::parse(&json!({"steps": [{"text": "a", "status": "pending"}]})).unwrap();
        Plan::store(dir.path(), Some(&p)).unwrap();
        assert_eq!(Plan::load(dir.path()).unwrap().steps, p.steps);
        Plan::store(dir.path(), Some(&Plan::default())).unwrap();
        assert!(Plan::load(dir.path()).is_none());
        Plan::store(dir.path(), None).unwrap();
    }

    #[test]
    fn progress_falls_back_to_the_first_open_step() {
        let p = Plan::parse(&json!({"steps": [{"text": "a", "status": "done"}, {"text": "b", "status": "pending"}]}))
            .unwrap();
        assert_eq!(p.progress().now.as_deref(), Some("b"));
        let all = Plan::parse(&json!({"steps": [{"text": "a", "status": "done"}]})).unwrap();
        assert_eq!(all.progress().now, None);
    }
}
