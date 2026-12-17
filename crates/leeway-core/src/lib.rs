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
pub mod hooks;
pub mod item;
pub mod manifest;
pub mod memory;
pub mod meter;
pub mod models_file;
pub mod permission;
pub mod plan;
pub mod plugin;
pub mod project;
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
pub mod testing;
pub mod thread;
pub mod title;
pub mod trace;
pub mod tool;
pub mod undo;
pub mod util;

pub use agent::{Agent, Event, RunStatus};
pub use config::Config;
pub use item::{Item, Part};
pub use plugin::{Plugin, Registry};
pub use provider::{Delta, Provider, ProviderError, Request, Response, StreamSink, Usage};
pub use tool::{Budget, Tool, ToolContext, ToolSpec};

/// The default system prompt. `{transcript_path}` and `{image_part}` are filled in when a session starts
/// (`{tool_names}` too, for prompts that use it).
pub const DEFAULT_PROMPT: &str = include_str!("prompt.md");

/// What fills `{image_part}` in the prompt: how an image is written in Leeway's transcript format.
pub const IMAGE_PART: &str = r#"a part {"type": "image", "path": "/absolute/path.png"} of a user item"#;

/// Appended to the system prompt of interactive sessions only; headless runs use the prompt unchanged.
pub const INTERACTIVE_NOTE: &str = "\nThis is an interactive session with a person. A reply without a tool call ends \
your turn and is shown to them; their next message continues the session.\n";

/// Version of this crate.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
