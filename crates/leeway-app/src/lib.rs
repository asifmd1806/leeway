//! The backend behind Leeway's windows: the desktop app (Tauri) and the web app (`leeway serve`) run the same code
//! here, so a session opened in one behaves the same in the other, and in the CLI.
//!
//! * [`backend`]: the commands the window calls (open a session, send a message, undo, settings, sign-in).
//! * [`worker`]: the thread an open session runs on, and the events it sends to the window.
//! * [`pool`]: the open session's worker and those running in the background (threads, and sessions the person
//!   left while a turn ran).
//! * [`bookmarks`]: replies the person bookmarked, across sessions.
//! * [`files`]: the session's folders for the Dev workbench's Files view, on this computer or another one.
//! * [`workbenches`]: the workbenches that ship with Leeway, for Settings to install.
//! * [`terminals`]: shells in a project's folder, on this computer or over SSH, for the window's terminal view.
//! * [`daemon`]: the desktop app's backend in a process of its own, so sessions outlive the app; [`hub`] and
//!   [`endpoint`]: the apps connected to a daemon, and how they reach it.
//! * [`keeper`]: the process the desktop app's terminals on this computer run in, so they outlive the app.
//! * [`web`]: the local web server for `leeway serve`.
//! * [`schedules`]: scheduled sessions: the schedules file, recurrences and permission sets.
//! * [`scheduler`]: the loop that starts scheduled runs on time, in the app, `leeway serve` or `leeway scheduler run`.
//! * [`review`]: the Dev workbench's review panel: branches and diffs of the session's repositories.
//! * [`skill_copy`]: the person's own skills copied to the SSH hosts that run their chats.
//! * [`notifications`]: what bots tell the person outside their chats: the `notify` tool, priorities and digests.
//! * [`reveal`]: open one of the session's folders in the file manager (desktop app only).
//! * [`app_hooks`]: hook events the app runs itself: the git panel's commits and a task marked done.

/// The browser the agent drives with the `browser` command (see `leeway_browser::cli`).
pub use leeway_browser as browser;
/// The shared Security catalog CLI, also available through the desktop's bundled Bash helper.
pub use leeway_workbench_security::cli as security_cli;
pub mod app_hooks;
pub mod backend;
pub mod bookmarks;
pub mod browse;
pub use leeway_workbench_shared::files;
pub mod bot_messages;
pub mod bot_post;
pub mod daemon;
pub mod endpoint;
pub mod git_ai;
pub mod history;
pub mod host_runs;
pub mod hostd;
pub mod hub;
pub mod keeper;
pub mod login;
pub mod media;
pub mod notifications;
pub mod onhost;
pub mod pool;
pub mod recommend;
pub mod relay;
pub mod remote;
pub mod reveal;
pub mod review;
pub mod routines;
pub mod scheduler;
pub mod schedules;
pub mod secrets;
pub mod settings;
pub mod skill_copy;
pub mod terminals;
pub mod turns;
mod util;
pub mod web;
pub mod workbenches;
pub mod worker;
pub mod worktrees;

pub use backend::{standard_registry, Backend, BaseRegistry, PluginInfo, Sink, Use};

/// Tests save keys with a fixed vault key from the environment, so they never touch the system keychain.
#[cfg(test)]
pub(crate) fn test_vault_key() {
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
}
