//! Leeway core: one agent loop that leaves the decisions to the model.
//!
//! The model gets a short, purely descriptive prompt, one `bash` tool, a meter after every turn and an editable
//! transcript file it can rewrite to manage its own context. Everything else is an extension point:
//!
//! * [`tool::Tool`]: tools the model can call (the built-in one is [`bash::BashTool`]).
//! * [`provider::Provider`]: model APIs (see the `leeway-providers` crate).
//! * [`hooks::Hook`]: lifecycle hooks on the person's side (audit, notifications, policy checks).
//! * [`permission::Gate`]: where tool calls that need the person's permission go (Auto, Bypass or Ask mode).
//! * [`skills::SkillSource`]: where skills (directories with a `SKILL.md`) come from.
//! * [`context::ContextManager`]: optional context policies such as compaction (none by default).
//! * [`eval::Environment`] and [`eval::Evaluator`]: prepare a task's workspace and score its outcome.
//! * [`plugin::Plugin`]: a bundle of any of the above, registered into a [`plugin::Registry`].

pub mod activity;
pub mod agent;
pub mod agents;
pub mod artifact;
pub mod bash;
pub mod bot;
pub mod bot_mail;
pub mod canvas;
pub mod catalog;
pub mod compaction;
pub mod config;
pub mod context;
pub mod eval;
pub mod git;
mod helper_call;
pub mod hooks;
pub mod item;
pub mod json_store;
pub mod manifest;
pub mod memory;
pub mod meter;
pub mod models_file;
pub mod permission;
pub mod plan;
pub mod plugin;
mod process;
pub mod project;
pub mod space;
pub mod provider;
pub mod review;
pub mod sandbox;
pub mod session;
pub mod shell_check;
pub mod shellenv;
pub mod skills;
pub mod spend;
pub mod spoken;
pub mod subagent;
pub mod suggest;
pub mod system_prompt;
pub mod testing;
pub mod thread;
pub mod title;
pub mod tool;
pub mod trace;
pub mod undo;
pub mod util;
pub mod worktree;

pub use leeway_host::persistence;
pub use agent::{Agent, Event, RunStatus};
pub use config::Config;
pub use item::{Item, Part};
pub use plugin::{Plugin, Registry};
pub use provider::{Delta, Provider, ProviderError, Request, Response, StreamSink, Usage};
pub use tool::{Budget, Tool, ToolContext, ToolSpec};

/// The default editable prompt source. The top-level system template resolves `{transcript_path}`, `{image_part}`
/// and `{tool_names}` when rendering a model request.
pub fn default_prompt() -> String {
    system_prompt::source(false)
}

/// What fills `{image_part}` in the prompt: how an image is written in Leeway's transcript format.
pub const IMAGE_PART: &str = r#"a part {"type": "image", "path": "/absolute/path.png"} of a user item"#;

/// Appended to the system prompt of interactive sessions only (`prompts/session/interactive.md.jinja`); headless runs use
/// the prompt unchanged.
pub fn interactive_note() -> String {
    system_prompt::SystemPrompt { base_prompt: Some(""), interactive: true, ..Default::default() }.render()
}

/// Leeway's version: the release it was built as (`LEEWAY_RELEASE` at build time, set by the release workflow), or
/// the crate's version for a build from source.
pub const VERSION: &str = pick_version(option_env!("LEEWAY_RELEASE"), env!("CARGO_PKG_VERSION"));

/// The release when one is set and not empty, else `crate_version`.
const fn pick_version(release: Option<&'static str>, crate_version: &'static str) -> &'static str {
    match release {
        Some(v) if !v.is_empty() => v,
        _ => crate_version,
    }
}

#[cfg(test)]
mod version_tests {
    use super::pick_version;

    #[test]
    fn a_release_build_reports_its_release() {
        assert_eq!(pick_version(Some("0.1.145"), "0.1.0"), "0.1.145");
    }

    #[test]
    fn a_build_from_source_reports_the_crate_version() {
        assert_eq!(pick_version(None, "0.1.0"), "0.1.0");
        assert_eq!(pick_version(Some(""), "0.1.0"), "0.1.0");
    }
}
