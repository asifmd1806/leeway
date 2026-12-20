//! The `subagent` tool: the model hands a self-contained task to a fresh session that runs on the model and effort
//! it picks from the person's selected models (see [`crate::models_file`]) and gets that session's final reply back.
//!
//! A subagent has the same tools, hooks and working folder as the session that started it, but none of its
//! conversation, and it can't start subagents of its own. Its session is kept under the parent session's
//! `subagents/` folder, so it can be read or resumed like any other.

use crate::agent::Agent;
use crate::agents::AgentDef;
use crate::catalog;
use crate::models_file::Helpers;
use crate::plugin::Registry;
use crate::session::Session;
use crate::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub const NAME: &str = "subagent";

pub struct SubagentTool {
    /// The registry subagents are built from (without this tool, so they can't nest).
    registry: Registry,
    /// The models a task can run on, as the description lists them.
    helpers: Helpers,
    /// The agents a task can be handed to by name (see [`crate::agents`]).
    agents: Vec<AgentDef>,
}

impl SubagentTool {
    pub fn new(registry: Registry, config: &crate::Config, workdir: &Path) -> SubagentTool {
        let helpers = Helpers::new(config, &registry);
        let agents = crate::agents::load(workdir, config.load_project_files);
        SubagentTool { registry, helpers, agents }
    }
}

impl Tool for SubagentTool {
    /// Only the session's own bookkeeping in Leeway: nothing of the person's can be lost (see [`Tool::harmless`]).
    fn harmless(&self, _args: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        let mut parameters = json!({
            "type": "object",
            "properties": {
                "task": {"type": "string", "description": "The whole task, written for someone who hasn't seen this conversation."}
            },
            "required": ["task"]
        });
        self.helpers.add_parameters(&mut parameters);
        let mut agents = String::new();
        if !self.agents.is_empty() {
            let names: Vec<&str> = self.agents.iter().map(|a| a.name.as_str()).collect();
            parameters["properties"]["agent"] = json!({
                "type": "string",
                "enum": names,
                "description": "Run the task as one of these agents: it works by that agent's instructions."
            });
            agents = format!(
                " Agents you can hand a task to with `agent` (pick one when the task fits it): {}.",
                self.agents
                    .iter()
                    .map(|a| if a.description.is_empty() {
                        a.name.clone()
                    } else {
                        format!("{} ({})", a.name, a.description)
                    })
                    .collect::<Vec<_>>()
                    .join("; ")
            );
        }
        ToolSpec {
            name: NAME.into(),
            description: format!(
                "Hand a self-contained task to a subagent: a fresh session with your tools and working directory \
                 but none of this conversation, which works until it is done and returns its final reply. Write the \
                 task so it stands alone (what to do, where, what to report back). Subagents run one at a time and \
                 can't start subagents themselves.{agents}{}",
                self.helpers.description()
            ),
            parameters,
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let task = args.get("task").and_then(Value::as_str).unwrap_or("").trim();
        if task.is_empty() {
            return Err("subagent: `task` is empty; nothing was run".into());
        }
        let named = args.get("agent").and_then(Value::as_str).map(str::trim).filter(|a| !a.is_empty());
        let def = match named {
            Some(name) => Some(self.agents.iter().find(|a| a.name == name).ok_or_else(|| {
                let names: Vec<&str> = self.agents.iter().map(|a| a.name.as_str()).collect();
                format!(
                    "subagent: no agent {name:?}; the agents are: {}",
                    if names.is_empty() { "none".into() } else { names.join(", ") }
                )
            })?),
            None => None,
        };
        // The agent's own model and effort win: they were picked for the role.
        let str_arg = |k: &str| args.get(k).and_then(Value::as_str);
        let model = def.and_then(|d| d.model.as_deref()).or_else(|| str_arg("model"));
        let effort = def.and_then(|d| d.effort.as_deref()).or_else(|| str_arg("effort"));
        let (choice, note) = self.helpers.choose(model, effort).map_err(|e| format!("subagent: {e}"))?;
        let mut config = catalog::subagent_config(ctx.config, &choice);
        config.workdir = Some(ctx.workdir.to_path_buf());
        // What the session may still spend is the subagent's limit: its spending counts as the session's.
        let limits = ctx.budget.book.as_ref().map(|b| b.limits()).unwrap_or_default();
        let session_cap = limits.session_usd.filter(|_| limits.enabled);
        let left = [ctx.config.max_cost_usd, session_cap]
            .into_iter()
            .flatten()
            .map(|cap| (cap - ctx.budget.session_spent).max(0.0))
            .reduce(f64::min);
        if let Some(left) = left {
            config.max_cost_usd = Some(left);
        }
        let label = format!("{}/{}", choice.provider, choice.model);
        let provider = self.registry.provider(&config).map_err(|e| format!("subagent: {label}: {e:#}"))?;
        let session = Session::create(&ctx.session_dir.join("subagents"), ctx.workdir, &config)
            .map_err(|e| format!("subagent: could not make its session: {e:#}"))?;
        if let Some(d) = def {
            let prompt =
                std::fs::read_to_string(session.prompt_path()).unwrap_or_else(|_| crate::DEFAULT_PROMPT.to_string());
            std::fs::write(session.prompt_path(), format!("{prompt}{}", crate::agents::prompt_addition(d)))
                .map_err(|e| format!("subagent: could not write its prompt: {e}"))?;
            let mut meta = session.load_meta().map_err(|e| format!("subagent: {e:#}"))?;
            meta.agent = Some(d.name.clone());
            session.save_meta(&meta).map_err(|e| format!("subagent: {e:#}"))?;
        }
        let dir = session.dir.clone();
        let mut agent = Agent::with_provider(config, session, self.registry.clone(), provider)
            .map_err(|e| format!("subagent: {e:#}"))?;
        agent.share_cancel(ctx.cancel.clone());
        agent.as_subagent(def.map(|d| d.name.as_str()).unwrap_or("general-purpose"), ctx.session_dir);
        if let Some(book) = &ctx.budget.book {
            agent.set_spend_book(book.clone());
        }

        // The subagent's steps go to the tool's output file, so the person can follow what it did.
        let log = std::fs::File::create(&ctx.output_path).ok().map(|f| Arc::new(Mutex::new(f)));
        if let Some(log) = &log {
            if let Ok(mut f) = log.lock() {
                let who = def.map(|d| format!(" as {}", d.name)).unwrap_or_default();
                let _ = writeln!(
                    f,
                    "subagent{who} on {label}{}\nsession: {}\n\n# task\n{task}\n",
                    effort_text(&choice),
                    dir.display()
                );
            }
            let log = log.clone();
            agent.set_observer(move |ev| {
                let line = match ev {
                    crate::Event::ToolStart { name, args, .. } => {
                        let a: String = args.to_string().chars().take(300).collect();
                        format!("→ {name} {a}")
                    }
                    crate::Event::ToolEnd { name, ok, .. } => format!("  {name} {}", if *ok { "ok" } else { "failed" }),
                    crate::Event::Assistant { text } => format!("\n{text}\n"),
                    crate::Event::Retry { reason, .. } => format!("retry: {reason}"),
                    crate::Event::Hook { event, messages, .. } if !messages.is_empty() => {
                        format!("{event} hook: {}", messages.join("; "))
                    }
                    _ => return,
                };
                if let Ok(mut f) = log.lock() {
                    let _ = writeln!(f, "{line}");
                }
            });
        }

        let ran = agent.run(task);
        // Counted as the session's whether or not the run finished.
        ctx.budget.spent.lock().unwrap_or_else(|e| e.into_inner()).push(agent.meta.meter.clone());
        let (status, summary) = ran.map_err(|e| format!("subagent on {label} stopped: {e:#}"))?;
        let m = &agent.meta.meter;
        let cost = match (m.cost_known, m.cost_usd) {
            (false, _) => String::new(),
            (true, c) if c < 0.01 => format!(", ${c:.4}"),
            (true, c) => format!(", ${c:.2}"),
        };
        let who = def.map(|d| format!(" {}", d.name)).unwrap_or_default();
        let note = note.map(|n| format!(" ({n})")).unwrap_or_default();
        let head = format!(
            "[subagent{who} on {label}{}{note}: {}, {} model call(s), {} tokens in, {} out{cost}; session {}]",
            effort_text(&choice),
            status.as_str(),
            m.turn,
            crate::meter::group(m.input_tokens),
            crate::meter::group(m.output_tokens),
            dir.display()
        );
        let text = format!("{head}\n\n{}", summary.trim());
        if status.ok() {
            Ok(text)
        } else {
            Err(text)
        }
    }
}

/// `, effort X` for a helper that was sent one, for its log and result.
fn effort_text(choice: &catalog::HelperModel) -> String {
    choice.reasoning_effort.as_deref().map(|e| format!(", effort {e}")).unwrap_or_default()
}
