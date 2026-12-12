//! The `subagent` tool: the model hands a self-contained task to a fresh session that runs on the model of the tier
//! it names (fast, standard or deep thinking, see [`crate::catalog::ModelTiers`]) and gets that session's final
//! reply back.
//!
//! A subagent has the same tools, hooks and working folder as the session that started it, but none of its
//! conversation, and it can't start subagents of its own. Its session is kept under the parent session's
//! `subagents/` folder, so it can be read or resumed like any other.

use crate::agent::Agent;
use crate::agents::AgentDef;
use crate::catalog::{self, Tier};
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
    /// The tiers and their models, as the description tells the model.
    tiers: String,
    /// The agents a task can be handed to by name (see [`crate::agents`]).
    agents: Vec<AgentDef>,
}

impl SubagentTool {
    pub fn new(registry: Registry, config: &crate::Config, workdir: &Path) -> SubagentTool {
        let tiers = catalog::tiers_summary(config, &registry.provider_names());
        let agents = crate::agents::load(workdir, config.load_project_files);
        SubagentTool { registry, tiers, agents }
    }
}

impl Tool for SubagentTool {
    fn spec(&self) -> ToolSpec {
        let mut parameters = json!({
            "type": "object",
            "properties": {
                "task": {"type": "string", "description": "The whole task, written for someone who hasn't seen this conversation."},
                "tier": {"type": "string", "enum": ["fast", "standard", "deep"], "description": "Which model runs it."}
            },
            "required": ["task", "tier"]
        });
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
                    .map(|a| if a.description.is_empty() { a.name.clone() } else { format!("{} ({})", a.name, a.description) })
                    .collect::<Vec<_>>()
                    .join("; ")
            );
        }
        ToolSpec {
            name: NAME.into(),
            description: format!(
                "Hand a self-contained task to a subagent: a fresh session with your tools and working directory \
                 but none of this conversation, which works until it is done and returns its final reply. Write the \
                 task so it stands alone (what to do, where, what to report back). Pick the tier that fits: `fast` \
                 for small, quick jobs a cheap model does well (finding files, summarising, simple edits), \
                 `standard` for everyday work, `deep` for hard problems that need careful reasoning (design, tricky \
                 bugs, reviews). Subagents run one at a time and can't start subagents themselves. Current tiers: \
                 {}.{agents}",
                self.tiers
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
                format!("subagent: no agent {name:?}; the agents are: {}", if names.is_empty() { "none".into() } else { names.join(", ") })
            })?),
            None => None,
        };
        // The agent's own tier wins: it was picked for the role.
        let tier_text = def
            .and_then(|d| d.tier.as_deref())
            .or_else(|| args.get("tier").and_then(Value::as_str))
            .unwrap_or("standard");
        let tier = Tier::parse(tier_text)
            .ok_or_else(|| format!("subagent: unknown tier {tier_text:?}; use fast, standard or deep"))?;
        let choice = catalog::resolve_tier(ctx.config, tier, &self.registry.provider_names());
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
            let prompt = std::fs::read_to_string(session.prompt_path()).unwrap_or_else(|_| crate::DEFAULT_PROMPT.to_string());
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
        if let Some(book) = &ctx.budget.book {
            agent.set_spend_book(book.clone());
        }

        // The subagent's steps go to the tool's output file, so the person can follow what it did.
        let log = std::fs::File::create(&ctx.output_path).ok().map(|f| Arc::new(Mutex::new(f)));
        if let Some(log) = &log {
            if let Ok(mut f) = log.lock() {
                let who = def.map(|d| format!(" as {}", d.name)).unwrap_or_default();
                let _ = writeln!(f, "subagent{who} ({} tier) on {label}\nsession: {}\n\n# task\n{task}\n", tier.as_str(), dir.display());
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
        let stand_in = if choice.assigned { "" } else { " (no model is set for this tier, so it used this session's)" };
        let who = def.map(|d| format!(" {}", d.name)).unwrap_or_default();
        let head = format!(
            "[subagent{who}, {} tier, on {label}{stand_in}: {}, {} model call(s), {} tokens in, {} out{cost}; session {}]",
            tier.as_str(),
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
