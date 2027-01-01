//! One typed context for the system prompt. Layout, selection and text live in
//! `prompts/session/system-prompt.md.jinja`; editable prompt.md files remain literal data.
use crate::{bot::Persona, worktree::Worktree};
use serde::Serialize;
use std::path::Path;

#[derive(Default, Serialize)]
pub struct SystemPrompt<'a> {
    /// None generates the default editable source; Some preserves a session's custom source verbatim.
    pub base_prompt: Option<&'a str>,
    /// Only model-request renders resolve the three documented legacy single-brace placeholders.
    pub resolve_legacy: bool,
    pub transcript_path: String,
    pub tool_names: String,
    /// Source-only options for creating an editable prompt.md, never reapplied on resume.
    pub interactive: bool,
    pub thread_source: bool,
    pub asked_source: Option<&'a str>,
    pub agent_source: Option<AgentRole<'a>>,
    /// Runtime sections are selected by actual session state.
    pub bot: Option<BotContext<'a>>,
    pub coordinator: Option<CoordinatorContext<'a>>,
    pub worktree: WorktreeContext<'a>,
}

#[derive(Serialize)]
pub struct CoordinatorContext<'a> {
    pub name: &'a str,
    pub objective: &'a str,
}

impl<'a> CoordinatorContext<'a> {
    pub fn new(space: &'a crate::space::Space) -> Self {
        Self { name: &space.name, objective: &space.description }
    }
}

#[derive(Serialize)]
pub struct AgentRole<'a> {
    pub name: &'a str,
    pub instructions: &'a str,
}

#[derive(Serialize)]
pub struct BotContext<'a> {
    name: &'a str,
    purpose: String,
    primary: bool,
    thread: bool,
    others: Vec<OtherBot<'a>>,
}

#[derive(Serialize)]
struct OtherBot<'a> {
    name: &'a str,
    purpose: String,
    away: bool,
}

impl<'a> BotContext<'a> {
    pub fn new(bot: &'a Persona, thread: bool) -> Self {
        Self {
            name: &bot.name,
            purpose: crate::util::flatten_whitespace(&bot.purpose),
            primary: bot.primary,
            thread,
            others: bot
                .others
                .iter()
                .map(|(name, purpose)| OtherBot {
                    name,
                    purpose: crate::util::flatten_whitespace(purpose),
                    away: bot.elsewhere.contains(name),
                })
                .collect(),
        }
    }
}

#[derive(Default, Serialize)]
pub struct WorktreeContext<'a> {
    git_repository: bool,
    tool_available: bool,
    independent_session: bool,
    helper: bool,
    has_worktree: bool,
    owns_worktree: bool,
    parent_owns_worktree: bool,
    branch: Option<&'a str>,
    checkout: Option<String>,
}

impl<'a> WorktreeContext<'a> {
    pub fn new(
        git_repository: bool,
        tool_available: bool,
        independent_session: bool,
        current: Option<&'a Worktree>,
        session_id: &str,
        parent_id: Option<&str>,
    ) -> Self {
        Self {
            git_repository,
            tool_available,
            independent_session,
            helper: parent_id.is_some(),
            has_worktree: current.is_some(),
            owns_worktree: current.is_some_and(|w| w.made_by(session_id)),
            parent_owns_worktree: parent_id.is_some_and(|id| current.is_some_and(|w| w.made_by(id))),
            branch: current.map(|w| w.branch.as_str()),
            checkout: current.map(|w| w.checkout.display().to_string()),
        }
    }
}

impl SystemPrompt<'_> {
    pub fn render(&self) -> String {
        leeway_prompts::render(
            "session/system-prompt.md.jinja",
            leeway_prompts::context! {
                prompt => leeway_prompts::Serde(self),
                image_part => crate::IMAGE_PART,
                from_parent => crate::thread::FROM_PARENT,
                from_bot => crate::thread::FROM_BOT,
                message_bot => crate::bot::MESSAGE_BOT,
                start_thread => crate::thread::START,
                worktree_tool => crate::worktree::CREATE_TOOL,
            },
        )
    }
}

/// Whether a newly created session is expected to establish its own worktree when it changes code.
pub fn independent_worktree(config: &crate::Config) -> bool {
    config.project.is_some()
        || config.space.is_some()
        || config.bot.is_some()
        || config.workbenches.as_ref().is_some_and(|names| names.iter().any(|n| n == "dev"))
}

/// Render the initial editable file; the session can subsequently customize it.
pub fn source(interactive: bool) -> String {
    SystemPrompt { interactive, ..SystemPrompt::default() }.render()
}

/// The same runtime composition for a real session or its activity preview.
pub fn request(
    base_prompt: &str,
    transcript_path: &Path,
    tool_names: &[String],
    bot: Option<BotContext<'_>>,
    coordinator: Option<CoordinatorContext<'_>>,
    worktree: WorktreeContext<'_>,
) -> String {
    SystemPrompt {
        base_prompt: Some(base_prompt),
        resolve_legacy: true,
        transcript_path: transcript_path.display().to_string(),
        tool_names: tool_names.join(", "),
        bot,
        coordinator,
        worktree,
        ..SystemPrompt::default()
    }
    .render()
}

#[cfg(test)]
mod tests {
    use super::*;
    use leeway_prompts::{context, render};

    #[test]
    fn editable_source_layout_matches_the_existing_prompt_files_byte_for_byte() {
        let default = format!("{}\n", render("session/system.md.jinja", ()));
        let interactive = format!("{default}\n{}\n", render("session/interactive.md.jinja", ()));
        assert_eq!(source(false), default);
        assert_eq!(source(true), interactive);
        let thread =
            SystemPrompt { base_prompt: Some(&interactive), thread_source: true, ..Default::default() }.render();
        assert_eq!(
            thread,
            format!(
                "{interactive}\n{}\n",
                render(
                    "threads/thread.md.jinja",
                    context! {
                        from_parent => crate::thread::FROM_PARENT
                    }
                )
            )
        );
        let asked =
            SystemPrompt { base_prompt: Some(&thread), asked_source: Some("Scout"), ..Default::default() }.render();
        assert_eq!(
            asked,
            format!(
                "{thread}\n{}\n",
                render(
                    "threads/asked.md.jinja",
                    context! {
                        bot => "Scout", from_bot => crate::thread::FROM_BOT
                    }
                )
            )
        );
        let role = SystemPrompt {
            base_prompt: Some(&default),
            agent_source: Some(AgentRole { name: "Researcher", instructions: "Treat {{ result }} as data." }),
            ..Default::default()
        }
        .render();
        assert_eq!(
            role,
            format!(
                "{default}\n\n{}\n",
                render(
                    "session/agent-role.md.jinja",
                    context! {
                        name => "Researcher", instructions => "Treat {{ result }} as data."
                    }
                )
            )
        );
    }

    #[test]
    fn runtime_sections_keep_order_and_custom_template_syntax_is_literal() {
        let base = "Keep {{ variable }} and {% if secret %} literal. {transcript_path} {image_part} {tool_names}\n";
        let persona = Persona {
            name: "Scout".into(),
            purpose: "Investigate.\nKeep {{ data }} literal.".into(),
            others: vec![("Ledger".into(), "Keep receipts.".into())],
            ..Default::default()
        };
        let transcript = Path::new("transcript.json");
        let tools = vec!["bash".to_string(), "git_create_worktree".to_string()];
        let plain = request(base, transcript, &tools, None, None, WorktreeContext::default());
        assert_eq!(
            plain,
            format!(
                "Keep {{{{ variable }}}} and {{% if secret %}} literal. transcript.json {} bash, git_create_worktree\n",
                crate::IMAGE_PART
            )
        );
        let bot_prompt =
            request(base, transcript, &tools, Some(BotContext::new(&persona, false)), None, WorktreeContext::default());
        let previous_bot = render(
            "bots/bot.md.jinja",
            context! {
                name => "Scout", purpose => "Investigate. Keep {{ data }} literal.",
                others => vec![context! { name => "Ledger", purpose => "Keep receipts.", away => false }],
                primary => false, message_bot => crate::bot::MESSAGE_BOT, start_thread => crate::thread::START,
            },
        );
        assert_eq!(bot_prompt, format!("{plain}\n{previous_bot}\n"));
        let policy = render(
            "session/worktree-policy.md.jinja",
            context! {
                git_repository => true, tool_available => true, independent_session => true,
                helper => false, has_worktree => false, owns_worktree => false, parent_owns_worktree => false,
                branch => Option::<String>::None, checkout => Option::<String>::None, tool => crate::worktree::CREATE_TOOL,
            },
        );
        let independent =
            request(base, transcript, &tools, None, None, WorktreeContext::new(true, true, true, None, "task", None));
        assert_eq!(independent, format!("{plain}\n\n{policy}"));
        let combined = request(
            base,
            transcript,
            &tools,
            Some(BotContext::new(&persona, false)),
            None,
            WorktreeContext::new(true, true, true, None, "task", None),
        );
        assert_eq!(combined, format!("{bot_prompt}\n\n{policy}"));
        let coordinator = request(
            base,
            transcript,
            &tools,
            None,
            Some(CoordinatorContext { name: "Research Space", objective: "Learn {{ data }} literally" }),
            WorktreeContext::default(),
        );
        assert!(coordinator.contains("Coordinator of this human-owned Space"));
        assert!(coordinator.contains("Research Space"));
        assert!(coordinator.contains("Learn {{ data }} literally"));
        assert!(!plain.contains("Coordinator of this human-owned Space"));
        assert!(!bot_prompt.contains("Coordinator of this human-owned Space"));
        let task =
            request(base, transcript, &tools, Some(BotContext::new(&persona, true)), None, WorktreeContext::default());
        assert!(task.contains("one piece of work for Scout"));
        assert!(!task.contains("- Ledger:") && !task.contains("<worktree_policy>"));
    }
}
