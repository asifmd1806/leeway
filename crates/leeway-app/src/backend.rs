//! The commands behind the window, the same for the desktop app (called through Tauri) and the web app (called over
//! the local HTTP server). One session is open at a time; it runs on its own thread (see [`crate::worker`]) and its
//! events go to the window through the `sink` the host gives.
//!
//! This file holds the types the window sees, [`Backend`] itself, settings, and the helpers the commands share (the
//! home `config.json`, provider keys, MCP sources). The commands live in files by area, in `backend/`, and
//! `dispatch.rs` holds [`Backend::call`], which reaches each by name for the web app:
//!
//! * `chat.rs`: the session open in the window. `sessions.rs`: chats by id, the sidebar's list, the side panel's chat.
//! * `projects.rs`: projects and sections. `project_page.rs`: a project's page. `bots.rs`: bots, their notifications.
//! * `artifacts.rs`, `panels.rs` (the workbenches' side panels), `workbench.rs` (installing workbenches, the market).
//! * `providers.rs`: providers, models and ChatGPT sign-in.
//! * `mcp.rs`, `review_comments.rs`, `forks.rs` (forks and bookmarks), `terminals.rs`, `hosts.rs`, `schedules.rs`.
//! * `on_host.rs` and the `host_*.rs` files: the same commands for a chat or project on an SSH host.

use crate::bookmarks::{self, Bookmark, Bookmarks};
use crate::history::Entry;
use crate::pool::{Open, Pool};
use crate::scheduler::Scheduler;
use crate::schedules::{self as sched, Schedules};
use crate::settings::{self, DesktopSettings, KeyStore};
use crate::terminals::{Buffer, TerminalInfo};
use crate::util::{b64, err};
use crate::workbenches::{catalog, Info as WorkbenchInfo, Installed};
use crate::worker::{self, Cmd, RegistryFn, Start};
use leeway_core::bot::{self, BotDraft, Picture};
use leeway_core::catalog::{self, Fetch};
use leeway_core::hooks::HookStat;
use leeway_core::manifest::DirPlugin;
use leeway_core::plugin::{Plugin, Registry};
use leeway_core::project::{self, Draft, Edit, Folder, Project, Projects, Section};
use leeway_core::review::{self, Anchor, Author, DiffRef, Place, Reviews, Thread};
use leeway_core::session::Session;
use leeway_core::spend::SpendBook;
use leeway_core::title::TitleSource;
use leeway_core::Config;
use leeway_host::pty::{Shell, Size};
use leeway_host::Place as HostPlace;
use leeway_providers::chatgpt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

mod artifacts;
mod bot_tasks;
mod bots;
mod chat;
mod dispatch;
mod forks;
mod git_ai;
mod host_bots;
mod host_terminals;
mod hosts;
mod mcp;
pub(crate) mod on_host;
mod panels;
mod project_page;
mod projects;
mod spaces;
mod providers;
mod review_comments;
mod schedules;
mod sessions;
mod space_creation;
mod studio;
mod terminals;
mod usage;
mod voice;
mod workbench;

/// What a registry is built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// To read provider names and default models: start nothing.
    Probe,
    /// For a session: MCP servers may be started.
    Session,
}

/// The most of a text artifact the viewer is sent, in bytes.
const TEXT_SHOW_MAX: u64 = 1 << 20;

/// Builds a session's registry without the app's hook: core parts, the built-in providers, the enabled plugins and,
/// for a session, the tools of its MCP servers.
pub type BaseRegistry = Arc<dyn Fn(&Config, &Path, Use) -> anyhow::Result<Registry> + Send + Sync>;

/// The usual registry: core parts, event hooks from config.json, the built-in providers, the
/// enabled plugins (compiled-in ones from `catalog`, then plugin folders) and, for a session, the tools of the MCP
/// servers in `mcp_servers` and in plugin folders.
pub fn standard_registry(catalog: fn() -> Vec<Box<dyn Plugin>>) -> BaseRegistry {
    Arc::new(move |config: &Config, cwd: &Path, purpose: Use| {
        let mut r = Registry::core(config, cwd);
        if let Some(h) = leeway_market::hooks::config_hooks(config.hooks.as_ref()) {
            r.add_hook(Arc::new(h));
        }
        r.install(&leeway_providers::BuiltinProviders, config)?;
        let cat = catalog();
        let mut servers = config.session_mcp_servers();
        for name in &config.plugins {
            if let Some(p) = cat.iter().find(|p| p.name() == name) {
                r.install(p.as_ref(), config)?;
                continue;
            }
            let names: Vec<String> = cat.iter().map(|p| p.name().to_string()).collect();
            let p = DirPlugin::find(name, cwd, config.load_project_files).ok_or_else(|| {
                anyhow::anyhow!(
                    "unknown plugin {name:?}; built in: {}; or a folder in ~/.leeway/plugins",
                    names.join(", ")
                )
            })??;
            r.install(&p, config)?;
            for (k, v) in p.mcp_servers() {
                servers.entry(k).or_insert(v);
            }
        }
        for w in session_workbenches(config) {
            r.install(&w, config)?;
            for (k, v) in w.mcp_servers() {
                servers.entry(k).or_insert(v);
            }
        }
        for p in market_plugins(config) {
            r.install(&p, config)?;
            for (k, v) in p.mcp_servers(cwd) {
                servers.entry(k).or_insert(v);
            }
        }
        if purpose == Use::Session {
            if config.space.is_some() && config.space_skills.iter().any(|s| s.name == "browser")
                && r.skills(cwd).iter().any(|s| s.name == "browser") {
                r.add_environment(Arc::new(leeway_browser::skill::Command));
            }
            leeway_mcp::search::skills::add_find_skills(&mut r, cwd, config);
            // Every session of a bot can notify the person (see crate::notifications).
            if let Some(t) = crate::notifications::tool_for(config) {
                r.add_tool(t);
            }
        }
        if purpose == Use::Session && !servers.is_empty() {
            let c = leeway_mcp::connect(&servers, cwd);
            match c.register(&mut r, &config.mcp_mode) {
                Ok(()) => leeway_mcp::search::add_search_tool(&mut r, Some(&c), config),
                Err(e) => tracing::warn!(target: "mcp", "{e}"),
            }
            if !c.failures.is_empty() {
                for f in &c.failures {
                    tracing::warn!(target: "mcp", server = %f.server, "MCP server {} did not start: {}", f.server, f.error);
                }
            }
        }
        Ok(r)
    })
}

/// Where events for the window go. Each is a JSON object with a `kind`.
pub type Sink = Arc<dyn Fn(Value) + Send + Sync>;

pub type Res<T> = Result<T, String>;

fn home() -> PathBuf {
    leeway_core::config::home()
}

/// The most one `artifacts part` gives: a player asks for a range at a time.
const ARTIFACT_PART: u64 = 4 << 20;

/// The person's home folder, for plugin sources given as a relative path.
fn dirs_home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[derive(Clone, Debug, Serialize)]
pub struct PluginInfo {
    pub name: String,
    pub description: String,
}

#[derive(Serialize)]
pub struct ProviderInfo {
    pub name: String,
    /// The service's own name ("Groq", "OpenAI").
    pub label: String,
    pub default_model: Option<String>,
    /// How the provider signs in: `key` (an API key), `optional-key` (a server on this computer that may take
    /// one), `account` (`leeway login`), or `cloud` (an API key or the cloud's own sign-in, such as `aws sso login`).
    pub auth: String,
    pub key_env: String,
    pub key: &'static str,
    /// The command that prints its key (config.json's `api_key_command`), when it has one.
    pub key_command: Option<String>,
    /// The address it sends requests to, when it has a fixed one.
    pub api_base: Option<String>,
    /// Where its model list is asked for, when the person set an address of its own (config.json's `models_url`).
    pub models_url: Option<String>,
    /// Whether its API can list its models (Settings > Providers fetches them).
    pub lists_models: bool,
    /// Added in config.json's `providers`.
    pub custom: bool,
    /// Makes media only (ElevenLabs, fal...), so it has no chat models.
    pub media_only: bool,
    pub note: Option<String>,
    /// The API it speaks (`openai-chat`, `anthropic`...); a built-in's own name.
    pub kind: String,
    /// Has settings of its own in config.json's `providers`: added or adjusted in Settings > Providers.
    pub added: bool,
    /// Shown in Settings > Providers' list: added, holding a key or a sign-in, or used by the default model or a
    /// tier, and not removed from the list.
    pub listed: bool,
    /// Whether Leeway asks its API for its models; off when the person enters them.
    pub discover: bool,
    /// Extra HTTP headers sent with every request, as config.json has them (`$NAME` values are not read here).
    pub headers: BTreeMap<String, String>,
    /// The models the message box's picker offers, when the person chose them.
    pub picker: Option<Vec<String>>,
    /// The models its config.json entry lists, as Settings > Providers edits them.
    pub own_models: Vec<OwnModel>,
    /// What its models make and where it runs, for Settings > Providers' filters (see [`catalog::tags`]).
    pub tags: Vec<String>,
    /// How many models its API listed last time it was asked (the cached list), for a listed provider.
    pub model_count: Option<usize>,
}

/// A model the person listed for a provider, with the details Settings > Providers lets them set.
#[derive(Serialize)]
pub struct OwnModel {
    pub id: String,
    pub name: Option<String>,
    pub context_window: Option<u64>,
    /// US dollars per million tokens.
    pub input: Option<f64>,
    pub output: Option<f64>,
    /// What a model that makes media takes in and makes; None for a chat model.
    pub takes: Option<Vec<String>>,
    pub makes: Option<String>,
    /// A media model's price in its own unit.
    pub price: Option<catalog::UnitPrice>,
}

#[derive(Serialize)]
pub struct AccountInfo {
    pub signed_in: bool,
    pub label: Option<String>,
    pub signing_in: bool,
}

#[derive(Serialize)]
pub struct AppInfo {
    pub version: &'static str,
    pub home: String,
    pub settings: DesktopSettings,
    /// Whether settings have been saved or the configuration differs from an untouched installation.
    pub settings_configured: bool,
    /// What a new session would get, after config.json and the app's settings.
    pub effective: Value,
    pub providers: Vec<ProviderInfo>,
    pub plugins: Vec<PluginInfo>,
    /// Status of every key the app knows about: `saved`, `environment` or `missing`.
    pub keys: BTreeMap<String, &'static str>,
    /// Where saved keys and sign-ins are kept, and why they can't be read if they can't.
    pub secrets: leeway_secrets::Status,
    /// The folder the app log's files are in.
    pub logs_dir: String,
    /// The window's own choices an older version kept in desktop.json (see [`DesktopSettings::legacy_ui`]), for the
    /// window to take into its own storage once.
    pub legacy_ui: Option<Value>,
    /// The ChatGPT account, for the `chatgpt` provider.
    pub chatgpt: AccountInfo,
    /// The MCP servers a new session would use, and whether each is signed in.
    pub mcp: Vec<McpServerInfo>,
    /// Whether the sandbox can start here, and the presets' folder lists.
    pub sandbox: SandboxInfo,
}

#[derive(Serialize)]
pub struct SandboxInfo {
    pub status: leeway_sandbox::Status,
    /// config.json has a `sandbox` setting (else the window shows the policy as off and suggests turning it on).
    pub set: bool,
    /// The folder lists of the Workspace and Read-only presets, to start a custom policy from.
    pub workspace: leeway_sandbox::Files,
    pub read_only: leeway_sandbox::Files,
    /// The sites an allowlist starts with.
    pub sites: Vec<String>,
}

#[derive(Serialize)]
pub struct McpServerInfo {
    pub name: String,
    /// Whether the server takes a sign-in (a remote server without credentials of its own).
    pub signs_in: bool,
    pub signed_in: bool,
    /// It has an API key, given instead of a sign-in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub api_key: bool,
    /// A sign-in for this server is waiting in the browser.
    pub signing_in: bool,
    /// How an open session's connection to the server is doing (none when no open session uses it).
    pub connection: Option<leeway_mcp::Health>,
}

#[derive(Serialize, Deserialize)]
pub struct SessionRow {
    pub id: String,
    pub title: Option<String>,
    pub status: String,
    pub turns: u64,
    pub cost: Option<f64>,
    pub cwd: String,
    pub updated: f64,
    /// The project the session belongs to, if any.
    pub project: Option<String>,
    #[serde(default)]
    pub space: Option<String>,
    pub archived: bool,
    pub pinned: bool,
    /// The transcript view chosen for this session, if one was (else the app's default applies).
    pub view: Option<String>,
    /// A turn is running in the session now, in this window's process or another (a background or scheduled run,
    /// the terminal app).
    pub running: bool,
    /// A turn ended since the person last opened the session here (see [`Backend::mark_seen`]).
    pub unseen: bool,
    /// The schedule that started it, for a scheduled run.
    pub schedule: Option<String>,
    /// The session it was forked from, for a fork: the sidebar lists it under that one.
    pub forked_from: Option<String>,
    /// How many threads it started (see [`leeway_core::thread`]). Threads themselves are listed only when asked for.
    pub threads: usize,
    /// A tool call of the session, or of one of its threads, waits for the person's approval.
    pub waiting: bool,
}

/// The session header's threads list (see [`Backend::session_threads`]).
#[derive(Serialize, Deserialize)]
pub struct SessionThreads {
    /// The session that started this one, for a thread.
    pub parent: Option<ForkParent>,
    /// The threads this session started, oldest first.
    pub threads: Vec<leeway_core::thread::Info>,
}

/// Another conversation, read for the side panel without opening it (see [`Backend::read_session`]).
#[derive(Serialize, Deserialize)]
pub struct SessionView {
    pub id: String,
    pub title: Option<String>,
    pub history: Vec<Entry>,
    /// A turn is running.
    pub busy: bool,
    /// A tool call waits for the person's approval, which is answered with the conversation open.
    pub waiting: bool,
    /// What the running turn is doing now, for its activity line.
    #[serde(default)]
    pub doing: Option<leeway_core::session::Doing>,
    /// The session that started it, for a thread.
    pub thread_of: Option<ForkParent>,
    /// Its project, for the message box's computer.
    pub project: Option<String>,
    #[serde(default)]
    pub space: Option<String>,
    pub provider: String,
    pub model: String,
    /// The models its message box's picker offers, its own first.
    pub models: Vec<ModelChoice>,
    /// Its permission mode: `auto`, `bypass` or `ask`.
    pub permission: String,
    /// Its plan, for a thread's goal card.
    pub plan: Option<leeway_core::plan::Plan>,
}

/// Something waiting on the person (see [`Backend::waiting_on_you`]).
#[derive(Serialize)]
pub struct WaitingItem {
    /// `approval` (a tool call waiting for a yes), `question` (a thread whose last reply asks the person something),
    /// `review` (a thread that finished since the person last opened it) or `failed` (a schedule's latest run failed).
    pub kind: &'static str,
    /// The session it waits in; empty for a failed run that never started one.
    pub session: String,
    pub title: Option<String>,
    /// The session that started it, for a thread.
    pub thread_of: Option<ForkParent>,
    /// The schedule, by name, for a scheduled run.
    pub schedule: Option<String>,
    /// The schedule's id, for a scheduled run.
    pub schedule_id: Option<String>,
    /// For an approval, the tool.
    pub tool: String,
    /// For an approval, the call in a few words (its description or command); for a question, the question; for a
    /// review, the start of the reply; for a failed run, why it ended.
    pub what: String,
    pub reason: Option<String>,
    pub since: f64,
}

/// A project as the window lists it: the project, and how many sessions it has.
#[derive(Serialize)]
pub struct ProjectRow {
    #[serde(flatten)]
    pub project: Project,
    /// Sessions in the project that are not archived.
    pub chats: usize,
    pub archived_chats: usize,
    /// When the project or its newest session last changed.
    pub last_active: f64,
    /// The project's folder is on an SSH host that isn't connected: its chats can't be listed or opened now.
    pub offline: bool,
}

/// An independent human-owned Space, with session counts for the roster.
#[derive(Serialize)]
pub struct SpaceRow {
    #[serde(flatten)]
    pub space: leeway_core::space::Space,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_session_id: Option<String>,
    pub chats: usize,
    pub archived_chats: usize,
    pub last_active: f64,
    pub offline: bool,
}

/// A bot as the window lists it: its project's row, its picture and its purpose.
#[derive(Serialize)]
pub struct BotRow {
    #[serde(flatten)]
    pub row: ProjectRow,
    pub picture: Picture,
    pub purpose: String,
    /// The bot's one chat, once made.
    pub chat: Option<String>,
    /// The suggested routines the person dismissed, by the key the window gives each.
    pub dismissed: Vec<String>,
    pub permissions: bot::Permissions,
    /// Paused: its routines don't run.
    pub paused: bool,
    /// The primary bot, the one the person talks to for all of them.
    pub primary: bool,
    /// Its own voice model, as `provider/model`; None: the one in Settings > Voice.
    pub voice_model: Option<String>,
}

/// What deleting several sessions did: the ids deleted, and those that could not be, with why.
#[derive(Serialize, Default, Debug)]
pub struct Deleted {
    pub deleted: Vec<String>,
    pub failed: Vec<(String, String)>,
}

/// A turn's hook stats, for the window.
#[derive(Serialize, Deserialize)]
pub struct HookStatsReply {
    /// Whether stats were kept for the reply (sessions from before they were kept have none).
    pub found: bool,
    /// When they were recorded (Unix seconds).
    pub recorded: Option<f64>,
    pub rows: Vec<HookStat>,
    /// Each hook command that ran in the turn, with how it ended and what it decided.
    #[serde(default)]
    pub runs: Vec<leeway_core::hooks::HandlerRun>,
}

/// A bookmark as the window lists it: the bookmark, and its session's title and project if the session is there.
#[derive(Serialize)]
pub struct BookmarkRow {
    #[serde(flatten)]
    pub bookmark: Bookmark,
    pub exists: bool,
    pub title: Option<String>,
    pub project: Option<String>,
    #[serde(default)]
    pub space: Option<String>,
    /// For a chat kept on an SSH host that isn't connected: the host, whose chat shows once it connects.
    pub waiting_for: Option<String>,
}

/// Which sessions to list.
#[derive(Debug, Default, Deserialize)]
pub struct SessionQuery {
    /// Sessions started in this folder.
    pub workdir: Option<String>,
    /// Sessions in this project.
    pub project: Option<String>,
    #[serde(default)]
    pub space: Option<String>,
    /// Include archived sessions (each row says whether it is).
    #[serde(default)]
    pub include_archived: bool,
    /// Include threads (sessions another session started), which the sidebar shows under their session instead.
    #[serde(default)]
    pub include_threads: bool,
    pub limit: Option<usize>,
}

#[derive(Serialize, Deserialize)]
pub struct Opened {
    pub worker: u64,
    pub session_id: Option<String>,
    pub title: Option<String>,
    pub workdir: String,
    pub provider: String,
    pub model: String,
    pub history: Vec<Entry>,
    pub meter: String,
    pub transcript: Option<String>,
    pub project: Option<String>,
    #[serde(default)]
    pub space: Option<String>,
    /// Where the title came from: `task` (the first line, until the model names it), `model` or `person`.
    pub title_by: TitleSource,
    pub pinned: bool,
    pub archived: bool,
    /// The transcript view chosen for this session, if one was.
    pub view: Option<String>,
    /// The workbenches the session uses, by name.
    pub workbenches: Vec<String>,
    /// The models the message box's picker offers, the session's own first.
    pub models: Vec<ModelChoice>,
    /// The project's source folders the session was given, besides its working folder.
    pub source_dirs: Vec<String>,
    /// The session's permission mode, `auto`, `bypass` or `ask` (the message box's permission picker).
    pub permission: String,
    /// True when this chat follows a session or Bot policy rather than the global desktop default.
    #[serde(default)]
    pub permission_own: bool,
    /// The session it was forked from, for a fork.
    pub forked_from: Option<ForkParent>,
    /// The session that started it, for a thread (see [`leeway_core::thread`]).
    pub thread_of: Option<ForkParent>,
    /// A turn is running: the session was still at work in the background when it was opened.
    pub busy: bool,
    /// The tool call waiting for the person's approval, as an `approval` event, when one waits.
    pub asking: Option<Value>,
    /// What the running turn is doing now, for its activity line, when it was still at work when opened.
    #[serde(default)]
    pub doing: Option<leeway_core::session::Doing>,
    /// The session's plan, when it keeps one (see [`leeway_core::plan`]); later changes arrive as `plan` events.
    pub plan: Option<leeway_core::plan::Plan>,
    /// The branch of the session's own git worktree, when it works in one (see [`crate::worktrees`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

/// The session a fork was made from, as its header names it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForkParent {
    pub id: String,
    pub title: Option<String>,
    /// False once that session was deleted.
    pub exists: bool,
}

impl ForkParent {
    fn of(id: Option<&str>) -> Option<ForkParent> {
        let id = id?;
        let meta = Session::find_exact(&Session::root(), id).and_then(|s| s.load_meta().ok());
        Some(ForkParent { id: id.to_string(), exists: meta.is_some(), title: meta.and_then(|m| m.title) })
    }
}

/// A model the message box's picker offers: `provider/model`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelChoice {
    pub value: String,
    pub provider: String,
    pub model: String,
    /// The model's display name, where the provider or the person gave one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The current session's model is kept visible even if it is no longer in the configured picker.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unlisted: bool,
}

impl ModelChoice {
    pub fn new(provider: &str, model: &str) -> ModelChoice {
        ModelChoice { value: format!("{provider}/{model}"), provider: provider.into(), model: model.into(), name: None, unlisted: false }
    }
}

/// Numbers the keys `test_provider` holds in memory for a moment.
static TEST_KEYS: AtomicU64 = AtomicU64::new(0);

/// The APIs a provider added in Settings > Providers can speak.
pub const ENDPOINT_KINDS: [&str; 3] = ["openai-chat", "openai-responses", "anthropic"];

/// A provider name: lowercase letters, digits, `-`, `_` and `.`, starting with a letter or digit.
fn valid_provider_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
}

/// `my-gateway` -> `MY_GATEWAY`, for key variable names.
fn env_part(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect()
}

/// Set the fields of `patch` on a config.json provider entry: a null or empty value removes the field.
fn patch_entry(entry: &mut serde_json::Map<String, Value>, patch: &serde_json::Map<String, Value>) {
    for (k, v) in patch {
        let empty = match v {
            Value::Null => true,
            Value::String(s) => s.trim().is_empty(),
            Value::Object(o) => o.is_empty() && k == "headers",
            _ => false,
        };
        if empty {
            entry.remove(k);
        } else {
            entry.insert(
                k.clone(),
                match v {
                    Value::String(s) => Value::String(s.trim().to_string()),
                    _ => v.clone(),
                },
            );
        }
    }
}

/// `~/.leeway/config.json` as JSON, or an empty object.
fn read_home_config() -> Res<serde_json::Map<String, Value>> {
    let path = home().join("config.json");
    match std::fs::read_to_string(&path) {
        Ok(t) if !t.trim().is_empty() => {
            match serde_json::from_str(&t).map_err(|e| format!("{}: {e}", path.display()))? {
                Value::Object(o) => Ok(o),
                _ => Err(format!("{} is not a JSON object", path.display())),
            }
        }
        _ => Ok(serde_json::Map::new()),
    }
}

/// Studio's own media providers, from before Settings > Providers held media models, move into config.json's
/// `providers` (see [`leeway_workbench_studio::media::move_providers`]).
#[cfg(feature = "studio")]
fn move_studio_providers() {
    let Ok(mut c) = read_home_config() else { return };
    if leeway_workbench_studio::media::move_providers(&mut c) {
        if let Err(e) = write_home_config(&c) {
            eprintln!("leeway: couldn't move Studio's media providers into config.json: {e}");
        }
    }
}

fn write_home_config(c: &serde_json::Map<String, Value>) -> Res<()> {
    let path = home().join("config.json");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    let text = serde_json::to_string_pretty(&Value::Object(c.clone())).map_err(err)?;
    std::fs::write(&path, text + "\n").map_err(err)
}

/// Settings > Providers: a provider to add or change. `entry` holds the config.json fields to set (`type`, `label`,
/// `api_base`, `api_key_env`, `api_key_command`, `headers`, `list_models`, `models`, `picker`, `default_model`); a null
/// or empty value removes one. `key` is saved in the app as the provider's key; `secret_headers` are header values kept
/// in the app's key store, with config.json naming them as `$NAME`.
#[derive(Deserialize, Default)]
pub struct ProviderEdit {
    pub name: String,
    /// The provider's name before a rename.
    #[serde(default)]
    pub original: Option<String>,
    #[serde(default)]
    pub entry: serde_json::Map<String, Value>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub secret_headers: BTreeMap<String, String>,
}

/// The review threads of a repository, as `review_threads` lists them.
#[derive(Serialize)]
pub struct ReviewList {
    /// The repository's root folder.
    pub repo: String,
    pub threads: Vec<PlacedThread>,
}

/// A review thread and where it sits in the diff the window shows.
#[derive(Serialize)]
pub struct PlacedThread {
    pub thread: Thread,
    pub place: Place,
}

/// `review_threads`' arguments.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ReviewQuery {
    #[serde(default)]
    pub workdir: Option<String>,
    #[serde(default)]
    pub diff: Option<DiffRef>,
    #[serde(default)]
    pub include_resolved: bool,
}

/// `review_reply`, `review_edit` and `review_delete`'s arguments.
#[derive(Clone, Debug, Deserialize)]
pub struct ReviewComment {
    #[serde(default)]
    pub workdir: Option<String>,
    pub thread: String,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub body: String,
}

/// How long a walk of a folder serves the message box's @ menu before the folder is walked again.
const WALK_FRESH: std::time::Duration = std::time::Duration::from_secs(15);

pub struct Backend {
    /// The open session, and those running in the background (see [`crate::pool`]).
    pool: Arc<Pool>,
    approve: Arc<std::sync::atomic::AtomicU8>,
    suggest: Arc<AtomicBool>,
    titles: Arc<AtomicBool>,
    keys: Arc<Mutex<KeyStore>>,
    signing_in: Arc<AtomicBool>,
    /// The MCP server whose sign-in is waiting in the browser.
    mcp_signing_in: Arc<Mutex<Option<String>>>,
    registry: BaseRegistry,
    plugins: Vec<PluginInfo>,
    sink: Sink,
    /// Held while `projects.json` is read, changed and written.
    projects: Mutex<()>,
    /// Held while spaces.json is read, changed and written.
    spaces: Mutex<()>,
    /// Held while `bookmarks.json` is read, changed and written.
    bookmarks: Mutex<()>,
    /// The window's terminals (see [`crate::terminals`]).
    terminals: crate::terminals::Terminals,
    /// The window's terminals that run on SSH hosts (see [`crate::terminals::HostTerms`]).
    host_terms: Arc<crate::terminals::HostTerms>,
    /// Where the window's terminals on this computer run when they outlive the app (the desktop app, see
    /// [`Backend::keep_terminals`]); unset, they run here and end with it.
    keeper: std::sync::OnceLock<crate::keeper::Keeper>,
    /// The last walk of each folder (by its label) for the @ menu, so typing after @ doesn't walk a big repo on
    /// every key: when it was made and the files found.
    walks: Mutex<HashMap<String, (std::time::Instant, Vec<String>)>>,
    /// Pictures and videos lately read from another computer for a preview (see [`crate::media::serve_file`]).
    media: crate::media::Cache,
    /// What starts scheduled sessions in this program, once [`Backend::start_scheduler`] ran.
    scheduler: std::sync::OnceLock<Arc<Scheduler>>,
    /// SSH hosts and their relays (see [`crate::remote`]); nothing connects until [`Backend::start_hosts`].
    hosts: crate::remote::Hosts,
    /// Sessions that run on SSH hosts (see [`crate::onhost`]).
    on_host: Arc<crate::onhost::OnHost>,
    /// The record of turns to carry on once the app's settings come (see [`Backend::carry_on_after_settings`]).
    carry_on: Mutex<Vec<PathBuf>>,
    /// The app's settings and keys came, so turns to carry on needn't wait for them.
    settings_seen: std::sync::atomic::AtomicBool,
    /// The turns handed to the program that takes over (see [`Backend::hand_over`]), still kept in the record.
    handed: Mutex<Vec<(String, leeway_core::permission::Mode)>>,
    /// The record [`Backend::record_turns`] keeps, while it keeps one.
    turns_file: Mutex<Option<PathBuf>>,
    /// Voice mode's conversation, while one runs (see [`voice`]).
    #[cfg_attr(not(feature = "voice"), allow(dead_code))]
    voice: Mutex<Option<voice::VoiceRun>>,
}

/// How `provider` signs in, from its registry entry (see [`ProviderInfo::auth`]).
/// Whether `provider` was set up in Leeway itself: its own key saved in Leeway's key store, or, for a plan, signed in.
/// The bare Chat Completions provider shares OpenAI's key, so that key adds only OpenAI.
/// Encrypt the credentials files an older version left in the clear. Where there's no place for the key yet (no
/// keychain, nothing picked), they stay as they are and are still read, and Settings asks where to keep them.
pub fn migrate_secrets() {
    match leeway_secrets::Vault::here().migrate() {
        Ok(moved) if !moved.is_empty() => {
            let names: Vec<String> = moved.iter().map(|p| p.display().to_string()).collect();
            tracing::info!(target: "secrets", "encrypted the saved keys and sign-ins in {}", names.join(", "));
        }
        Ok(_) => {}
        Err(e) => tracing::warn!(target: "secrets", "saved keys are still unencrypted: {e}"),
    }
}

fn set_up_here(probe: &Registry, keys: &KeyStore, provider: &str, signed_in: bool) -> bool {
    if auth_of(probe, provider) == "account" {
        return signed_in;
    }
    provider != "openai-chat" && probe.provider_meta(provider).and_then(|m| m.key_env).is_some_and(|env| keys.has(&env))
}

fn auth_of(probe: &Registry, provider: &str) -> String {
    match probe.provider_meta(provider) {
        Some(m) if !m.auth.is_empty() => m.auth,
        _ => match provider {
            "chatgpt" => "account".into(),
            "bedrock" | "vertex" | "azure-openai" => "cloud".into(),
            _ => "key".into(),
        },
    }
}

/// The variable `provider` reads its key from: `api_key_env` when the person set one, else the provider's own.
fn provider_key_env(probe: &Registry, provider: &str, api_key_env: Option<&str>) -> String {
    let own = probe.provider_meta(provider).and_then(|m| m.key_env);
    settings::key_env_or(provider, api_key_env, own.as_deref())
}

/// The MCP servers in `mcp_servers`, the project's, and in the plugin folders that `config` turns on.
fn mcp_servers(config: &Config, cwd: &Path) -> serde_json::Map<String, Value> {
    mcp_sources(config, cwd).into_iter().map(|(k, v, _)| (k, v)).collect()
}

/// [`mcp_servers`], each with where it comes from: `project`, `config` (config.json), `plugin:ID` or
/// `workbench:NAME`. The first of a name wins, in that order.
fn mcp_sources(config: &Config, cwd: &Path) -> Vec<(String, Value, String)> {
    let mut out: Vec<(String, Value, String)> = vec![];
    let mut add = |k: String, v: Value, from: String| {
        if !out.iter().any(|(n, ..)| n == &k) {
            out.push((k, v, from));
        }
    };
    for (k, v) in &config.project_mcp_servers {
        add(k.clone(), v.clone(), "project".into());
    }
    for (k, v) in &config.mcp_servers {
        add(k.clone(), v.clone(), "config".into());
    }
    for name in &config.plugins {
        if let Some(Ok(p)) = DirPlugin::find(name, cwd, config.load_project_files) {
            for (k, v) in p.mcp_servers() {
                add(k, v, format!("plugin:{name}"));
            }
        }
    }
    for w in session_workbenches(config) {
        let name = w.name().to_string();
        for (k, v) in w.mcp_servers() {
            add(k, v, format!("workbench:{name}"));
        }
    }
    for p in market_plugins(config) {
        for (k, v) in p.mcp_servers(cwd) {
            add(k, v, format!("plugin:{}", p.id));
        }
    }
    out
}

/// The plugins installed from marketplaces (or folders) that `config` gets: those on for every session, and its
/// project's (`leeway plugin install`, Settings > Plugins, a project's settings).
/// One that no longer reads is left out, with a line on stderr, so the session still opens.
pub fn market_plugins(config: &Config) -> Vec<leeway_market::MarketPlugin> {
    let mut out = vec![];
    let store = leeway_market::Store::default();
    let selected = if let Some(id) = config.space.as_deref() {
        let Some(root) = leeway_core::space::Spaces::load(&leeway_core::space::default_path()).ok()
            .and_then(|spaces| spaces.get(id).filter(|s| s.workdir.is_local()).and_then(|s| s.data_dir()))
        else { return Vec::new(); };
        store.for_space(&config.project_plugins, &root)
    } else {
        store.for_session(&config.project_plugins)
    };
    for p in selected {
        match p {
            Ok(p) => out.push(p),
            Err(e) => tracing::warn!(target: "backend", "{e}; the session goes on without it"),
        }
    }
    out
}

/// The installed workbenches a session with `config` uses. One that was removed, or no longer reads, is left out
/// (with a line on stderr), so the session still opens.
pub fn session_workbenches(config: &Config) -> Vec<Installed> {
    catalog().session(config)
}

fn mcp_info(servers: &serde_json::Map<String, Value>, signing_in: Option<&str>) -> Vec<McpServerInfo> {
    let store = leeway_mcp::auth::Store::load(&leeway_mcp::auth_path()).unwrap_or_default();
    let health = leeway_mcp::link::health();
    servers
        .iter()
        .filter(|(_, v)| v.get("enabled") != Some(&Value::Bool(false)))
        .map(|(name, entry)| {
            let target = leeway_mcp::auth::sign_in_target(name, entry).ok();
            McpServerInfo {
                name: name.clone(),
                signs_in: target.is_some(),
                signed_in: target.as_ref().is_some_and(|(u, _)| store.signed_in(u)),
                api_key: target.as_ref().is_some_and(|(u, _)| store.key(u).is_some()),
                signing_in: signing_in == Some(name.as_str()),
                connection: health.iter().find(|h| &h.server == name).cloned(),
            }
        })
        .collect()
}

fn account_info(signing_in: bool) -> AccountInfo {
    let store = chatgpt::Store::load(&chatgpt::default_path()).unwrap_or_default();
    let active = store.active().filter(|a| a.signed_in());
    AccountInfo { signed_in: active.is_some(), label: active.map(|a| a.label().to_string()), signing_in }
}

/// Settings for a new session: the person's config.json, then the app's settings. Picking a provider without a
/// model picks that provider's default model, as the CLI does. Scheduled runs start from these too.
pub fn session_config(registry: &BaseRegistry, s: &DesktopSettings, workdir: &Path) -> anyhow::Result<Config> {
    session_config_scoped(registry, s, workdir, None)
}

pub(crate) fn session_config_scoped(registry: &BaseRegistry, s: &DesktopSettings, workdir: &Path, space: Option<&leeway_core::space::Space>) -> anyhow::Result<Config> {
    let home_layer = Config::read_layer(&home().join("config.json"))?;
    let mut cfg = Config::layered(&[home_layer.clone(), s.layer()])?;
    let mut plugins = cfg.plugins.clone();
    plugins.extend(s.plugins.iter().cloned());
    plugins.sort();
    plugins.dedup();
    cfg.plugins = plugins;
    // Where git_create_worktree makes worktrees: Settings > Session > Worktrees folder (an SSH host's own there).
    cfg.worktrees_folder = s.session.worktrees.clone();
    // Apply the explicit Space policy before *any* registry/provider probe.
    if let Some(space) = space {
        apply_new_space_context(&mut cfg, space)?;
        // This is a new session or a probe, not a resumed tracked checkout. Neither machine-wide
        // configuration nor a previous chat may override this selected working directory.
        cfg.workdir = Some(workdir.to_path_buf());
        cfg.worktree = None;
    }
    let picked = s.provider.is_some() || home_layer.get("provider").is_some();
    if !picked {
        // Nobody picked a provider: Leeway's own default stands only when it can be used. Otherwise new sessions
        // start with a provider the person added, so Settings never offers one they don't have.
        let probe = registry(&cfg, workdir, Use::Probe)?;
        let entries = catalog::provider_entries(&cfg);
        let added = |n: &str| {
            entries.iter().any(|e| e.name == n)
                && cfg.providers.get(n).and_then(|v| v.get("hidden")).and_then(Value::as_bool) != Some(true)
        };
        let key_env = probe.provider_meta(&cfg.provider).and_then(|m| m.key_env);
        let ready = added(&cfg.provider) || key_env.is_some_and(|k| leeway_providers::http::api_key(&k).is_some());
        if !ready {
            // A provider that makes media only has no chat models to start with.
            let chats = |n: &str| probe.provider_meta(n).is_some_and(|m| !m.media_only);
            let mut names: Vec<&str> =
                entries.iter().map(|e| e.name.as_str()).filter(|n| added(n) && chats(n)).collect();
            names.sort();
            if let Some(n) = names.first() {
                cfg.select_provider(n);
                cfg.model = first_model(&probe, &entries, n).unwrap_or_default();
            }
        }
    } else if s.provider.is_some() && s.model.is_none() {
        let probe = registry(&cfg, workdir, Use::Probe)?;
        if let Some(m) = first_model(&probe, &catalog::provider_entries(&cfg), &cfg.provider) {
            if home_layer.get("provider") != Some(&Value::String(cfg.provider.clone()))
                || home_layer.get("model").is_none()
            {
                cfg.model = m;
            }
        }
    }
    Ok(cfg)
}

/// Resolve the project portion of a **new** session's configuration, independently of its model policy.
/// Shared by scheduled/automated sessions and the app's new chats and project inspection. For an existing
/// session the saved sources/workbench must stay as they were; resume and MCP-specific inspection don't use this.
pub(crate) fn apply_new_project_context(config: &mut Config, project: Option<&Project>) {
    if let Some(p) = project {
        config.source_dirs = p.source_dirs();
        p.apply(config);
    }
    catalog().settle(config, project.and_then(|p| p.workbench.as_deref()));
}

pub(crate) fn apply_new_space_context(config: &mut Config, space: &leeway_core::space::Space) -> anyhow::Result<()> {
    space.apply(config)?;
    config.source_dirs = space.source_dirs();
    catalog().settle(config, space.workbench.as_deref());
    Ok(())
}

/// The model a provider starts with when none is named: its own default, else the first one ticked for the picker.
fn first_model(probe: &Registry, entries: &[catalog::ProviderEntry], provider: &str) -> Option<String> {
    probe.provider_factory(provider).and_then(|f| f.default_model().map(str::to_string)).or_else(|| {
        entries.iter().find(|e| e.name == provider).and_then(|e| e.picker.as_ref()).and_then(|p| p.first().cloned())
    })
}

/// Open `url` in the person's browser. Returns whether a browser was started.
pub fn open_url(url: &str) -> bool {
    let tried = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).status()
    } else if cfg!(windows) {
        std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).status()
    } else {
        std::process::Command::new("xdg-open").arg(url).status()
    };
    tried.map(|s| s.success()).unwrap_or(false)
}

/// `browse_folder`'s arguments: the folder (empty for the home folder), on which computer, and a folder to make in it.
#[derive(Deserialize)]
pub struct Browse {
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub name: Option<String>,
}

impl Backend {
    /// A backend whose sessions use `registry`, offering `plugins` in the Settings panel. API keys saved in the app
    /// are handed to the providers now.
    pub fn new(registry: BaseRegistry, plugins: Vec<PluginInfo>, sink: Sink) -> Backend {
        migrate_secrets();
        #[cfg(feature = "studio")]
        move_studio_providers();
        let keys = KeyStore::load(&home());
        keys.apply();
        let settings = DesktopSettings::load(&home()).normalized();
        let approve = Arc::new(std::sync::atomic::AtomicU8::new(settings.permission_mode().as_u8()));
        let suggest = Arc::new(AtomicBool::new(settings.session.suggestions));
        let titles = Arc::new(AtomicBool::new(settings.session.titles));
        let backend = Backend {
            pool: Pool::new(registry.clone(), sink.clone(), approve.clone(), suggest.clone(), titles.clone()),
            approve,
            suggest,
            titles,
            keys: Arc::new(Mutex::new(keys)),
            signing_in: Arc::new(AtomicBool::new(false)),
            mcp_signing_in: Arc::new(Mutex::new(None)),
            registry,
            plugins,
            projects: Mutex::new(()),
            spaces: Mutex::new(()),
            bookmarks: Mutex::new(()),
            terminals: crate::terminals::Terminals::new(sink.clone()),
            host_terms: Arc::default(),
            keeper: std::sync::OnceLock::new(),
            walks: Mutex::new(HashMap::new()),
            media: Default::default(),
            scheduler: std::sync::OnceLock::new(),
            hosts: crate::remote::Hosts::new(sink.clone()),
            on_host: Arc::new(crate::onhost::OnHost::kept(home().join("host-sessions"))),
            voice: Mutex::new(None),
            carry_on: Mutex::new(Vec::new()),
            settings_seen: std::sync::atomic::AtomicBool::new(false),
            handed: Mutex::new(Vec::new()),
            turns_file: Mutex::new(None),
            sink,
        };
        // A host's session events reach the window with the host's worker and project ids made the window's.
        {
            let (on_host, sink, terms) = (backend.on_host.clone(), backend.sink.clone(), backend.host_terms.clone());
            backend.hosts.on_event(move |key, mut ev| {
                let kind = ev.get("kind").and_then(Value::as_str).unwrap_or_default();
                // The host connected. Unless it is the same daemon and it sent every event the window missed, the
                // window lists the host's terminals again and refills them; a daemon that started again has none of
                // the terminals the window knew. When it is the same daemon but events were lost, the window also
                // reads the open session again, when it is that host's.
                if kind == "reattached" {
                    let same = ev["same"].as_bool().unwrap_or(false);
                    let replayed = ev["replayed"].as_bool().unwrap_or(false);
                    if !same {
                        terms.keep_only(key, &[]);
                    }
                    if !(same && replayed) {
                        sink(json!({"kind": "terminals_reload"}));
                    }
                    if same && !replayed && on_host.open_anywhere(key) {
                        sink(json!({"kind": "reload_session"}));
                    }
                    return;
                }
                // A bot on the host wrote to its outbox: the post office takes it (see crate::bot_post).
                if kind == "bot_mail" {
                    crate::bot_post::poke();
                    return;
                }
                if kind == "terminal_output" || kind == "terminal_exit" {
                    if let Some(ev) = terms.localize(key, ev) {
                        sink(ev);
                    }
                    return;
                }
                if ev.get("worker").is_some() || ev.get("kind").and_then(Value::as_str) == Some("threads") {
                    on_host.localize(key, &mut ev);
                    sink(ev);
                }
            });
        }
        // A letter for a bot on another computer was written: the app's post office takes it now; on a host, the
        // app hears of it (see crate::bot_post).
        {
            let sink = backend.sink.clone();
            leeway_core::bot_mail::on_posted(move || match crate::bot_post::running() {
                Some(_) => crate::bot_post::poke(),
                None => sink(json!({"kind": "bot_mail"})),
            });
        }
        // Keys that providers' commands print reach connected hosts again once the commands run anew.
        on_host::refresh_host_keys(backend.hosts.clone(), backend.keys.clone());
        let _ = backend.archive_inactive(settings.session.archive_after_days);
        // Each change of an MCP server's connection (lost, reconnecting, back, given up) reaches the window.
        let health_sink = backend.sink.clone();
        leeway_mcp::link::on_health(move |h| {
            let mut v = serde_json::to_value(h).unwrap_or(Value::Null);
            if let Some(o) = v.as_object_mut() {
                o.insert("kind".into(), "mcp_health".into());
            }
            health_sink(v);
        });
        backend
    }

    /// Settings for a new session (see [`session_config`]).
    fn new_config(&self, s: &DesktopSettings, workdir: &Path) -> anyhow::Result<Config> {
        session_config(&self.registry, s, workdir)
    }

    /// New interactive chats and the project page use the same context and model-selection policy.
    /// A project's chosen provider is probed only after that context has been applied; if unavailable,
    /// the settings' model remains. Automated execution has its own explicit-override policy (scheduler).
    fn new_project_config(&self, s: &DesktopSettings, dir: &Path, project: Option<&Project>) -> anyhow::Result<Config> {
        let mut config = self.new_config(s, dir)?;
        apply_new_project_context(&mut config, project);
        if let Some(m) = project.and_then(|p| p.model.as_deref()) {
            self.use_project_model(&mut config, dir, m);
        }
        Ok(config)
    }

    /// New sessions in a Space use the selected machine and its own resource policy.
    /// An explicit model override must not silently fall back.
    fn new_space_config(&self, settings: &DesktopSettings, dir: &Path, space: &leeway_core::space::Space) -> anyhow::Result<Config> {
        let mut config = session_config_scoped(&self.registry, settings, dir, Some(space))?;
        if let Some(value) = space.model.as_deref() {
            let (provider, model) = value.split_once('/').map(|(p,m)| (p.trim(),m.trim()))
                .filter(|(p,m)| !p.is_empty() && !m.is_empty())
                .ok_or_else(|| anyhow::anyhow!("Invalid Space model override. Choose a provider/model in Space Settings."))?;
            let probe = (self.registry)(&config, dir, Use::Probe)?;
            let hidden = config.providers.get(provider).and_then(|v| v.get("hidden")).and_then(Value::as_bool) == Some(true);
            anyhow::ensure!(!hidden && !probe.provider_meta(provider).is_none_or(|m| m.media_only) && !leeway_voice::is_speech_model(model),
                "Space model {value:?} is not available for chat on the selected machine. Choose another model in Space Settings.");
            config.select_provider(provider);
            config.model = model.into();
        }
        Ok(config)
    }

    pub fn app_info(&self) -> Res<AppInfo> {
        let mut s = DesktopSettings::load(&home()).with_spend(&SpendBook::default_book());
        let home_config = read_home_config().unwrap_or_default();
        let sandbox_set = home_config.contains_key("sandbox");
        s.sandbox = home_config.get("sandbox").map(|v| serde_json::from_value(v.clone()).unwrap_or_default());
        let legacy_ui = s.legacy_ui.clone();
        // Even saved default-valued preferences count: a browser connecting to a configured backend is
        // not a first-run installation. Config and spend limits can be saved independently of desktop.json.
        let settings_configured = DesktopSettings::path(&home()).exists()
            || !home_config.is_empty()
            || SpendBook::default_book().limits_path().exists()
            || s != DesktopSettings::default();
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        let keys = self.keys.lock().map_err(err)?;
        let entries = catalog::provider_entries(&cfg);
        let signed_in = account_info(false).signed_in;
        let providers: Vec<ProviderInfo> = probe
            .provider_names()
            .into_iter()
            .map(|name| {
                let key_env = provider_key_env(
                    &probe,
                    &name,
                    if name == cfg.provider { cfg.api_key_env.as_deref() } else { None },
                );
                let meta = probe.provider_meta(&name).unwrap_or_default();
                let entry = entries.iter().find(|e| e.name == name);
                let hidden =
                    cfg.providers.get(&name).and_then(|v| v.get("hidden")).and_then(Value::as_bool) == Some(true);
                let added = entry.is_some() && !hidden;
                // Listed once the person set it up in Leeway: settings of its own, a key saved here or a sign-in.
                // A key in the environment or cloud credentials alone don't add a provider.
                let listed = !hidden && (added || set_up_here(&probe, &keys, &name, signed_in));
                let discover = meta.lists_models && entry.and_then(|e| e.list_models) != Some(false);
                let api_base = if name == cfg.provider {
                    cfg.api_base.clone().or(meta.api_base.clone())
                } else {
                    meta.api_base.clone()
                };
                let auth = auth_of(&probe, &name);
                let mut known = meta.known.clone();
                if let Some((listed_models, _)) = catalog::read_cache(&name) {
                    known.extend(listed_models);
                }
                if let Some(e) = entry {
                    known.extend(e.models.iter().map(|m| catalog::ModelInfo {
                        id: m.id.clone(),
                        input: m.input.clone(),
                        output: m.output.clone(),
                        ..Default::default()
                    }));
                }
                let tags = catalog::tags(meta.media_only, &known, api_base.as_deref(), &auth);
                ProviderInfo {
                    tags,
                    // The chat models, or a media service's models.
                    model_count: if listed && discover {
                        catalog::read_cache(&name)
                            .map(|(l, _)| l.iter().filter(|m| meta.media_only || m.is_chat()).count())
                    } else {
                        None
                    },
                    kind: if meta.kind.is_empty() { name.clone() } else { meta.kind.clone() },
                    added,
                    listed,
                    discover,
                    headers: entry.map(|e| e.headers.clone()).unwrap_or_default(),
                    models_url: entry.and_then(|e| e.models_url.clone()),
                    key_command: entry.and_then(|e| e.api_key_command.clone()),
                    picker: entry.and_then(|e| e.picker.clone()),
                    own_models: entry
                        .map(|e| {
                            let per_m = |x: f64| (x * 1e6 * 10_000.0).round() / 10_000.0;
                            e.models
                                .iter()
                                .map(|m| OwnModel {
                                    id: m.id.clone(),
                                    name: m.name.clone(),
                                    context_window: m.context_window,
                                    input: m.pricing.as_ref().map(|p| per_m(p.input)),
                                    output: m.pricing.as_ref().map(|p| per_m(p.output)),
                                    takes: m.input.clone(),
                                    makes: m.output.clone(),
                                    price: m.price.clone(),
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                    label: if meta.label.is_empty() { name.clone() } else { meta.label },
                    default_model: probe.provider_factory(&name).and_then(|f| f.default_model().map(str::to_string)),
                    auth,
                    key: settings::key_status(&keys, &key_env),
                    key_env,
                    api_base,
                    lists_models: meta.lists_models,
                    custom: meta.custom,
                    media_only: meta.media_only,
                    note: meta.note,
                    name,
                }
            })
            .collect();
        let mut key_status = BTreeMap::new();
        for p in providers.iter().filter(|p| p.auth != "account") {
            key_status.insert(p.key_env.clone(), p.key);
        }
        for n in keys.names() {
            key_status.insert(n.clone(), "saved");
        }
        Ok(AppInfo {
            version: leeway_core::VERSION,
            home: home().display().to_string(),
            effective: serde_json::to_value(&cfg).map_err(err)?,
            settings: s,
            settings_configured,
            providers,
            plugins: {
                let mut all = self.plugins.clone();
                for p in DirPlugin::list(&cwd, cfg.load_project_files).into_iter().flatten() {
                    if !all.iter().any(|x| x.name == p.name) {
                        all.push(PluginInfo {
                            name: p.name,
                            description: format!("{} (folder plugin)", p.description),
                        });
                    }
                }
                all
            },
            keys: key_status,
            secrets: {
                let mut st = leeway_secrets::Vault::here().status();
                if st.problem.is_none() {
                    st.problem = keys.problem.clone();
                }
                st
            },
            logs_dir: leeway_log::dir().display().to_string(),
            legacy_ui,
            chatgpt: account_info(self.signing_in.load(Ordering::SeqCst)),
            mcp: mcp_info(&mcp_servers(&cfg, &cwd), self.mcp_signing_in.lock().map_err(err)?.as_deref()),
            sandbox: SandboxInfo {
                status: leeway_sandbox::status(),
                set: sandbox_set,
                workspace: leeway_sandbox::Files::workspace(),
                read_only: leeway_sandbox::Files::read_only(),
                sites: leeway_sandbox::DEFAULT_SITES.iter().map(|s| s.to_string()).collect(),
            },
        })
    }

    /// Save the Settings panel. `keys` maps a key's variable name to a new key; an empty value removes the saved key.
    /// Keep the key to saved keys and sign-ins somewhere else: `keychain` or `file` (a passphrase can only be typed
    /// in a terminal, `leeway secrets use passphrase`). Every saved key is written again with the new key.
    pub fn use_key_store(&self, mode: &str) -> Res<AppInfo> {
        let mode = match leeway_secrets::Mode::parse(mode) {
            Some(m @ (leeway_secrets::Mode::Keychain | leeway_secrets::Mode::File)) => m,
            _ => return Err(err(format!("can't keep keys in {mode:?} from the app"))),
        };
        leeway_secrets::Vault::here().use_mode(mode, None).map_err(err)?;
        let keys = KeyStore::load(&home());
        keys.apply();
        *self.keys.lock().map_err(err)? = keys;
        self.app_info()
    }

    pub fn save_settings(&self, settings: DesktopSettings, keys: BTreeMap<String, String>) -> Res<AppInfo> {
        let mut s = settings.normalized();
        let previous = DesktopSettings::load(&home());
        s.permission_revision = if s.permission_mode() != previous.permission_mode() {
            Some(leeway_core::util::new_session_id())
        } else {
            previous.permission_revision
        };
        if s.last_workdir.is_none() {
            s.last_workdir = previous.last_workdir;
        }
        if let Some(p) = &s.provider {
            // Check the provider and plugins before saving, so a typo does not break the next session. The check
            // reads config.json too, the way a session does, since the providers the person added are kept there.
            let probe_cfg = session_config(&self.registry, &s, Path::new(".")).map_err(err)?;
            let probe = (self.registry)(&probe_cfg, Path::new("."), Use::Probe).map_err(err)?;
            if probe.provider_factory(p).is_none() {
                return Err(format!("unknown provider {p:?}"));
            }
        }
        for name in keys.keys() {
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(format!("{name:?} is not an environment variable name"));
            }
        }
        // The limits go to the spend book, where every session and scheduled run reads them; the old "Stop at
        // cost" has moved there.
        SpendBook::default_book().save_limits(&s.spend).map_err(err)?;
        s.max_cost_usd = None;
        // The sandbox goes to config.json, where sessions, scheduled runs and the CLI read it before each command.
        if let Some(policy) = s.sandbox.take() {
            let mut c = read_home_config()?;
            let v = serde_json::to_value(&policy).map_err(err)?;
            if c.get("sandbox") != Some(&v) {
                c.insert("sandbox".into(), v);
                write_home_config(&c)?;
            }
        }
        let previous_notifications = DesktopSettings::load(&home()).notifications.normalized();
        if previous_notifications != s.notifications {
            // Serialize preference changes with notification intake and delivery.
            // Cancel pending items under both old and new mute choices so a quick
            // Off→On change never replays a muted backlog.
            crate::notifications::Store::update(&crate::notifications::default_path(), |store| {
                store.suppress_muted(&previous_notifications);
                store.suppress_muted(&s.notifications);
                s.save(&home())?;
                Ok(())
            })
            .map_err(err)?;
        } else {
            s.save(&home()).map_err(err)?;
        }
        leeway_log::set_keep_days(s.logs.keep_days);
        s.logs.apply_traces();
        self.approve.store(s.permission_mode().as_u8(), Ordering::SeqCst);
        self.pool.permissions_changed();
        self.suggest.store(s.session.suggestions, Ordering::SeqCst);
        self.titles.store(s.session.titles, Ordering::SeqCst);
        self.archive_inactive(s.session.archive_after_days)?;
        if !keys.is_empty() {
            let mut ks = self.keys.lock().map_err(err)?;
            for (name, key) in &keys {
                ks.set(name, key);
                let key = key.trim();
                leeway_providers::http::set_api_key(name, (!key.is_empty()).then(|| key.to_string()));
            }
            ks.save(&home()).map_err(err)?;
        }
        self.app_info()
    }

    /// Something the window ran into (a component that crashed, a command that failed), for the app log.
    pub fn log_from_ui(&self, level: &str, message: &str, place: Option<&str>) {
        let message: String = message.chars().take(4000).collect();
        let place = place.unwrap_or("").chars().take(200).collect::<String>();
        match level {
            "error" => tracing::error!(target: "ui", place = %place, "{message}"),
            "warn" => tracing::warn!(target: "ui", place = %place, "{message}"),
            "debug" => tracing::debug!(target: "ui", place = %place, "{message}"),
            _ => tracing::info!(target: "ui", place = %place, "{message}"),
        }
    }

    /// Every skill a new session in the last working folder is told about, with where each comes from: the
    /// built-in catalog, person's own folder, a project's, a workbench or a plugin. For Settings > Skills.
    pub fn list_skills(&self) -> Res<Value> {
        if let Some(r) = self.open_host_call("list_skills", json!({})) {
            return on_host::typed(r);
        }
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        let skills: Vec<Value> = probe
            .skills(&cwd)
            .iter()
            .map(|k| {
                let (kind, from) = skill_origin(&k.path, &home(), &cwd);
                json!({
                    "name": k.name,
                    "description": k.description,
                    "path": k.path.display().to_string(),
                    "model_invocation": k.model_invocation,
                    "kind": kind,
                    "from": from,
                })
            })
            .collect();
        let dirs: Vec<String> = leeway_core::skills::DirSkillSource::standard(&cwd, cfg.load_project_files)
            .dirs
            .iter()
            .map(|d| d.display().to_string())
            .collect();
        Ok(json!({ "workdir": cwd.display().to_string(), "skills": skills, "dirs": dirs }))
    }

    /// The installed workbench `workbench`'s MCP server `name`: its entry, and where to sign in to it.
    fn workbench_mcp_entry(
        &self,
        workbench: &str,
        name: &str,
    ) -> Res<(Value, String, leeway_mcp::auth::OAuthSettings)> {
        let w = catalog()
            .find(workbench)
            .ok_or_else(|| format!("no workbench called {workbench} is installed"))?
            .map_err(|e| format!("{e:#}"))?;
        let entry =
            w.mcp_servers().get(name).cloned().ok_or_else(|| format!("{workbench} has no MCP server {name:?}"))?;
        let (url, settings) = leeway_mcp::auth::sign_in_target(name, &entry)?;
        Ok((entry, url, settings))
    }

    /// An installed workbench's own settings section: `list {workbench}` (its MCP servers, each with its address,
    /// whether it is signed in or has an API key), `login {workbench, name}` (sign in in the browser; returns the
    /// address to open), `logout {workbench, name}` (forget the sign-in and the key) and `key {workbench, name, key}`
    /// (keep an API key instead of a sign-in; an empty key forgets it). Each server's row carries its `title` and, when
    /// the workbench gives one, `api_key_url`, the server's own page on getting a key; `key_page {workbench, name}`
    /// opens that page in the browser.
    ///
    /// With `host`, `list` reads the section as that SSH host has it; the host's Leeway gets the workbench first if it
    /// lacks it.
    pub fn workbench_settings(&self, action: &str, args: Value) -> Res<Value> {
        if let Some(host) = args.get("host").and_then(Value::as_str).map(str::trim).filter(|h| !h.is_empty()) {
            if action != "list" {
                return Err(format!("{action} is set on this computer, for every computer"));
            }
            let host = host.to_string();
            let relay = self.relay_of(&host)?;
            let mut theirs = args.clone();
            if let Some(o) = theirs.as_object_mut() {
                o.remove("host");
            }
            if let Some(wb) = args.get("workbench").and_then(Value::as_str) {
                on_host::ensure_workbench(&relay, wb)?;
            }
            return self.host_call(&host, "workbench_settings", json!({"action": action, "args": theirs}));
        }
        let s = |k: &str| -> Res<String> {
            args.get(k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
                .ok_or_else(|| format!("{action} needs {k}"))
        };
        let wb = s("workbench")?;
        let path = leeway_mcp::auth_path();
        match action {
            "list" => {}
            "key_page" => {
                let name = s("name")?;
                let (entry, ..) = self.workbench_mcp_entry(&wb, &name)?;
                let url = entry
                    .get("api_key_url")
                    .and_then(Value::as_str)
                    .filter(|u| u.starts_with("https://"))
                    .ok_or_else(|| format!("{name} has no page about API keys"))?;
                return Ok(json!({"url": url, "opened": open_url(url)}));
            }
            "login" => {
                let name = s("name")?;
                let (entry, ..) = self.workbench_mcp_entry(&wb, &name)?;
                return serde_json::to_value(self.mcp_login_entry(&name, &entry)?).map_err(err);
            }
            "logout" => {
                let name = s("name")?;
                let (_, url, settings) = self.workbench_mcp_entry(&wb, &name)?;
                leeway_mcp::auth::logout(&url, &settings, &path)?;
            }
            "key" => {
                let name = s("name")?;
                let (_, url, _) = self.workbench_mcp_entry(&wb, &name)?;
                let key = args.get("key").and_then(Value::as_str).unwrap_or("");
                leeway_mcp::auth::set_api_key(&url, Some(key).filter(|k| !k.trim().is_empty()), &path)?;
            }
            "choose" => {
                let w = catalog()
                    .find(&wb)
                    .ok_or_else(|| format!("no workbench called {wb} is installed"))?
                    .map_err(|e| format!("{e:#}"))?;
                leeway_workbench::choose(w.workbench.as_ref(), &s("key")?, &s("value")?)
                    .map_err(|e| format!("{e:#}"))?;
                // Hosts run their chats with this computer's workbench settings.
                self.push_settings_everywhere();
            }
            #[cfg(feature = "studio")]
            "media_pick" if wb == "studio" => {
                let t = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                let (cfg, _) = self.probe_config()?;
                leeway_workbench_studio::media::pick(&cfg, &s("kind")?, &t("provider"), &t("model"), &t("voice"))?;
                self.push_settings_everywhere();
            }
            other => return Err(format!("unknown workbench settings action {other}")),
        }
        let w = catalog()
            .find(&wb)
            .ok_or_else(|| format!("no workbench called {wb} is installed"))?
            .map_err(|e| format!("{e:#}"))?;
        let servers = w.mcp_servers();
        let infos = mcp_info(&servers, self.mcp_signing_in.lock().map_err(err)?.as_deref());
        let mcp: Vec<Value> = infos
            .into_iter()
            .filter_map(|i| {
                let entry = servers.get(&i.name)?;
                let url = entry.get("url").and_then(Value::as_str).map(str::to_string);
                let title = entry.get("title").and_then(Value::as_str).unwrap_or(&i.name).to_string();
                let mut row = serde_json::to_value(&i).ok()?;
                row["url"] = json!(url);
                row["title"] = json!(title);
                if let Some(k) = entry.get("api_key_url").and_then(Value::as_str).filter(|u| u.starts_with("https://"))
                {
                    row["api_key_url"] = json!(k);
                }
                Some(row)
            })
            .collect();
        let a = w.about();
        let choices: Vec<Value> = w
            .workbench
            .choices()
            .into_iter()
            .map(|c| json!({"key": c.key, "label": c.label, "options": c.options, "value": leeway_workbench::chosen(&a.name, &c)}))
            .collect();
        let mut out = json!({"name": a.name, "title": a.title, "mcp": mcp, "choices": choices});
        #[cfg(feature = "studio")]
        if a.name == "studio" {
            // Studio picks from the providers the person has in Settings > Providers.
            let (cfg, probe) = self.probe_config()?;
            let listed = self.added_providers(&cfg, &probe);
            out["studio"] = leeway_workbench_studio::voices::view(&cfg, &listed);
        }
        Ok(out)
    }

    /// The SSH hosts' connections, for tests that start a relay without SSH ([`crate::remote::Hosts::adopt`]).
    #[doc(hidden)]
    pub fn remote_hosts(&self) -> &crate::remote::Hosts {
        &self.hosts
    }
}

fn check_dir(workdir: &str) -> Res<PathBuf> {
    let p = PathBuf::from(workdir.trim());
    if !p.is_absolute() {
        return Err(format!("{workdir:?} is not an absolute path"));
    }
    if !p.is_dir() {
        return Err(format!("{workdir} is not a folder"));
    }
    p.canonicalize().map_err(err)
}

/// Where a skill's SKILL.md lives, as (kind, name): `builtin`, `yours` (~/.leeway/skills), `workbench`, `plugin` (installed
/// from a marketplace, or a plugin folder) or `project` (the working folder's `.agents` or `.leeway`).
fn skill_origin(path: &Path, home: &Path, cwd: &Path) -> (&'static str, String) {
    leeway_core::skills::origin(path, home, cwd)
}

/// A schedule as the window shows it: the schedule, with when it runs and its permission mode in words.
#[derive(Serialize)]
pub struct ScheduleRow {
    #[serde(flatten)]
    pub schedule: sched::Schedule,
    /// Its recurrence in words, like "weekdays at 09:00".
    pub describe: String,
    /// Its permission mode in words.
    pub allows: String,
    /// Its end time has passed, or no run of its cadence is left before it.
    pub ended: bool,
}

impl ScheduleRow {
    pub fn of(s: &sched::Schedule) -> ScheduleRow {
        ScheduleRow {
            describe: s.when.describe(),
            allows: s.permissions.describe(),
            ended: s.ended(leeway_core::util::now()),
            schedule: s.clone(),
        }
    }
}

impl Backend {
    /// The registry sessions are made with.
    pub(crate) fn base_registry(&self) -> BaseRegistry {
        self.registry.clone()
    }

    /// What wakes a bot's chat when one of its threads or routine runs reports: this backend's sessions.
    pub(crate) fn thread_host(&self) -> Arc<dyn leeway_core::thread::ThreadHost> {
        self.pool.thread_host()
    }

    /// Where events for the window go.
    pub(crate) fn event_sink(&self) -> Sink {
        self.sink.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_origin_names_where_a_skill_comes_from() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let cwd = tmp.path().join("work");
        std::fs::create_dir_all(cwd.join(".agents/skills/a")).unwrap();
        let o = |p: PathBuf| skill_origin(&p, &home, &cwd);
        assert_eq!(o(home.join("builtin-skills/browser/SKILL.md")), ("builtin", String::new()));
        assert_eq!(o(home.join("skills/a/SKILL.md")), ("yours", String::new()));
        assert_eq!(o(home.join("workbenches/dev/skills/a/SKILL.md")), ("workbench", "dev".into()));
        assert_eq!(
            o(home.join("installed-plugins/market/review/skills/a/SKILL.md")),
            ("plugin", "review@market".into())
        );
        assert_eq!(o(home.join("plugins/mine/skills/a/SKILL.md")), ("plugin", "mine".into()));
        assert_eq!(o(cwd.join(".agents/skills/a/SKILL.md")), ("project", String::new()));
        assert_eq!(o(tmp.path().join("elsewhere/a/SKILL.md")).0, "other");
    }

    #[test]
    fn mcp_info_says_which_servers_take_a_sign_in() {
        let tmp = tempfile::tempdir().unwrap();
        leeway_mcp::set_auth_path(Some(tmp.path().join("mcp.json")));
        let servers = json!({
            "local": {"command": "srv"},
            "remote": {"url": "https://mcp.example.com/mcp"},
            "keyed": {"url": "https://mcp.example.com/mcp", "headers": {"Authorization": "Bearer x"}},
            "off": {"url": "https://mcp.example.com/mcp", "enabled": false}
        });
        let info = mcp_info(servers.as_object().unwrap(), Some("remote"));
        let row = |n: &str| info.iter().find(|m| m.name == n);
        assert!(row("off").is_none());
        assert!(!row("local").unwrap().signs_in);
        assert!(!row("keyed").unwrap().signs_in);
        let remote = row("remote").unwrap();
        assert!(remote.signs_in && !remote.signed_in && remote.signing_in);
        leeway_mcp::set_auth_path(None);
    }
}
