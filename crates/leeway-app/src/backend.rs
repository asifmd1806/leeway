//! The commands behind the window, the same for the desktop app (called through Tauri) and the web app (called over
//! the local HTTP server). One session is open at a time; it runs on its own thread (see [`crate::worker`]) and its
//! events go to the window through the `sink` the host gives.
//!
//! This file holds the types the window sees, [`Backend`] itself, settings, providers and models, and
//! [`Backend::call`], the web app's dispatch. The commands live in files by area, in `backend/`:
//!
//! * `chat.rs`: the session open in the window. `sessions.rs`: chats by id, the sidebar's list, the side panel's chat.
//! * `projects.rs`: projects and sections. `project_page.rs`: a project's page. `bots.rs`: bots, their notifications.
//! * `artifacts.rs`, `panels.rs` (the workbenches' side panels), `workbench.rs` (installing workbenches, the market).
//! * `mcp.rs`, `review_comments.rs`, `forks.rs` (forks and bookmarks), `terminals.rs`, `hosts.rs`, `schedules.rs`.
//! * `on_host.rs` and the `host_*.rs` files: the same commands for a chat or project on an SSH host.

use leeway_core::spend::SpendBook;
use crate::bookmarks::{self, Bookmark, Bookmarks};
use crate::history::Entry;
use crate::scheduler::Scheduler;
use crate::schedules::{self as sched, Schedules};
use crate::settings::{self, DesktopSettings, KeyStore};
use crate::terminals::{Buffer, TerminalInfo};
use crate::pool::{Open, Pool};
use crate::util::{b64, err};
use crate::worker::{self, Cmd, RegistryFn, Start};
use leeway_core::catalog::{self, Fetch};
use leeway_core::hooks::HookStat;
use leeway_core::manifest::DirPlugin;
use leeway_core::plugin::{Plugin, Registry};
use leeway_core::bot::{self, BotDraft, Picture};
use leeway_core::project::{self, Draft, Edit, Folder, Project, Projects, Section};
use leeway_core::review::{self, Anchor, Author, DiffRef, Place, Reviews, Thread};
use leeway_core::session::Session;
use crate::workbenches::{catalog, Info as WorkbenchInfo, Installed};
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

pub(crate) mod on_host;
mod host_terminals;
mod host_bots;
mod bot_tasks;
mod project_page;
mod studio;
mod voice;
mod artifacts;
mod bots;
mod chat;
mod forks;
mod hosts;
mod mcp;
mod panels;
mod projects;
mod review_comments;
mod schedules;
mod sessions;
mod terminals;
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
                anyhow::anyhow!("unknown plugin {name:?}; built in: {}; or a folder in ~/.leeway/plugins", names.join(", "))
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
            leeway_mcp::search::skills::add_find_skills(&mut r, cwd, config);
            // Every session of a bot can notify the person (see crate::notifications).
            if let Some(t) = crate::notifications::tool_for(config) {
                r.add_tool(t);
            }
        }
        if purpose == Use::Session && !servers.is_empty() {
            let c = leeway_mcp::connect(&servers, cwd);
            if let Err(e) = c.register(&mut r, &config.mcp_mode) {
                tracing::warn!(target: "mcp", "{e}");
            }
            leeway_mcp::search::add_search_tool(&mut r, Some(&c), config);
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
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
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
    /// The browser: whether it's on, and the browser installed here (`found`).
    pub browser: Value,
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
    pub provider: String,
    pub model: String,
    /// The models its message box's picker offers, its own first.
    pub models: Vec<ModelChoice>,
    /// Its permission mode: `auto`, `bypass` or `ask`.
    pub permission: String,
    /// Its plan, for a thread's goal card.
    pub plan: Option<leeway_core::plan::Plan>,
}

/// A tool call waiting for the person's approval (see [`Backend::waiting_on_you`]).
#[derive(Serialize)]
pub struct WaitingItem {
    /// The session it waits in.
    pub session: String,
    pub title: Option<String>,
    /// The session that started it, for a thread.
    pub thread_of: Option<ForkParent>,
    /// The schedule, by name, for a scheduled run.
    pub schedule: Option<String>,
    /// The schedule's id, for a scheduled run.
    pub schedule_id: Option<String>,
    pub tool: String,
    /// The call in a few words: its description or command.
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
}

impl ModelChoice {
    pub fn new(provider: &str, model: &str) -> ModelChoice {
        ModelChoice { value: format!("{provider}/{model}"), provider: provider.into(), model: model.into(), name: None }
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
            entry.insert(k.clone(), match v {
                Value::String(s) => Value::String(s.trim().to_string()),
                _ => v.clone(),
            });
        }
    }
}

/// `~/.leeway/config.json` as JSON, or an empty object.
fn read_home_config() -> Res<serde_json::Map<String, Value>> {
    let path = home().join("config.json");
    match std::fs::read_to_string(&path) {
        Ok(t) if !t.trim().is_empty() => match serde_json::from_str(&t).map_err(|e| format!("{}: {e}", path.display()))? {
            Value::Object(o) => Ok(o),
            _ => Err(format!("{} is not a JSON object", path.display())),
        },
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
    for p in leeway_market::Store::default().for_session(&config.project_plugins) {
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
    let home_layer = Config::read_layer(&home().join("config.json"))?;
    let mut cfg = Config::layered(&[home_layer.clone(), s.layer()])?;
    let mut plugins = cfg.plugins.clone();
    plugins.extend(s.plugins.iter().cloned());
    plugins.sort();
    plugins.dedup();
    cfg.plugins = plugins;
    let picked = s.provider.is_some() || home_layer.get("provider").is_some();
    if !picked {
        // Nobody picked a provider: Leeway's own default stands only when it can be used. Otherwise new sessions
        // start with a provider the person added, so Settings never offers one they don't have.
        let probe = registry(&cfg, workdir, Use::Probe)?;
        let entries = catalog::provider_entries(&cfg);
        let added = |n: &str| {
            entries.iter().any(|e| e.name == n) && cfg.providers.get(n).and_then(|v| v.get("hidden")).and_then(Value::as_bool) != Some(true)
        };
        let key_env = probe.provider_meta(&cfg.provider).and_then(|m| m.key_env);
        let ready = added(&cfg.provider) || key_env.is_some_and(|k| leeway_providers::http::api_key(&k).is_some());
        if !ready {
            // A provider that makes media only has no chat models to start with.
            let chats = |n: &str| probe.provider_meta(n).is_some_and(|m| !m.media_only);
            let mut names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).filter(|n| added(n) && chats(n)).collect();
            names.sort();
            if let Some(n) = names.first() {
                cfg.provider = n.to_string();
                cfg.model = first_model(&probe, &entries, n).unwrap_or_default();
            }
        }
    } else if s.provider.is_some() && s.model.is_none() {
        let probe = registry(&cfg, workdir, Use::Probe)?;
        if let Some(m) = first_model(&probe, &catalog::provider_entries(&cfg), &cfg.provider) {
            if home_layer.get("provider") != Some(&Value::String(cfg.provider.clone())) || home_layer.get("model").is_none() {
                cfg.model = m;
            }
        }
    }
    Ok(cfg)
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
        crate::browsers::connect(&sink);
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
                    if same && !replayed && on_host.open().is_some_and(|(k, _)| k == key) {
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

    pub fn app_info(&self) -> Res<AppInfo> {
        let mut s = DesktopSettings::load(&home()).with_spend(&SpendBook::default_book());
        let home_config = read_home_config().unwrap_or_default();
        let sandbox_set = home_config.contains_key("sandbox");
        s.sandbox = home_config.get("sandbox").map(|v| serde_json::from_value(v.clone()).unwrap_or_default());
        s.browser = Some(crate::browsers::settings_from(&home_config));
        let legacy_ui = s.legacy_ui.clone();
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
                let key_env =
                    provider_key_env(&probe, &name, if name == cfg.provider { cfg.api_key_env.as_deref() } else { None });
                let meta = probe.provider_meta(&name).unwrap_or_default();
                let entry = entries.iter().find(|e| e.name == name);
                let hidden = cfg.providers.get(&name).and_then(|v| v.get("hidden")).and_then(Value::as_bool) == Some(true);
                let added = entry.is_some() && !hidden;
                // Listed once the person set it up in Leeway: settings of its own, a key saved here or a sign-in.
                // A key in the environment or cloud credentials alone don't add a provider.
                let listed = !hidden && (added || set_up_here(&probe, &keys, &name, signed_in));
                let discover = meta.lists_models && entry.and_then(|e| e.list_models) != Some(false);
                ProviderInfo {
                    // The chat models, or a media service's models.
                    model_count: if listed && discover {
                        catalog::read_cache(&name).map(|(l, _)| l.iter().filter(|m| meta.media_only || m.is_chat()).count())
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
                    auth: auth_of(&probe, &name),
                    key: settings::key_status(&keys, &key_env),
                    key_env,
                    api_base: if name == cfg.provider { cfg.api_base.clone().or(meta.api_base) } else { meta.api_base },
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
            providers,
            plugins: {
                let mut all = self.plugins.clone();
                for p in DirPlugin::list(&cwd, cfg.load_project_files).into_iter().flatten() {
                    if !all.iter().any(|x| x.name == p.name) {
                        all.push(PluginInfo { name: p.name, description: format!("{} (folder plugin)", p.description) });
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
            browser: crate::browsers::info(),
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
        if s.last_workdir.is_none() {
            s.last_workdir = DesktopSettings::load(&home()).last_workdir;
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
        // So does the browser's, where the browser reads it before every request a page makes.
        if let Some(b) = s.browser.take() {
            let mut c = read_home_config()?;
            let v = leeway_browser::sites::Settings::from_json(&b).to_json();
            if c.get("browser") != Some(&v) {
                c.insert("browser".into(), v);
                write_home_config(&c)?;
                crate::browsers::settings_changed();
            }
        }
        s.save(&home()).map_err(err)?;
        leeway_log::set_keep_days(s.logs.keep_days);
        s.logs.apply_traces();
        self.approve.store(s.permission_mode().as_u8(), Ordering::SeqCst);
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

    /// The models the message box's picker offers: the session's own, the one Settings picks for new sessions, the
    /// `models` list in config.json ("provider/model" strings, as for ACP), and the default model of each provider
    /// that is ready to use (its key is saved or in the environment, or the ChatGPT account is signed in). Cloud
    /// providers need their own settings, so they appear only from those lists. The session's own model comes first.
    pub fn model_choices(&self, provider: &str, model: &str, cwd: &Path) -> Vec<ModelChoice> {
        self.choices(Some(ModelChoice::new(provider, model)), cwd)
    }

    /// Only the models of providers the person set up, for an override such as a project's model.
    pub fn configured_models(&self, cwd: &Path) -> Vec<ModelChoice> {
        self.choices(None, cwd)
    }

    /// The providers the person added: in config.json, or set up here (a saved key, or signed in), and not hidden.
    /// The settings a new session would get, and the providers they register.
    #[cfg_attr(not(feature = "studio"), allow(dead_code))]
    fn probe_config(&self) -> Res<(Config, Registry)> {
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        Ok((cfg, probe))
    }

    fn added_providers(&self, cfg: &Config, probe: &Registry) -> Vec<String> {
        let keys = self.keys.lock().unwrap_or_else(|e| e.into_inner());
        let signed_in = account_info(false).signed_in;
        let entries = catalog::provider_entries(cfg);
        probe
            .provider_names()
            .iter()
            .filter(|n| cfg.providers.get(n.as_str()).and_then(|v| v.get("hidden")).and_then(Value::as_bool) != Some(true))
            .filter(|n| entries.iter().any(|e| &e.name == *n) || set_up_here(probe, &keys, n, signed_in))
            .cloned()
            .collect()
    }

    fn choices(&self, own: Option<ModelChoice>, cwd: &Path) -> Vec<ModelChoice> {
        let s = DesktopSettings::load(&home());
        let mut out: Vec<ModelChoice> = own.into_iter().collect();
        let Ok(cfg) = self.new_config(&s, cwd) else { return out };
        let Ok(probe) = (self.registry)(&cfg, cwd, Use::Probe) else { return out };
        let names = probe.provider_names();
        let entries = catalog::provider_entries(&cfg);
        // Only providers the person added offer models; the open session's own model is always there.
        let added = self.added_providers(&cfg, &probe);
        let mut rest = vec![ModelChoice::new(&cfg.provider, &cfg.model)];
        // config.json's own `models` list is the person's pick, whatever is added.
        let mut listed = vec![];
        if let Some(list) = cfg.extra.get("models").and_then(Value::as_array) {
            for v in list.iter().filter_map(Value::as_str) {
                if let Some((p, m)) = v.split_once('/') {
                    listed.push(ModelChoice::new(p, m));
                }
            }
        }
        for name in &added {
            // The models the person ticked for the picker in Settings > Providers.
            if let Some(ids) = entries.iter().find(|e| &e.name == name).and_then(|e| e.picker.as_ref()) {
                for id in ids {
                    rest.push(ModelChoice::new(name, id));
                }
                continue;
            }
            if let Some(m) = probe.provider_factory(name).and_then(|f| f.default_model().map(str::to_string)) {
                rest.push(ModelChoice::new(name, &m));
            }
        }
        rest.retain(|c| added.contains(&c.provider));
        listed.retain(|c| names.contains(&c.provider));
        rest.extend(listed);
        // Speech-to-speech models talk over a live connection, in voice mode only (see Settings > Voice).
        rest.retain(|c| !c.model.trim().is_empty() && !leeway_voice::is_speech_model(&c.model));
        rest.sort_by(|a, b| (&a.provider, &a.model).cmp(&(&b.provider, &b.model)));
        for c in rest {
            if !out.iter().any(|o| o.value == c.value) {
                out.push(c);
            }
        }
        for c in out.iter_mut() {
            c.name = catalog::lookup(&cfg, &c.provider, &c.model).name.filter(|n| n != &c.model);
        }
        out
    }

    /// Settings > Providers: send `model` on `provider` one tiny request before it joins the model picker.
    /// `{"ok": true}`, or `{"ok": false, "error": "why, in a line"}`.
    pub fn check_model(&self, provider: &str, model: &str) -> Res<Value> {
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let mut cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        if !probe.provider_names().iter().any(|n| n == provider) {
            return Err(format!("unknown provider {provider:?}"));
        }
        // The address and key variable in the person's settings belong to the provider those settings pick.
        if cfg.provider != provider {
            cfg.api_base = None;
            cfg.api_key_env = None;
            cfg.request_extra = None;
            cfg.headers.clear();
        }
        Ok(match catalog::check_model(&probe, &cfg, provider, model) {
            Ok(()) => json!({"ok": true}),
            Err(e) => json!({"ok": false, "error": e}),
        })
    }

    /// Settings > Providers: `provider`'s models with what is known of each (context size, prices, abilities),
    /// fetched from its API when the cached list is a day old, or now with `refresh`. A failed fetch keeps the
    /// cached or built-in list and says why in `error`.
    pub fn provider_models(&self, provider: &str, refresh: bool) -> Res<Value> {
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let mut cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        if !probe.provider_names().iter().any(|n| n == provider) {
            return Err(format!("unknown provider {provider:?}"));
        }
        // The address and key variable in the person's settings belong to the provider those settings pick.
        if cfg.provider != provider {
            cfg.api_base = None;
            cfg.api_key_env = None;
            cfg.request_extra = None;
            cfg.headers.clear();
        }
        // Prices and sizes the provider's own list leaves out come from models.dev's catalog; offline, the cached copy.
        let _ = leeway_providers::models::refresh_models_dev(refresh);
        let list = catalog::models(&probe, &cfg, provider, if refresh { Fetch::Always } else { Fetch::IfStale }).map_err(err)?;
        // Chat and media models alike, each saying what it takes in and makes where it makes media.
        Ok(json!({
            "provider": list.provider,
            "fetched_at": list.fetched_at,
            "error": list.error,
            "models": list.models.iter().map(catalog::to_display).collect::<Vec<_>>(),
        }))
    }

    /// Settings > Providers: add a provider, or change one, in `~/.leeway/config.json`. A built-in or a preset keeps
    /// its API and is adjusted in place (an entry without `type`); a new one speaks one of [`ENDPOINT_KINDS`].
    pub fn save_provider(&self, edit: ProviderEdit) -> Res<AppInfo> {
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        let name = edit.name.trim().to_string();
        if !valid_provider_name(&name) {
            return Err("Use lowercase letters, digits, - or _ for the name, starting with a letter or digit.".into());
        }
        let original = edit.original.as_deref().map(str::trim).filter(|o| !o.is_empty()).unwrap_or(&name).to_string();
        let meta = |n: &str| probe.provider_meta(n);
        let builtin = |n: &str| meta(n).is_some_and(|m| !m.custom);
        if original != name {
            if builtin(&original) {
                return Err(format!("{original} is built in, so it can't be renamed."));
            }
            if meta(&name).is_some() {
                return Err(format!("There is already a provider named {name}."));
            }
        }
        let mut entry = edit.entry.clone();
        if let Some(u) = entry.get("models_url").and_then(Value::as_str).map(str::trim).filter(|u| !u.is_empty()) {
            if !(u.starts_with("http://") || u.starts_with("https://")) || u.contains(char::is_whitespace) {
                return Err("The models URL must be a whole address, starting with http:// or https://.".into());
            }
        }
        if builtin(&name) {
            // A built-in keeps its own API.
            entry.remove("type");
        } else {
            let existing = cfg.providers.get(&original).and_then(|v| v.get("type")).and_then(Value::as_str).map(str::to_string);
            let kind = entry.get("type").and_then(Value::as_str).map(str::to_string).or(existing);
            match kind {
                Some(k) if ENDPOINT_KINDS.contains(&k.as_str()) => {}
                // A media service's own API, for an endpoint that was set up for it in config.json or by Studio.
                Some(k) if !edit.entry.contains_key("type") && leeway_providers::media::Protocol::from_id(&k).is_some() => {}
                Some(k) => return Err(format!("{k} isn't an API a new provider can speak.")),
                None => return Err("Pick the API the endpoint speaks.".into()),
            }
            // Only adding a provider (the add form names its API) can clash with one already there. A save that
            // changes one without naming it as `original` (a window built before it did) changes it in place.
            if edit.original.is_none() && edit.entry.contains_key("type") && meta(&name).is_some() {
                return Err(format!("There is already a provider named {name}."));
            }
        }
        let mut config = read_home_config()?;
        let mut providers = match config.remove("providers") {
            Some(Value::Object(p)) => p,
            _ => serde_json::Map::new(),
        };
        let mut e = match providers.remove(&original) {
            Some(Value::Object(o)) => o,
            _ => serde_json::Map::new(),
        };
        e.remove("hidden");
        patch_entry(&mut e, &entry);
        let mut ks = self.keys.lock().map_err(err)?;
        let mut keys_changed = false;
        // A new endpoint gets a key variable of its own, so it never borrows another service's key.
        if !builtin(&name) && e.get("api_key_env").and_then(Value::as_str).is_none_or(|v| v.trim().is_empty()) {
            e.insert("api_key_env".into(), json!(format!("{}_API_KEY", env_part(&name))));
        }
        if !edit.secret_headers.is_empty() {
            let mut headers = e.get("headers").and_then(Value::as_object).cloned().unwrap_or_default();
            for (h, v) in &edit.secret_headers {
                let h = h.trim();
                if h.is_empty() || v.trim().is_empty() {
                    continue;
                }
                let var = format!("LEEWAY_{}_{}", env_part(&name), env_part(h));
                ks.set(&var, v);
                leeway_providers::http::set_api_key(&var, Some(v.trim().to_string()));
                headers.insert(h.to_string(), json!(format!("${var}")));
                keys_changed = true;
            }
            e.insert("headers".into(), Value::Object(headers));
        }
        if let Some(key) = edit.key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
            let var = e
                .get("api_key_env")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| provider_key_env(&probe, &name, None));
            if var.is_empty() || !var.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(format!("{var:?} is not an environment variable name"));
            }
            ks.set(&var, key);
            leeway_providers::http::set_api_key(&var, Some(key.to_string()));
            keys_changed = true;
        }
        if keys_changed {
            ks.save(&home()).map_err(err)?;
        }
        drop(ks);
        providers.insert(name.clone(), Value::Object(e));
        config.insert("providers".into(), Value::Object(providers));
        write_home_config(&config)?;
        catalog::clear_cache(&name);
        catalog::clear_cache(&original);
        if original != name && s.provider.as_deref() == Some(original.as_str()) {
            let mut s = s.clone();
            s.provider = Some(name.clone());
            s.save(&home()).map_err(err)?;
        }
        self.app_info()
    }

    /// Settings > Providers: take a provider off the list. One added there is deleted with the keys saved for it;
    /// a built-in loses its adjustments and is hidden until it is added again. The default model's provider stays.
    pub fn remove_provider(&self, name: &str) -> Res<AppInfo> {
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        let Some(meta) = probe.provider_meta(name) else { return Err(format!("unknown provider {name:?}")) };
        if cfg.provider == name {
            return Err("New sessions use this provider. Pick another default model first.".into());
        }
        let mut config = read_home_config()?;
        let mut providers = match config.remove("providers") {
            Some(Value::Object(p)) => p,
            _ => serde_json::Map::new(),
        };
        let old = providers.remove(name);
        if meta.custom {
            // Forget the keys that belong to it alone.
            let mut ks = self.keys.lock().map_err(err)?;
            let mut vars: Vec<String> = vec![];
            if let Some(v) = old.as_ref().and_then(|o| o.get("api_key_env")).and_then(Value::as_str) {
                let shared = providers.values().any(|p| p.get("api_key_env").and_then(Value::as_str) == Some(v));
                if !shared && v.starts_with(&env_part(name)) {
                    vars.push(v.to_string());
                }
            }
            if let Some(h) = old.as_ref().and_then(|o| o.get("headers")).and_then(Value::as_object) {
                let own = format!("$LEEWAY_{}_", env_part(name));
                vars.extend(h.values().filter_map(Value::as_str).filter(|v| v.starts_with(&own)).map(|v| v[1..].to_string()));
            }
            for v in &vars {
                ks.set(v, "");
                leeway_providers::http::set_api_key(v, None);
            }
            if !vars.is_empty() {
                ks.save(&home()).map_err(err)?;
            }
        } else {
            providers.insert(name.to_string(), json!({"hidden": true}));
        }
        config.insert("providers".into(), Value::Object(providers));
        write_home_config(&config)?;
        catalog::clear_cache(name);
        self.app_info()
    }

    /// Settings > Providers: ask a provider's API for its models with settings not saved yet, and say what came back.
    pub fn test_provider(&self, edit: ProviderEdit) -> Res<Value> {
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let mut cfg = self.new_config(&s, &cwd).map_err(err)?;
        let name = edit.name.trim().to_string();
        let name = if valid_provider_name(&name) { name } else { "leeway-test-endpoint".to_string() };
        let original = edit.original.clone().unwrap_or_else(|| name.clone());
        let mut e = cfg.providers.get(&original).and_then(Value::as_object).cloned().unwrap_or_default();
        e.remove("hidden");
        patch_entry(&mut e, &edit.entry);
        // Keys typed into the form but not saved yet live in memory for the test only.
        let n = TEST_KEYS.fetch_add(1, Ordering::SeqCst);
        let mut temp: Vec<String> = vec![];
        if let Some(key) = edit.key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
            let var = format!("LEEWAY_TEST_KEY_{n}");
            leeway_providers::http::set_api_key(&var, Some(key.to_string()));
            e.insert("api_key_env".into(), json!(var));
            temp.push(var);
        }
        if !edit.secret_headers.is_empty() {
            let mut headers = e.get("headers").and_then(Value::as_object).cloned().unwrap_or_default();
            for (i, (h, v)) in edit.secret_headers.iter().enumerate() {
                if h.trim().is_empty() || v.trim().is_empty() {
                    continue;
                }
                let var = format!("LEEWAY_TEST_HEADER_{n}_{i}");
                leeway_providers::http::set_api_key(&var, Some(v.trim().to_string()));
                headers.insert(h.trim().to_string(), json!(format!("${var}")));
                temp.push(var);
            }
            e.insert("headers".into(), Value::Object(headers));
        }
        if original != name {
            cfg.providers.remove(&original);
        }
        cfg.providers.insert(name.clone(), Value::Object(e));
        let result = (|| -> Res<Value> {
            let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
            let factory = probe.provider_factory(&name).ok_or_else(|| "Pick the API the endpoint speaks.".to_string())?;
            if !factory.meta(&name).lists_models {
                return Ok(json!({"ok": false, "error": "This API doesn't list its models, so it can't be tested without sending a request."}));
            }
            Ok(match factory.list_models(&catalog::config_for(&cfg, &name)) {
                Ok(list) => json!({"ok": true, "count": list.len(), "models": list.iter().take(8).map(|m| m.id.clone()).collect::<Vec<_>>()}),
                Err(e) => json!({"ok": false, "error": e}),
            })
        })();
        for v in temp {
            leeway_providers::http::set_api_key(&v, None);
        }
        result
    }

    /// Every skill a new session in the last working folder is told about, with where each comes from: the
    /// person's own folder, a project's, a workbench or a plugin. For the window's Settings > Skills.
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

    /// Start a project's new chat on the project's own model (`provider/model`). A provider that is no longer set up
    /// is skipped, so the chat starts on the settings' model instead.
    fn use_project_model(&self, config: &mut Config, dir: &Path, value: &str) {
        let Some((provider, model)) = value.split_once('/').map(|(p, m)| (p.trim(), m.trim())) else { return };
        let Ok(probe) = (self.registry)(config, dir, Use::Probe) else { return };
        if !probe.provider_names().iter().any(|n| n == provider) || model.is_empty() {
            return;
        }
        if config.provider != provider {
            // The address and key variable in the settings belong to the settings' provider.
            config.api_base = None;
            config.api_key_env = None;
        }
        config.provider = provider.to_string();
        config.model = model.to_string();
    }

    /// Switch the open session to `value` ("provider/model"), from the next model call on. A session that has not
    /// sent its first message starts with it. The window hears a `model` event once the switch is made.
    pub fn set_model(&self, value: &str) -> Res<()> {
        if let Some(r) = self.open_host_call("set_model", json!({"model": value})) {
            return on_host::typed(r);
        }
        let switch = self.switch_to(value)?;
        self.command(Cmd::SetModel(switch))
    }

    /// Start signing in with a ChatGPT account: the browser opens OpenAI's sign-in page, and an `account` event
    /// reports how it ended. Returns the sign-in address, for a window that cannot open a browser itself.
    pub fn chatgpt_login(&self) -> Res<Option<String>> {
        if self.signing_in.swap(true, Ordering::SeqCst) {
            return Err("a sign-in is already waiting in the browser".into());
        }
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let busy = self.signing_in.clone();
        let sink = self.sink.clone();
        std::thread::Builder::new()
            .name("leeway-login".into())
            .spawn(move || {
                let open = |url: &str| {
                    let _ = tx.send(url.to_string());
                    open_url(url);
                };
                let got = chatgpt::login(
                    &chatgpt::Endpoints::default(),
                    &chatgpt::default_path(),
                    None,
                    false,
                    &open,
                    Duration::from_secs(600),
                );
                busy.store(false, Ordering::SeqCst);
                let info = account_info(false);
                sink(match got {
                    Ok(_) => json!({"kind": "account", "account": info}),
                    Err(e) => json!({"kind": "account", "account": info, "error": e}),
                });
            })
            .map_err(err)?;
        Ok(rx.recv_timeout(Duration::from_secs(20)).ok())
    }

    pub fn chatgpt_logout(&self) -> Res<AccountInfo> {
        chatgpt::logout(&chatgpt::Endpoints::default(), &chatgpt::default_path())?;
        Ok(account_info(self.signing_in.load(Ordering::SeqCst)))
    }

    /// The installed workbench `workbench`'s MCP server `name`: its entry, and where to sign in to it.
    fn workbench_mcp_entry(&self, workbench: &str, name: &str) -> Res<(Value, String, leeway_mcp::auth::OAuthSettings)> {
        let w = catalog().find(workbench).ok_or_else(|| format!("no workbench called {workbench} is installed"))?.map_err(|e| format!("{e:#}"))?;
        let entry = w.mcp_servers().get(name).cloned().ok_or_else(|| format!("{workbench} has no MCP server {name:?}"))?;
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
            args.get(k).and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).ok_or_else(|| format!("{action} needs {k}"))
        };
        let wb = s("workbench")?;
        let path = leeway_mcp::auth_path();
        match action {
            "list" => {}
            "key_page" => {
                let name = s("name")?;
                let (entry, ..) = self.workbench_mcp_entry(&wb, &name)?;
                let url = entry.get("api_key_url").and_then(Value::as_str).filter(|u| u.starts_with("https://")).ok_or_else(|| format!("{name} has no page about API keys"))?;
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
                let w = catalog().find(&wb).ok_or_else(|| format!("no workbench called {wb} is installed"))?.map_err(|e| format!("{e:#}"))?;
                leeway_workbench::choose(w.workbench.as_ref(), &s("key")?, &s("value")?).map_err(|e| format!("{e:#}"))?;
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
        let w = catalog().find(&wb).ok_or_else(|| format!("no workbench called {wb} is installed"))?.map_err(|e| format!("{e:#}"))?;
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
                if let Some(k) = entry.get("api_key_url").and_then(Value::as_str).filter(|u| u.starts_with("https://")) {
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

    /// Run a command by name, with its arguments as a JSON object: how the web app calls the backend.
    pub fn call(&self, cmd: &str, args: Value) -> Res<Value> {
        fn arg<T: for<'de> Deserialize<'de>>(args: &Value) -> Res<T> {
            serde_json::from_value(if args.is_null() { json!({}) } else { args.clone() }).map_err(|e| format!("bad arguments: {e}"))
        }
        fn out<T: Serialize>(v: T) -> Res<Value> {
            serde_json::to_value(v).map_err(err)
        }
        #[derive(Deserialize)]
        struct Save {
            settings: DesktopSettings,
            #[serde(default)]
            keys: BTreeMap<String, String>,
        }
        #[derive(Deserialize)]
        struct Dir {
            #[serde(default)]
            workdir: String,
            project: Option<String>,
        }
        #[derive(Deserialize)]
        struct ProjectEdit {
            id: String,
            edit: Edit,
        }
        #[derive(Deserialize)]
        struct Archive {
            id: String,
            archived: bool,
        }
        #[derive(Deserialize)]
        struct Id {
            id: String,
        }
        #[derive(Deserialize)]
        struct AddTask {
            chat: String,
            text: String,
        }
        #[derive(Deserialize)]
        struct Chat {
            chat: String,
        }
        #[derive(Deserialize)]
        struct BotDismiss {
            id: String,
            key: String,
        }
        #[derive(Deserialize)]
        struct Ids {
            ids: Vec<String>,
            #[serde(default)]
            archived: bool,
        }
        #[derive(Deserialize)]
        struct SectionName {
            #[serde(default)]
            id: String,
            name: String,
        }
        #[derive(Deserialize)]
        struct SectionMove {
            id: String,
            to: usize,
        }
        #[derive(Deserialize)]
        struct Name {
            name: String,
        }
        #[derive(Deserialize)]
        struct InstallWorkbench {
            #[serde(default)]
            name: Option<String>,
            #[serde(default)]
            path: Option<String>,
            #[serde(default)]
            replace: bool,
        }
        #[derive(Deserialize)]
        struct PanelArgs {
            workbench: String,
            panel: String,
        }
        #[derive(Deserialize)]
        struct Rename {
            id: String,
            title: String,
        }
        #[derive(Deserialize)]
        struct Pin {
            id: String,
            pinned: bool,
        }
        #[derive(Deserialize)]
        struct View {
            id: String,
            view: Option<String>,
        }
        #[derive(Deserialize)]
        struct Text {
            text: String,
        }
        #[derive(Deserialize)]
        struct Server {
            server: String,
        }
        #[derive(Deserialize)]
        struct ReplyRef {
            session_id: String,
            #[serde(default)]
            turn: usize,
            reply_key: String,
        }
        #[derive(Deserialize)]
        struct SessionRef {
            session_id: String,
        }
        #[derive(Deserialize)]
        struct MessageRef {
            session_id: String,
            message: usize,
            text: String,
        }
        #[derive(Deserialize)]
        struct EditRef {
            message: usize,
            text: String,
            new_text: String,
        }
        #[derive(Deserialize)]
        struct NewBookmark {
            session_id: String,
            #[serde(default)]
            turn: usize,
            text: String,
            #[serde(default)]
            message: String,
        }
        #[derive(Deserialize)]
        struct ModelArg {
            model: String,
        }
        #[derive(Deserialize)]
        struct Mode {
            mode: String,
        }
        #[derive(Deserialize)]
        struct CheckModel {
            provider: String,
            model: String,
        }
        #[derive(Deserialize)]
        struct ProviderModels {
            provider: String,
            #[serde(default)]
            refresh: bool,
        }
        #[derive(Deserialize)]
        struct Answer {
            worker: u64,
            allow: bool,
        }
        #[derive(Deserialize)]
        struct BrowserSession {
            session: String,
        }
        #[derive(Deserialize)]
        struct BrowserOpen {
            #[serde(default)]
            session: Option<String>,
            #[serde(default)]
            key: Option<String>,
            #[serde(default)]
            project: Option<String>,
            #[serde(default)]
            url: Option<String>,
        }
        #[derive(Deserialize)]
        struct BrowserAdopt {
            key: String,
            session: String,
        }
        #[derive(Deserialize)]
        struct BrowserTab {
            tab: String,
        }
        #[derive(Deserialize)]
        struct BrowserGo {
            tab: String,
            action: String,
            #[serde(default)]
            url: Option<String>,
        }
        #[derive(Deserialize)]
        struct BrowserShow {
            tab: String,
            width: u32,
            height: u32,
            #[serde(default)]
            scale: Option<f64>,
        }
        #[derive(Deserialize)]
        struct BrowserControl {
            tab: String,
            take: bool,
        }
        #[derive(Deserialize)]
        struct BrowserDialog {
            tab: String,
            accept: bool,
            #[serde(default)]
            text: Option<String>,
        }
        #[derive(Deserialize)]
        struct BrowserWindow {
            tab: String,
            open: bool,
        }
        #[derive(Deserialize)]
        struct BrowserProject {
            #[serde(default)]
            project: Option<String>,
        }
        #[derive(Deserialize)]
        struct BrowserInput {
            tab: String,
            kind: String,
            params: Value,
        }
        #[derive(Deserialize)]
        struct TermOpen {
            #[serde(default)]
            project: Option<String>,
            #[serde(default = "cols80")]
            cols: u16,
            #[serde(default = "rows24")]
            rows: u16,
            #[serde(default)]
            scrollback: Option<u32>,
            #[serde(default)]
            charset: Option<String>,
        }
        fn cols80() -> u16 {
            80
        }
        fn rows24() -> u16 {
            24
        }
        #[derive(Deserialize)]
        struct TermId {
            id: u64,
        }
        #[derive(Deserialize)]
        struct TermWrite {
            id: u64,
            data: String,
            #[serde(default)]
            charset: Option<String>,
        }
        #[derive(Deserialize)]
        struct TermSize {
            id: u64,
            cols: u16,
            rows: u16,
        }
        if let Some(r) = self.workbench_on_host(cmd, &args) {
            return r;
        }
        if let Some(r) = self.fork_on_host(cmd, &args) {
            return r.and_then(|o| serde_json::to_value(o).map_err(err));
        }
        match cmd {
            "get_app_info" => out(self.app_info()?),
            "save_settings" => {
                let a: Save = arg(&args)?;
                let info = self.save_settings(a.settings, a.keys)?;
                self.push_settings_everywhere();
                out(info)
            }
            // Voice mode in a bot's own chat (see [`voice`]): the speech-to-speech models there are, start a
            // conversation with bot `bot` (on its own voice model, else Settings > Voice's), stop it, how it goes, and stop the reply playing.
            "voice_status" => out(self.voice_status()),
            "voice_start" => {
                let bot = args.get("bot").and_then(Value::as_str).ok_or("voice_start needs a bot")?;
                out(self.voice_start(bot)?)
            }
            "voice_stop" => out(self.voice_stop()),
            "voice_poll" => out(self.voice_poll()),
            "voice_hush" => {
                self.voice_hush();
                out(Value::Null)
            }
            "use_key_store" => {
                #[derive(Deserialize)]
                struct Use {
                    mode: String,
                }
                let a: Use = arg(&args)?;
                let info = self.use_key_store(&a.mode)?;
                self.push_settings_everywhere();
                out(info)
            }
            "log_message" => {
                #[derive(Deserialize)]
                struct Log {
                    level: String,
                    message: String,
                    place: Option<String>,
                }
                let a: Log = arg(&args)?;
                self.log_from_ui(&a.level, &a.message, a.place.as_deref());
                out(())
            }
            "list_sessions" => out(self.query_sessions(arg(&args)?)),
            "new_session" => {
                let a: Dir = arg(&args)?;
                out(self.new_session(&a.workdir, a.project.as_deref())?)
            }
            "archive_session" => {
                let a: Archive = arg(&args)?;
                out(self.archive_session(&a.id, a.archived)?)
            }
            "rename_session" => {
                let a: Rename = arg(&args)?;
                out(self.rename_session(&a.id, &a.title)?)
            }
            "pin_session" => {
                let a: Pin = arg(&args)?;
                out(self.pin_session(&a.id, a.pinned)?)
            }
            "set_session_view" => {
                let a: View = arg(&args)?;
                out(self.set_session_view(&a.id, a.view.as_deref())?)
            }
            "delete_session" => out(self.delete_session(&arg::<Id>(&args)?.id)?),
            "running_sessions" => out(self.running_sessions()),
            "mark_seen" => out(self.mark_seen(&arg::<Id>(&args)?.id)?),
            "session_threads" => out(self.session_threads(&arg::<Id>(&args)?.id)?),
            "read_session" => out(self.read_session(&arg::<Id>(&args)?.id)?),
            "set_session_model" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    model: String,
                }
                let a: A = arg(&args)?;
                out(self.set_session_model(&a.id, &a.model)?)
            }
            "set_session_permission" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    mode: String,
                }
                let a: A = arg(&args)?;
                out(self.set_session_permission(&a.id, &a.mode)?)
            }
            "edit_session_message" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    message: usize,
                    text: String,
                    new_text: String,
                }
                let a: A = arg(&args)?;
                out(self.edit_session_message(&a.id, a.message, &a.text, &a.new_text)?)
            }
            "send_to_session" => {
                #[derive(Deserialize)]
                struct ToSession {
                    id: String,
                    text: String,
                    #[serde(default)]
                    spoken: bool,
                }
                let a: ToSession = arg(&args)?;
                out(self.send_to_session(&a.id, &a.text, a.spoken)?)
            }
            "waiting_on_you" => out(self.waiting_on_you()?),
            "notifications" => out(self.notifications()?),
            "notifications_take" => out(self.notifications_take()?),
            // Work between bots on different computers, which the app carries (see crate::bot_post).
            "bot_mail_take" => out(leeway_core::bot_mail::take()),
            "bot_mail_request" => {
                #[derive(Deserialize)]
                struct A {
                    request: leeway_core::bot_mail::Request,
                    route: leeway_core::bot_mail::Route,
                }
                let a: A = arg(&args)?;
                out(crate::bot_messages::take_request(&self.registry, &*self.thread_host(), &a.request, a.route)?)
            }
            "bot_mail_deliver" => {
                #[derive(Deserialize)]
                struct A {
                    session: String,
                    delivery: leeway_core::thread::Delivery,
                }
                let a: A = arg(&args)?;
                out(crate::bot_messages::deliver_report(&*self.thread_host(), &a.session, &a.delivery)?)
            }
            "notifications_read" => {
                #[derive(Deserialize)]
                struct Ids {
                    #[serde(default)]
                    ids: Vec<String>,
                }
                out(self.notifications_read(&arg::<Ids>(&args)?.ids)?)
            }
            "notifications_due" => {
                #[derive(Deserialize)]
                struct Looking {
                    looking: Option<String>,
                }
                out(self.notifications_due(arg::<Looking>(&args)?.looking.as_deref())?)
            }
            "stop_session" => out(self.stop_session(&arg::<Id>(&args)?.id)?),
            "list_projects" => out(self.list_projects()?),
            "create_project" => out(self.create_project(arg(&args)?)?),
            "project_at" => {
                #[derive(Deserialize)]
                struct A {
                    workdir: Folder,
                }
                out(self.project_at(arg::<A>(&args)?.workdir)?)
            }
            "update_project" => {
                let a: ProjectEdit = arg(&args)?;
                out(self.update_project(&a.id, a.edit)?)
            }
            "remove_project" => out(self.remove_project(&arg::<Id>(&args)?.id)?),
            "list_bots" => out(self.list_bots()?),
            // The models a new project or bot can be set to start on, as the project page offers them.
            "configured_models" => out(self.configured_models(&leeway_host::home_dir())),
            "get_bot" => out(self.get_bot(&arg::<Id>(&args)?.id)?),
            "create_bot" => out(self.create_bot(arg(&args)?)?),
            "update_bot" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    #[serde(flatten)]
                    edit: bot::BotEdit,
                }
                let a: A = arg(&args)?;
                out(self.update_bot(&a.id, a.edit)?)
            }
            "remove_bot" => out(self.remove_bot(&arg::<Id>(&args)?.id)?),
            "bot_chat" => out(self.bot_chat(&arg::<Id>(&args)?.id)?),
            "add_task" => {
                let a: AddTask = arg(&args)?;
                out(self.add_task(&a.chat, &a.text)?)
            }
            "complete_task" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    complete: bool,
                }
                let a: A = arg(&args)?;
                out(self.complete_task(&a.id, a.complete)?)
            }
            "chat_suggestions" => out(self.chat_suggestions(&arg::<Chat>(&args)?.chat)?),
            "bot_dismiss" => {
                let a: BotDismiss = arg(&args)?;
                out(self.dismiss_suggestion(&a.id, &a.key)?)
            }
            "project_network" => out(self.project_network(&arg::<Id>(&args)?.id)?),
            "browse_folder" => {
                let a: Browse = arg(&args)?;
                self.browse_folder(a)
            }
            "archive_project_chats" => out(self.archive_project_chats(&arg::<Id>(&args)?.id)?),
            "archive_sessions" => {
                let a: Ids = arg(&args)?;
                out(self.archive_sessions(&a.ids, a.archived)?)
            }
            "delete_sessions" => out(self.delete_sessions(&arg::<Ids>(&args)?.ids)?),
            "list_sections" => out(self.list_sections()?),
            "create_section" => out(self.create_section(&arg::<SectionName>(&args)?.name)?),
            "rename_section" => {
                let a: SectionName = arg(&args)?;
                out(self.rename_section(&a.id, &a.name)?)
            }
            "move_section" => {
                let a: SectionMove = arg(&args)?;
                out(self.move_section(&a.id, a.to)?)
            }
            "remove_section" => out(self.remove_section(&arg::<Id>(&args)?.id)?),
            "resume_session" => out(self.resume_session(&arg::<Id>(&args)?.id)?),
            "send_message" => {
                let spoken = args.get("spoken").and_then(Value::as_bool).unwrap_or(false);
                out(self.send_message(&arg::<Text>(&args)?.text, spoken)?)
            }
            "undo" => out(self.undo()?),
            "edit_message" => {
                let a: EditRef = arg(&args)?;
                out(self.edit_message(a.message, &a.text, &a.new_text)?)
            }
            "set_model" => out(self.set_model(&arg::<ModelArg>(&args)?.model)?),
            "provider_models" => {
                let a: ProviderModels = arg(&args)?;
                self.provider_models(&a.provider, a.refresh)
            }
            "save_provider" => {
                let info = self.save_provider(arg(&args)?)?;
                self.push_settings_everywhere();
                out(info)
            }
            "remove_provider" => {
                let info = self.remove_provider(&arg::<ProviderModels>(&args)?.provider)?;
                self.push_settings_everywhere();
                out(info)
            }
            "test_provider" => self.test_provider(arg(&args)?),
            "check_model" => {
                let a: CheckModel = arg(&args)?;
                self.check_model(&a.provider, &a.model)
            }
            "list_skills" => self.list_skills(),
            "slash_commands" => self.slash_commands(),
            "set_permission" => out(self.set_permission(&arg::<Mode>(&args)?.mode)?),
            "session_activity" => out(self.session_activity()?),
            "session_spend" => out(self.session_spend()?),
            "memory_file" => {
                #[derive(Deserialize)]
                struct A {
                    path: String,
                }
                out(self.memory_file(&arg::<A>(&args)?.path)?)
            }
            "save_activity_file" => {
                #[derive(Deserialize)]
                struct A {
                    #[serde(default)]
                    memory: Option<String>,
                    #[serde(default)]
                    path: Option<String>,
                    text: String,
                }
                let a: A = arg(&args)?;
                out(self.save_activity_file(a.memory.as_deref(), a.path.as_deref(), &a.text)?)
            }
            "list_workbenches" => out(self.list_workbenches()),
            "install_workbench" => {
                let a: InstallWorkbench = arg(&args)?;
                out(self.install_workbench(a.name.as_deref(), a.path.as_deref(), a.replace)?)
            }
            "uninstall_workbench" => out(self.uninstall_workbench(&arg::<Name>(&args)?.name)?),
            "session_workbenches" => out(self.session_workbench_list()?),
            "workbench_settings" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.workbench_settings(&a.action, a.args)
            }
            "project_mcp" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                let project = a.args.get("project").and_then(Value::as_str).map(str::to_string);
                let changes = matches!(a.action.as_str(), "add" | "remove");
                let v = self.project_mcp(&a.action, a.args)?;
                // A project on an SSH host keeps its MCP servers in step there.
                if changes {
                    self.sync_hosts_in_background(project);
                }
                Ok(v)
            }
            "plugin_market" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                let project = a.args.get("project").and_then(Value::as_str).map(str::to_string);
                let changes = match a.action.as_str() {
                    "install" | "remove_from_project" => project.is_some(),
                    "uninstall" => true,
                    _ => false,
                };
                let v = self.plugin_market(&a.action, a.args)?;
                // A project on an SSH host keeps its plugins in step there.
                if changes {
                    self.sync_hosts_in_background(if a.action == "uninstall" { None } else { project });
                }
                Ok(v)
            }
            "hosts" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.hosts(&a.action, a.args)
            }
            "schedules" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.schedules(&a.action, a.args)
            }
            "review" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.review(&a.action, a.args)
            }
            "files" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.files(&a.action, a.args)
            }
            "library" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.library(&a.action, a.args)
            }
            "experiments" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.experiments(&a.action, a.args)
            }
            "paper" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.paper(&a.action, a.args)
            }
            "studio" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.studio(&a.action, a.args)
            }
            "security" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.security(&a.action, a.args)
            }
            "artifacts" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.artifacts(&a.action, a.args)
            }
            "project_page" => {
                #[derive(Deserialize)]
                struct A {
                    action: String,
                    #[serde(default)]
                    args: Value,
                }
                let a: A = arg(&args)?;
                self.project_page(&a.action, a.args)
            }
            "workbench_panel" => {
                let a: PanelArgs = arg(&args)?;
                out(self.workbench_panel(&a.workbench, &a.panel)?)
            }
            "compact" => out(self.compact()?),
            "interrupt" => out(self.interrupt()?),
            "answer_approval" => {
                let a: Answer = arg(&args)?;
                out(self.answer_approval(a.worker, a.allow)?)
            }
            "hook_stats" => {
                let a: ReplyRef = arg(&args)?;
                out(self.hook_stats(&a.session_id, &a.reply_key)?)
            }
            "fork_session" => {
                let a: ReplyRef = arg(&args)?;
                out(self.fork_session(&a.session_id, a.turn, &a.reply_key)?)
            }
            "fork_copy" => out(self.fork_copy(&arg::<SessionRef>(&args)?.session_id)?),
            "fork_before_message" => {
                let a: MessageRef = arg(&args)?;
                out(self.fork_before_message(&a.session_id, a.message, &a.text)?)
            }
            "list_bookmarks" => out(self.list_bookmarks()?),
            "add_bookmark" => {
                let a: NewBookmark = arg(&args)?;
                out(self.add_bookmark(&a.session_id, a.turn, &a.text, &a.message)?)
            }
            "remove_bookmark" => out(self.remove_bookmark(&arg::<Id>(&args)?.id)?),
            "review_threads" => {
                let a: ReviewQuery = arg(&args)?;
                out(self.review_threads(a.workdir.as_deref(), a.diff.as_ref(), a.include_resolved)?)
            }
            "review_add" => {
                #[derive(Deserialize)]
                struct A {
                    #[serde(default)]
                    workdir: Option<String>,
                    anchor: Anchor,
                    body: String,
                }
                let a: A = arg(&args)?;
                out(self.review_add(a.workdir.as_deref(), a.anchor, &a.body)?)
            }
            "review_reply" => {
                let a: ReviewComment = arg(&args)?;
                out(self.review_reply(a.workdir.as_deref(), &a.thread, &a.body)?)
            }
            "review_edit" => {
                let a: ReviewComment = arg(&args)?;
                out(self.review_edit(a.workdir.as_deref(), &a.thread, a.comment.as_deref().unwrap_or(""), &a.body)?)
            }
            "review_delete" => {
                let a: ReviewComment = arg(&args)?;
                out(self.review_delete(a.workdir.as_deref(), &a.thread, a.comment.as_deref().unwrap_or(""))?)
            }
            "review_resolve" => {
                #[derive(Deserialize)]
                struct A {
                    #[serde(default)]
                    workdir: Option<String>,
                    thread: String,
                    resolved: bool,
                }
                let a: A = arg(&args)?;
                out(self.review_resolve(a.workdir.as_deref(), &a.thread, a.resolved)?)
            }
            "review_send" => {
                #[derive(Deserialize)]
                struct A {
                    #[serde(default)]
                    workdir: Option<String>,
                    #[serde(default)]
                    threads: Option<Vec<String>>,
                    #[serde(default)]
                    diff: Option<DiffRef>,
                }
                let a: A = arg(&args)?;
                out(self.review_send(a.workdir.as_deref(), a.threads.as_deref(), a.diff.as_ref())?)
            }
            "chatgpt_login" => out(self.chatgpt_login()?),
            "chatgpt_logout" => out(self.chatgpt_logout()?),
            "mcp_login" => out(self.mcp_login(&arg::<Server>(&args)?.server)?),
            "mcp_logout" => out(self.mcp_logout(&arg::<Server>(&args)?.server)?),
            "mcp_retry" => out(self.mcp_retry(&arg::<Server>(&args)?.server)?),
            "terminal_open" => {
                let a: TermOpen = arg(&args)?;
                out(self.terminal_open(a.project.as_deref(), a.cols, a.rows, a.scrollback, a.charset.as_deref())?)
            }
            "terminal_write" => {
                let a: TermWrite = arg(&args)?;
                out(self.terminal_write(a.id, &a.data, a.charset.as_deref())?)
            }
            "terminal_resize" => {
                let a: TermSize = arg(&args)?;
                out(self.terminal_resize(a.id, a.cols, a.rows)?)
            }
            "terminal_close" => out(self.terminal_close(arg::<TermId>(&args)?.id)?),
            "terminal_list" => out(self.terminal_list()?),
            "terminal_buffer" => out(self.terminal_buffer(arg::<TermId>(&args)?.id)?),
            "browser_tabs" => out(crate::browsers::tabs(&arg::<BrowserSession>(&args)?.session)),
            "browser_open" => {
                let a: BrowserOpen = arg(&args)?;
                out(crate::browsers::open(a.session.as_deref(), a.key.as_deref(), a.project.as_deref(), a.url.as_deref())?)
            }
            "browser_close" => out(crate::browsers::close(&arg::<BrowserTab>(&args)?.tab)?),
            "browser_go" => {
                let a: BrowserGo = arg(&args)?;
                out(crate::browsers::go(&a.tab, &a.action, a.url.as_deref())?)
            }
            "browser_show" => {
                let a: BrowserShow = arg(&args)?;
                out(crate::browsers::show(&a.tab, a.width, a.height, a.scale.unwrap_or(1.0))?)
            }
            "browser_hide" => out(crate::browsers::hide(&arg::<BrowserTab>(&args)?.tab)?),
            "browser_input" => {
                let a: BrowserInput = arg(&args)?;
                out(crate::browsers::input(&a.tab, &a.kind, a.params)?)
            }
            "browser_adopt" => {
                let a: BrowserAdopt = arg(&args)?;
                out(crate::browsers::adopt(&a.key, &a.session)?)
            }
            "browser_control" => {
                let a: BrowserControl = arg(&args)?;
                out(crate::browsers::control(&a.tab, a.take)?)
            }
            "browser_dialog" => {
                let a: BrowserDialog = arg(&args)?;
                out(crate::browsers::dialog(&a.tab, a.accept, a.text.as_deref())?)
            }
            "browser_window" => {
                let a: BrowserWindow = arg(&args)?;
                out(crate::browsers::window(&a.tab, a.open)?)
            }
            "browser_data" => out(crate::browsers::data(arg::<BrowserProject>(&args)?.project.as_deref())?),
            "browser_clear" => out(crate::browsers::clear(arg::<BrowserProject>(&args)?.project.as_deref())?),
            // `leeway serve` can't open a file picker on the person's computer: the page's picker closes empty.
            "browser_choose_files" => {
                crate::browsers::choose_files(&arg::<BrowserTab>(&args)?.tab, None)?;
                Err("Choosing files for a page works in the desktop app.".into())
            }
            _ => Err(format!("unknown command {cmd:?}")),
        }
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

/// Where a skill's SKILL.md lives, as (kind, name): `yours` (~/.leeway/skills), `workbench`, `plugin` (installed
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
        assert_eq!(o(home.join("skills/a/SKILL.md")), ("yours", String::new()));
        assert_eq!(o(home.join("workbenches/dev/skills/a/SKILL.md")), ("workbench", "dev".into()));
        assert_eq!(o(home.join("installed-plugins/market/review/skills/a/SKILL.md")), ("plugin", "review@market".into()));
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
