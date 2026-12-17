//! The commands behind the window, the same for the desktop app (called through Tauri) and the web app (called over
//! the local HTTP server). One session is open at a time; it runs on its own thread (see [`crate::worker`]) and its
//! events go to the window through the `sink` the host gives.

use leeway_core::spend::SpendBook;
use crate::bookmarks::{self, Bookmark, Bookmarks};
use crate::history::Entry;
use crate::scheduler::Scheduler;
use crate::schedules::{self as sched, Schedules};
use crate::settings::{self, DesktopSettings, KeyStore};
use crate::terminals::{Buffer, TerminalInfo};
use crate::pool::{Open, Pool};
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

/// The usual registry: core parts, hooks in Claude Code's format from config.json, the built-in providers, the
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

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn home() -> PathBuf {
    leeway_core::config::home()
}

/// Leeway's model folder, where voice input keeps its models beside the others.
fn voice_models() -> PathBuf {
    home().join("models")
}

/// The person's home folder, for plugin sources given as a relative path.
/// The most one `artifacts part` gives: a player asks for a range at a time.
const ARTIFACT_PART: u64 = 4 << 20;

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
    /// The browser's Chrome: its download (`install`: state, version, progress).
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
    keys: Mutex<KeyStore>,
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
            let mut names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).filter(|n| added(n) && probe.provider_factory(n).is_some()).collect();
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

/// Bytes as base64, for the window (a PDF for its viewer).
fn b64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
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
            keys: Mutex::new(keys),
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
            on_host: Arc::new(crate::onhost::OnHost::default()),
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
                    model_count: if listed && discover { catalog::read_cache(&name).map(|(l, _)| l.len()) } else { None },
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
            let mut new = leeway_browser::sites::Settings::from_json(&b);
            let before = leeway_browser::sites::Settings::from_json(c.get("browser").unwrap_or(&Value::Null)).chrome;
            // A window that never heard the person's pick sends none: the pick stays.
            new.chrome = new.chrome.or(before);
            let v = new.to_json();
            if c.get("browser") != Some(&v) {
                c.insert("browser".into(), v);
                write_home_config(&c)?;
                crate::browsers::settings_changed();
            }
        }
        s.save(&home()).map_err(err)?;
        leeway_log::set_keep_days(s.logs.keep_days);
        s.logs.apply_traces();
        // Voice on downloads what it needs (in the background; the pane shows how it goes); off stops a download.
        let _ = leeway_voice::apply(&voice_models(), &s.voice);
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

    /// Sessions, newest first: those started in `workdir`, or all of them.
    pub fn list_sessions(&self, workdir: Option<String>, limit: Option<usize>) -> Vec<SessionRow> {
        self.query_sessions(SessionQuery { workdir, limit, ..SessionQuery::default() })
    }

    /// Sessions as `q` asks, pinned ones first, then newest first: archived ones are left out unless asked for.
    pub fn query_sessions(&self, q: SessionQuery) -> Vec<SessionRow> {
        let on_hosts = self.host_sessions(&q);
        let want = q.workdir.filter(|w| !w.trim().is_empty()).map(PathBuf::from).map(|p| p.canonicalize().unwrap_or(p));
        let store = Projects::load(&project::default_path()).unwrap_or_default();
        let mut found: Vec<_> = Session::list(&Session::root())
            .into_iter()
            .filter(|(_, m)| want.as_ref().is_none_or(|w| &m.cwd == w))
            .filter(|(_, m)| q.project.as_ref().is_none_or(|p| m.project.as_ref() == Some(p)))
            .filter(|(_, m)| q.include_archived || !store.is_archived(&m.session_id))
            .filter(|(_, m)| q.include_threads || m.thread_of.is_none())
            .collect();
        // Pinned sessions first; each part stays newest first (the sort is stable).
        found.sort_by_key(|(_, m)| !store.is_pinned(&m.session_id));
        let here: Vec<SessionRow> = found
            .into_iter()
            .take(q.limit.unwrap_or(200))
            .map(|(s, m)| SessionRow {
                threads: leeway_core::thread::Links::load(&s.dir).threads.len(),
                waiting: s.waiting().is_some() || leeway_core::thread::list(&s.dir).iter().any(|t| t.waiting.is_some()),
                running: s.is_running(),
                unseen: s.unseen(&m),
                archived: store.is_archived(&m.session_id),
                pinned: store.is_pinned(&m.session_id),
                view: store.view_of(&m.session_id).map(str::to_string),
                id: m.session_id,
                title: m.title,
                status: m.status,
                turns: m.meter.turn,
                cost: m.meter.cost_known.then_some(m.meter.cost_usd),
                cwd: m.cwd.display().to_string(),
                updated: m.updated,
                project: m.project,
                schedule: m.schedule,
                forked_from: m.forked_from,
            })
            .collect();
        if on_hosts.is_empty() {
            return here;
        }
        // The hosts' sessions go among this computer's: pinned first, then newest first.
        let mut all: Vec<SessionRow> = here.into_iter().chain(on_hosts).collect();
        all.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.updated.total_cmp(&a.updated)));
        all.truncate(q.limit.unwrap_or(200));
        all
    }

    // ---- projects ---------------------------------------------------------------------------------------------------

    /// Read `projects.json`, let `f` change it, and write it back if `f` succeeded.
    fn with_projects<T>(&self, f: impl FnOnce(&mut Projects) -> anyhow::Result<T>) -> Res<T> {
        let _held = self.projects.lock().map_err(err)?;
        let path = project::default_path();
        let mut store = Projects::load(&path).map_err(err)?;
        let out = f(&mut store).map_err(err)?;
        store.save(&path).map_err(err)?;
        Ok(out)
    }

    fn rows(&self, store: &Projects, projects: Vec<Project>) -> Vec<ProjectRow> {
        let sessions = Session::list(&Session::root());
        // The sessions of projects on connected hosts are the hosts' own; asked for once, all hosts at once.
        let on_hosts = if projects.iter().any(|p| !p.workdir.is_local()) {
            self.host_sessions(&SessionQuery {
                workdir: None,
                project: None,
                include_archived: true,
                include_threads: false,
                limit: Some(5000),
            })
        } else {
            Vec::new()
        };
        projects
            .into_iter()
            .map(|p| {
                if let Some(key) = p.workdir.machine() {
                    let offline = self.hosts.relay(&key).is_none();
                    let mine: Vec<_> = on_hosts.iter().filter(|r| r.project.as_ref() == Some(&p.id)).collect();
                    let archived = mine.iter().filter(|r| r.archived).count();
                    let newest = mine.iter().map(|r| r.updated).fold(p.updated, f64::max);
                    return ProjectRow {
                        chats: mine.len() - archived,
                        archived_chats: archived,
                        last_active: newest,
                        offline,
                        project: p,
                    };
                }
                let mine: Vec<_> =
                    sessions.iter().filter(|(_, m)| m.project.as_ref() == Some(&p.id) && m.thread_of.is_none()).collect();
                let archived = mine.iter().filter(|(_, m)| store.is_archived(&m.session_id)).count();
                let newest = mine.iter().map(|(_, m)| m.updated).fold(p.updated, f64::max);
                ProjectRow { chats: mine.len() - archived, archived_chats: archived, last_active: newest, offline: false, project: p }
            })
            .collect()
    }

    /// Every project, archived ones included: pinned first, then the most recently active.
    pub fn list_projects(&self) -> Res<Vec<ProjectRow>> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let mut rows = self.rows(&store, store.projects.clone());
        rows.sort_by(|a, b| {
            b.project.pinned.cmp(&a.project.pinned).then(b.last_active.partial_cmp(&a.last_active).unwrap_or(std::cmp::Ordering::Equal))
        });
        Ok(rows)
    }

    fn row(&self, p: Project) -> Res<ProjectRow> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        self.rows(&store, vec![p]).pop().ok_or_else(|| "no project".to_string())
    }

    /// Add a project: a name, its working folder and its source folders.
    pub fn create_project(&self, draft: Draft) -> Res<ProjectRow> {
        let p = self.with_projects(|s| s.create(draft))?;
        self.hosts.sync(&self.host_targets());
        self.row(p)
    }

    /// The project already in folder `folder`, which a new project there would clash with: this computer's own
    /// (`{"here": row}`), or, for a folder on a connected host, the host's own project there that none of this
    /// computer's projects is (`{"there": {name, description, workbench}}`). Null: none, or the folder isn't one yet.
    pub fn project_at(&self, folder: Folder) -> Res<Value> {
        let Ok(folder) = folder.checked() else {
            return Ok(Value::Null);
        };
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let Folder::Ssh { path, .. } = &folder else {
            return match store.at_folder(&folder) {
                Some(p) => Ok(json!({"here": self.row(p.clone())?})),
                None => Ok(Value::Null),
            };
        };
        let key = folder.machine().unwrap_or_default();
        let relay = self.hosts.relay(&key);
        // `~/app` and `/home/me/app` are one folder when the host says where home is.
        let full = |p: &str| relay.as_deref().map_or_else(|| p.to_string(), |r| Backend::host_path(r, p));
        let want = full(path);
        let mine = store.projects.iter().find(|p| {
            p.kind.is_project()
                && !p.archived
                && p.workdir.machine().as_deref() == Some(key.as_str())
                && matches!(&p.workdir, Folder::Ssh { path, .. } if full(path) == want)
        });
        if let Some(p) = mine {
            return Ok(json!({"here": self.row(p.clone())?}));
        }
        let Some(relay) = relay else {
            return Ok(Value::Null);
        };
        let rows = relay.call("list_projects", json!({}), Duration::from_secs(10))?;
        let theirs = rows.as_array().into_iter().flatten().find(|r| {
            r["workdir"]["kind"] == "local"
                && r["workdir"]["path"].as_str() == Some(want.as_str())
                && r["archived"] != true
                && r["kind"].as_str().unwrap_or("project") == "project"
        });
        Ok(match theirs {
            Some(r) => json!({"there": {"name": r["name"], "description": r.get("description").cloned().unwrap_or(json!("")), "workbench": r["workbench"]}}),
            None => Value::Null,
        })
    }

    /// Rename, move, pin or archive a project; fields left out stay as they are.
    pub fn update_project(&self, id: &str, edit: Edit) -> Res<ProjectRow> {
        let p = self.with_projects(|s| s.update(id, edit))?;
        self.hosts.sync(&self.host_targets());
        self.row(p)
    }

    /// The network a project's commands get when the sandbox is on, for the project page: whether the sandbox is
    /// on, Settings' network, the project's own (None: Settings'), the sites its workbench keeps them to (or why they
    /// can't be read), and what that comes to.
    pub fn project_network(&self, id: &str) -> Res<Value> {
        use leeway_core::sandbox;
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = store.find(id).map_err(err)?.clone();
        let mut config = Config::default();
        p.apply(&mut config);
        let app = sandbox::policy(&config).effective();
        let limits: Vec<Arc<dyn sandbox::NetLimit>> = p
            .workbench
            .as_deref()
            .and_then(|w| catalog().find(w))
            .and_then(Result::ok)
            .and_then(|i| i.workbench.net_limit())
            .into_iter()
            .collect();
        let limit = limits.first().map(|l| match l.sites(&p.id) {
            Ok(sites) => json!({"sites": sites}),
            Err(e) => json!({"error": e}),
        });
        let effective = sandbox::effective(&config, &limits);
        Ok(json!({
            "sandbox": app.enabled,
            "app": app.network,
            "project": p.network,
            "limit": limit,
            "effective": effective.network,
        }))
    }

    /// Take a project off the list. Its sessions stay, without a project. A bot's `bot.json` goes with it.
    pub fn remove_project(&self, id: &str) -> Res<()> {
        let p = self.with_projects(|s| s.remove(id))?;
        if p.is_bot() {
            bot::forget(&p);
            // When it was the primary bot, the first of the others made becomes it.
            if let Ok(store) = Projects::load(&project::default_path()) {
                if let Err(e) = bot::settle_primary(&store) {
                    tracing::warn!("settling the primary bot: {e:#}");
                }
            }
            // Its routines go with it.
            if Schedules::update(&sched::default_path(), |all| Ok(all.remove_bot(&p.id))).unwrap_or(0) > 0 {
                (self.sink)(json!({"kind": "schedules"}));
            }
        }
        crate::browsers::forget_project(id);
        Ok(())
    }

    // ---- bots -------------------------------------------------------------------------------------------------------

    fn bot_rows(&self, store: &Projects, projects: Vec<Project>) -> Vec<BotRow> {
        self.rows(store, projects)
            .into_iter()
            .map(|row| {
                let b = bot::Bot::load(&row.project).unwrap_or_default();
                // A chat deleted here, or with its folder gone, is no chat: the window would keep asking for it.
                // (One on an SSH host is the host's to know.)
                let local = row.project.workdir.is_local();
                let chat = b.chat.filter(|sid| !local || Session::find_exact(&Session::root(), sid).is_some());
                BotRow {
                    row,
                    picture: b.picture,
                    purpose: b.purpose,
                    chat,
                    dismissed: b.dismissed,
                    permissions: b.permissions,
                    paused: b.paused,
                    primary: b.primary,
                }
            })
            .collect()
    }

    /// Every bot, in the order they were made. Once there is a bot, one is the primary bot.
    pub fn list_bots(&self) -> Res<Vec<BotRow>> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        bot::settle_primary(&store).map_err(err)?;
        let bots = store.projects.iter().filter(|p| p.is_bot()).cloned().collect();
        Ok(self.bot_rows(&store, bots))
    }

    /// One bot, by id or name.
    pub fn get_bot(&self, id: &str) -> Res<BotRow> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = bot::find(&store, id).map_err(err)?.clone();
        self.bot_rows(&store, vec![p]).pop().ok_or_else(|| "no bot".to_string())
    }

    /// Add a bot: its name, purpose and picture, its home folder (made if missing), workbench and model.
    /// The bot starts at once: its chat is made and it greets the person (see [`Backend::bot_chat`]).
    pub fn create_bot(&self, draft: BotDraft) -> Res<BotRow> {
        if matches!(draft.workdir, Some(Folder::Ssh { .. })) {
            return self.create_bot_on_host(draft);
        }
        let (p, _) = self.with_projects(|s| bot::create(s, draft))?;
        if let Err(e) = self.bot_chat(&p.id) {
            tracing::warn!(bot = %p.id, "could not start the bot's chat: {e}");
        }
        self.sync_host_bots();
        self.get_bot(&p.id)
    }

    /// The bot's Settings: its name, purpose, picture, permission setting, model, or pausing it. A new permission
    /// setting reaches its sessions that are running from their next tool call; a new model, its new sessions.
    pub fn update_bot(&self, id: &str, e: bot::BotEdit) -> Res<BotRow> {
        let perm = e.permissions;
        let (p, _) = self.with_projects(|s| bot::edit(s, id, e))?;
        if let Some(perm) = perm {
            self.pool.set_project_mode(&p.id, perm.mode());
        }
        // The hosts' copies, this one's or others' (their list of the other bots), follow.
        self.sync_host_bots();
        (self.sink)(json!({"kind": "schedules"}));
        self.get_bot(&p.id)
    }

    /// The id of a bot's one chat. A bot without one (or whose chat was deleted) gets a new one, which starts in the
    /// background with the bot's greeting, so the chat has the bot's first message when the person opens it.
    pub fn bot_chat(&self, id: &str) -> Res<String> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = bot::find(&store, id).map_err(err)?.clone();
        let mut b = bot::Bot::load(&p).map_err(err)?;
        if !p.workdir.is_local() {
            return self.bot_chat_on_host(&p, b);
        }
        if let Some(sid) = b.chat.as_deref().filter(|sid| Session::find_exact(&Session::root(), sid).is_some()) {
            return Ok(sid.to_string());
        }
        let path = p.workdir.local_path().ok_or("the bot is on another computer")?;
        let dir = check_dir(&path.display().to_string()).map_err(|e| format!("{}: {e}", p.name))?;
        let mut config = self.new_config(&DesktopSettings::load(&home()), &dir).map_err(err)?;
        config.source_dirs = p.source_dirs();
        p.apply(&mut config);
        catalog().settle(&mut config, p.workbench.as_deref());
        if let Some(m) = p.model.as_deref() {
            self.use_project_model(&mut config, &dir, m);
        }
        let session = Session::create_with(&Session::root(), &dir, &config, true).map_err(err)?;
        let meta = session.load_meta().map_err(err)?;
        let sid = meta.session_id.clone();
        session
            .save_meta(&leeway_core::session::Meta {
                project: Some(p.id.clone()),
                title: Some(p.name.clone()),
                title_by: TitleSource::Person,
                ..meta
            })
            .map_err(err)?;
        b.chat = Some(sid.clone());
        b.save(&p).map_err(err)?;
        if let Err(e) = self.pool.deliver(&sid, Cmd::Introduce) {
            tracing::warn!(bot = %p.id, "could not start the bot's greeting: {e:#}");
        }
        Ok(sid)
    }

    /// Take a bot off the list. Its home folder, memory and chats stay.
    /// The person dismissed a routine the bot suggested in its chat: remember it by `key`, so the suggestion stays
    /// dismissed.
    pub fn dismiss_suggestion(&self, id: &str, key: &str) -> Res<BotRow> {
        let key: String = key.trim().chars().take(80).collect();
        if key.is_empty() {
            return Err("dismiss needs the suggestion's key".into());
        }
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = bot::find(&store, id).map_err(err)?.clone();
        let mut b = bot::Bot::load(&p).map_err(err)?;
        if !b.dismissed.contains(&key) {
            b.dismissed.push(key);
            let cut = b.dismissed.len().saturating_sub(100);
            b.dismissed.drain(..cut);
            b.save(&p).map_err(err)?;
        }
        self.get_bot(&p.id)
    }

    pub fn remove_bot(&self, id: &str) -> Res<()> {
        let p = {
            let store = Projects::load(&project::default_path()).map_err(err)?;
            bot::find(&store, id).map_err(err)?.clone()
        };
        self.remove_bot_on_host(&p);
        self.remove_project(&p.id)?;
        self.sync_host_bots();
        Ok(())
    }

    /// Archive every session in a project. Returns how many were archived.
    pub fn archive_project_chats(&self, id: &str) -> Res<usize> {
        let ids: Vec<String> = Session::list(&Session::root())
            .into_iter()
            .filter(|(_, m)| m.project.as_deref() == Some(id))
            .map(|(_, m)| m.session_id)
            .collect();
        self.with_projects(|s| {
            s.get(id).ok_or_else(|| anyhow::anyhow!("no project {id:?}"))?;
            Ok(s.set_archived(ids.iter().map(String::as_str), true))
        })
    }

    /// Archive or bring back several sessions. Returns how many changed; ids that match no session are skipped.
    pub fn archive_sessions(&self, ids: &[String], archived: bool) -> Res<usize> {
        let root = Session::root();
        let sids: Vec<String> = ids
            .iter()
            .filter_map(|id| Session::find(&root, id.trim()).ok())
            .filter_map(|s| s.load_meta().ok().map(|m| m.session_id))
            .collect();
        self.with_projects(|s| Ok(s.set_archived(sids.iter().map(String::as_str), archived)))
    }

    /// Delete several sessions for good, one by one as `delete_session` does; a session that can't be deleted (a
    /// turn still running in it, say) is listed with why, and the rest are still deleted.
    pub fn delete_sessions(&self, ids: &[String]) -> Res<Deleted> {
        let mut out = Deleted::default();
        for id in ids {
            match self.delete_session(id) {
                Ok(()) => out.deleted.push(id.clone()),
                Err(e) => out.failed.push((id.clone(), e)),
            }
        }
        Ok(out)
    }

    // ---- sections ---------------------------------------------------------------------------------------------------

    /// The sidebar's sections, in the order they are shown.
    pub fn list_sections(&self) -> Res<Vec<Section>> {
        Ok(Projects::load(&project::default_path()).map_err(err)?.sections)
    }

    /// Add a section at the bottom.
    pub fn create_section(&self, name: &str) -> Res<Section> {
        self.with_projects(|s| s.create_section(name))
    }

    pub fn rename_section(&self, id: &str, name: &str) -> Res<Section> {
        self.with_projects(|s| s.rename_section(id, name))
    }

    /// Put a section at `to` in the list (0 is the top).
    pub fn move_section(&self, id: &str, to: usize) -> Res<()> {
        self.with_projects(|s| s.move_section(id, to))
    }

    /// Take a section off the list; its projects stay, without a section. Returns how many it held.
    pub fn remove_section(&self, id: &str) -> Res<usize> {
        self.with_projects(|s| s.remove_section(id))
    }

    fn open_session_id(&self) -> Option<String> {
        let open = self.pool.open.lock().ok()?;
        let id = open.as_ref()?.shared.session_id.lock().ok()?.clone();
        id
    }

    /// Archive sessions with no activity for `days` days, other than the open one. 0 archives nothing. Returns how
    /// many were archived. A session brought back from the archive is archived again only after another quiet spell,
    /// because opening it counts as activity.
    pub fn archive_inactive(&self, days: u32) -> Res<usize> {
        if days == 0 {
            return Ok(0);
        }
        let cutoff = leeway_core::util::now() - f64::from(days) * 86_400.0;
        let open = self.open_session_id();
        let ids: Vec<String> = Session::list(&Session::root())
            .into_iter()
            .filter(|(_, m)| m.updated < cutoff && Some(&m.session_id) != open.as_ref())
            .map(|(_, m)| m.session_id)
            .collect();
        if ids.is_empty() {
            return Ok(0);
        }
        self.with_projects(|s| Ok(s.set_archived(ids.iter().map(String::as_str), true)))
    }

    /// Archive a session, or bring it back.
    pub fn archive_session(&self, id: &str, archived: bool) -> Res<bool> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "archive_session", json!({"id": id, "archived": archived})));
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let sid = session.load_meta().map_err(err)?.session_id;
        self.with_projects(|s| Ok(s.set_archived([sid.as_str()], archived) > 0))
    }

    /// Give a session a title of the person's own. It replaces the stand-in or the model's title and is never
    /// replaced by a generated one; an open session keeps it too, also when renamed mid-turn. Returns the title as
    /// kept (spaces tidied).
    pub fn rename_session(&self, id: &str, title: &str) -> Res<String> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "rename_session", json!({"id": id, "title": title})));
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let meta = session.rename(title).map_err(err)?;
        Ok(meta.title.unwrap_or_default())
    }

    /// Pin a session to the top of the lists, or unpin it.
    pub fn pin_session(&self, id: &str, pinned: bool) -> Res<bool> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "pin_session", json!({"id": id, "pinned": pinned})));
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let sid = session.load_meta().map_err(err)?.session_id;
        self.with_projects(|s| Ok(s.set_pinned(&sid, pinned)))
    }

    /// Keep a transcript view (`normal`, `thinking` or `verbose`) for one session; None or `default` goes back to
    /// the default in Settings > Session.
    pub fn set_session_view(&self, id: &str, view: Option<&str>) -> Res<()> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "set_session_view", json!({"id": id, "view": view})));
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let sid = session.load_meta().map_err(err)?.session_id;
        let view = view.filter(|v| !v.is_empty() && *v != "default");
        self.with_projects(|s| s.set_view(&sid, view))
    }

    /// The ids of the sessions with a turn running now, whoever runs them: the window polls this to notice runs it
    /// didn't start (and their ends) without reading every session's details.
    pub fn running_sessions(&self) -> Vec<String> {
        let mut ids = Session::running(&Session::root());
        ids.extend(self.host_running());
        ids
    }

    /// How many sessions have a turn running in this program (not other programs): a relay whose app has gone
    /// waits for these before it ends (see [`crate::relay::drain`]).
    pub fn turns_running_here(&self) -> usize {
        self.pool.turns_running()
    }

    /// Stop the turns of this program that wait for the person's yes, answering no; returns how many. A relay whose
    /// app has gone does this, since nobody can answer them.
    pub fn stop_waiting_turns(&self) -> usize {
        self.pool.stop_waiting()
    }

    /// The person is looking at the session: a turn that ended before now is no longer news. Kept in the session's
    /// folder (`.state/seen`), so it lasts across restarts and is the same in the desktop app and `leeway serve`.
    pub fn mark_seen(&self, id: &str) -> Res<()> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "mark_seen", json!({"id": id})));
        }
        Session::find(&Session::root(), id.trim()).map_err(err)?.mark_seen().map_err(err)?;
        // What a bot sent from this chat or task is read too.
        let path = crate::notifications::default_path();
        if path.exists() {
            let id = id.trim().to_string();
            let _ = crate::notifications::Store::update(&path, |s| {
                s.mark_session_read(&id);
                Ok(())
            });
        }
        Ok(())
    }

    /// Delete a session for good: its folder (transcript, logs, undo history) and what the app kept about it. The
    /// files the agent changed in the working folder stay as they are. The open session can be deleted when no turn
    /// is running; it is closed first. The window asks before calling this.
    pub fn delete_session(&self, id: &str) -> Res<()> {
        if let Some(key) = self.session_on_host(id) {
            self.host_call(&key, "delete_session", json!({"id": id}))?;
            self.forget_bot_chat(id.trim());
            self.forget_notifications(id.trim());
            return Ok(());
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let sid = session.load_meta().map_err(err)?.session_id;
        // Every worker of the session is let go first: the one shown, one in the background (a bot's chat after a
        // routine's report woke it, say) and those let go a moment ago whose threads are still ending. A session
        // just opened may still be starting its agent, which writes into the folder; only once each thread has
        // ended is the folder removed.
        let workers = self.pool.let_go(&sid)?;
        let until = std::time::Instant::now() + Duration::from_secs(60);
        for shared in &workers {
            while !shared.ended.load(Ordering::SeqCst) && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        std::fs::remove_dir_all(&session.dir).map_err(|e| format!("could not delete {}: {e}", session.dir.display()))?;
        self.with_projects(|s| {
            s.forget_session(&sid);
            Ok(())
        })?;
        self.forget_bot_chat(&sid);
        self.forget_notifications(&sid);
        Ok(())
    }

    /// Drop the bots' notifications from a deleted session (see [`crate::notifications::Store::forget_session`]).
    fn forget_notifications(&self, sid: &str) {
        let path = crate::notifications::default_path();
        if !path.exists() {
            return;
        }
        if let Err(e) = crate::notifications::Store::update(&path, |s| Ok(s.forget_session(sid))) {
            tracing::warn!("could not drop the deleted chat's notifications: {e:#}");
        }
    }

    /// A deleted session was a bot's one chat: the bot has no chat now, so the window stops asking for the old one,
    /// and the bot gets a new chat the next time it is opened (see [`Backend::bot_chat`]).
    fn forget_bot_chat(&self, sid: &str) {
        let Ok(store) = Projects::load(&project::default_path()) else { return };
        for p in store.projects.iter().filter(|p| p.is_bot()) {
            let Ok(mut b) = bot::Bot::load(p) else { continue };
            if b.chat.as_deref() == Some(sid) {
                b.chat = None;
                if let Err(e) = b.save(p) {
                    tracing::warn!(bot = %p.id, "could not forget the bot's deleted chat: {e:#}");
                }
            }
        }
    }

    /// Open a session in the window: `start` gets the registry its worker uses. The session open before keeps
    /// running in the background while its turn runs (see [`Pool::show`]).
    fn install(&self, start: impl FnOnce(&RegistryFn) -> Res<(Start, Opened)>) -> Res<Opened> {
        let (id, shared) = self.pool.shared();
        let make = self.pool.registry_fn(shared.clone());
        let (st, mut opened) = start(&make)?;
        let config = Box::new(match &st {
            Start::New { config, .. } => (**config).clone(),
            Start::Resume(agent) => agent.config.clone(),
            Start::Open { config, .. } => (**config).clone(),
        });
        opened.worker = id;
        // A bot's chats follow the bot's permission setting.
        if let Some(m) = crate::pool::bot_mode(config.project.as_deref()) {
            *shared.mode.lock().map_err(err)? = Some(m);
        }
        opened.permission = shared.mode().as_str().to_string();
        *shared.session_id.lock().map_err(err)? = opened.session_id.clone();
        shared.starting.store(matches!(st, Start::Open { .. }), Ordering::SeqCst);
        let tx = worker::spawn(st, shared.clone(), make);
        self.shown_here();
        self.pool.show(Open {
            id,
            tx,
            shared,
            workdir: PathBuf::from(&opened.workdir),
            sources: opened.source_dirs.iter().map(PathBuf::from).collect(),
            workbenches: opened.workbenches.clone(),
            project: opened.project.clone(),
            config,
        });
        Ok(opened)
    }

    /// Start a new session in `workdir`, or in a project's working folder with its source folders. Nothing is
    /// written until the first message is sent.
    pub fn new_session(&self, workdir: &str, project: Option<&str>) -> Res<Opened> {
        let project = match project.filter(|p| !p.trim().is_empty()) {
            Some(id) => Some(Projects::load(&project::default_path()).map_err(err)?.find(id).map_err(err)?.clone()),
            None => None,
        };
        if let Some(p) = project.as_ref().filter(|p| !p.workdir.is_local()) {
            return self.new_session_on_host(p);
        }
        let dir = match &project {
            Some(p) => {
                let path = p.workdir.local_path().ok_or("the project's folder is on another computer")?;
                check_dir(&path.display().to_string()).map_err(|e| format!("{}: {e}", p.name))?
            }
            None => check_dir(workdir)?,
        };
        let mut s = DesktopSettings::load(&home());
        s.last_workdir = Some(dir.clone());
        s.save(&home()).map_err(err)?;
        let mut config = self.new_config(&s, &dir).map_err(err)?;
        if let Some(p) = &project {
            config.source_dirs = p.source_dirs();
            p.apply(&mut config);
        }
        catalog().settle(&mut config, project.as_ref().and_then(|p| p.workbench.as_deref()));
        if let Some(m) = project.as_ref().and_then(|p| p.model.as_deref()) {
            self.use_project_model(&mut config, &dir, m);
        }
        let workbenches = config.workbenches.clone().unwrap_or_default();
        let project = project.map(|p| p.id);
        let mut preview = self.preview_activity(&config, &dir);
        if let Some(v) = preview.as_mut() {
            worker::add_session_info(v, None, None, None, project.as_deref(), None);
        }
        let opened = self.install(|_| {
            let opened = Opened {
                worker: 0,
                session_id: None,
                title: None,
                workdir: dir.display().to_string(),
                provider: config.provider.clone(),
                model: config.model.clone(),
                history: vec![],
                meter: String::new(),
                transcript: None,
                project: project.clone(),
                title_by: TitleSource::Task,
                pinned: false,
                archived: false,
                view: None,
                workbenches,
                models: self.model_choices(&config.provider, &config.model, &dir),
                source_dirs: config.source_dirs.iter().map(|d| d.display().to_string()).collect(),
                permission: String::new(),
                forked_from: None,
                thread_of: None,
                busy: false,
                asking: None,
                plan: None,
            };
            Ok((Start::New { config: Box::new(config), workdir: dir, project }, opened))
        })?;
        if let Some(open) = self.pool.open.lock().map_err(err)?.as_ref() {
            *open.shared.activity.lock().map_err(err)? = preview;
        }
        Ok(opened)
    }

    /// What a new session's first message would hold, before it is sent. MCP servers start with the first message,
    /// so their tools are not counted yet; the report says so.
    fn preview_activity(&self, config: &Config, dir: &Path) -> Option<Value> {
        use leeway_core::activity::{self, Inputs};
        let registry = (self.registry)(config, dir, Use::Probe).ok()?;
        let tools = activity::tools_of(&registry);
        let names: Vec<String> = tools.iter().map(|t| t.spec.name.clone()).collect();
        let prompt = format!("{}{}", leeway_core::DEFAULT_PROMPT, leeway_core::INTERACTIVE_NOTE)
            .replace("{transcript_path}", &Session::root().join("<new session>").join("transcript.json").display().to_string())
            .replace("{image_part}", leeway_core::IMAGE_PART)
            .replace("{tool_names}", &names.join(", "));
        let meter = leeway_core::meter::Meter::default();
        let mut a = activity::build(Inputs {
            session_id: None,
            config,
            workdir: dir,
            prompt: &prompt,
            tools,
            mcp_texts: activity::mcp_texts_of(&registry),
            context_block: leeway_core::agent::context_block(config, dir, &registry),
            items: &[],
            meter: &meter,
            memory: &[],
            cap: leeway_core::compaction::cap(config, SpendBook::default_book().limits().context_tokens),
        });
        let servers = mcp_servers(config, dir).len();
        if servers > 0 {
            a.note = Some(format!(
                "{servers} MCP server{} start{} with the first message, so {} tools are not counted yet.",
                if servers == 1 { "" } else { "s" },
                if servers == 1 { "s" } else { "" },
                if servers == 1 { "its" } else { "their" }
            ));
        }
        serde_json::to_value(a).ok()
    }

    /// The open session's activity report (see [`leeway_core::activity`]): its instruction files, memory, folders
    /// and context use. Updated after every turn; the window also hears each update as an `activity` event.
    pub fn session_activity(&self) -> Res<Value> {
        if let Some(r) = self.open_host_call("session_activity", json!({})) {
            return on_host::typed(r);
        }
        let shared = self.pool.open.lock().map_err(err)?.as_ref().ok_or("no session is open")?.shared.clone();
        // A session just opened has its report once its agent has started.
        let until = std::time::Instant::now() + Duration::from_secs(60);
        while shared.starting.load(Ordering::SeqCst) && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        let a = shared.activity.lock().map_err(err)?;
        Ok(a.clone().unwrap_or(Value::Null))
    }

    /// What the open session has spent and where it stands against the spend limits in force now (see
    /// [`leeway_core::spend`]), for the header after the limits change. During a turn the window hears each update as
    /// a `spend` event; this reads the meter saved with the session, so it can lag a turn's last calls. Threads count, as they do against the limit.
    pub fn session_spend(&self) -> Res<leeway_core::spend::SpendReport> {
        if let Some(r) = self.open_host_call("session_spend", json!({})) {
            return on_host::typed(r);
        }
        let id = match self.pool.open.lock().map_err(err)?.as_ref() {
            Some(open) => open.shared.session_id.lock().map_err(err)?.clone(),
            None => None,
        };
        let meter = id
            .and_then(|id| Session::find_exact(&Session::root(), &id))
            .and_then(|s| s.load_meta().ok().map(|m| leeway_core::agent::family_meter(&s.dir, &m)))
            .unwrap_or_default();
        Ok(SpendBook::default_book().report(&meter))
    }

    /// The whole text of one file in the open session's memory folder, by its path inside the folder, for the
    /// activity panel's file view (the report itself carries only short files' text).
    pub fn memory_file(&self, path: &str) -> Res<String> {
        if let Some(r) = self.open_host_call("memory_file", json!({"path": path})) {
            return on_host::typed(r);
        }
        let activity = self.session_activity()?;
        let dir = activity["memory"]["dir"].as_str().filter(|d| !d.is_empty()).ok_or_else(|| "memory is off for this session".to_string())?;
        leeway_core::activity::read_memory_file(Path::new(dir), path)
    }

    /// Save the user's edit of a file the activity panel shows: a file already in the open session's memory folder
    /// (`memory`, its path inside the folder) or one of the instruction files the session was sent (`path`, exactly
    /// as the report names it). Nothing else may be written, and no file is created. A memory file's new size goes
    /// into the report straight away; an instruction file's entry stays as the session was sent it, since the new
    /// text only reaches sessions that start after the edit.
    pub fn save_activity_file(&self, memory: Option<&str>, path: Option<&str>, text: &str) -> Res<()> {
        if let Some(r) = self.open_host_call("save_activity_file", json!({"memory": memory, "path": path, "text": text})) {
            return r.map(|_| ());
        }
        let activity = self.session_activity()?;
        if let Some(rel) = memory.filter(|m| !m.is_empty()) {
            let dir = activity["memory"]["dir"].as_str().filter(|d| !d.is_empty()).ok_or_else(|| "memory is off for this session".to_string())?;
            leeway_core::activity::write_memory_file(Path::new(dir), rel, text)?;
            let files = serde_json::to_value(leeway_core::activity::memory_files(Path::new(dir))).map_err(err)?;
            if let Some(open) = self.pool.open.lock().map_err(err)?.as_ref() {
                if let Some(a) = open.shared.activity.lock().map_err(err)?.as_mut() {
                    a["memory"]["files"] = files;
                }
            }
            return Ok(());
        }
        let path = path.map(str::trim).filter(|p| !p.is_empty()).ok_or("no file given")?;
        let sent = activity["instructions"].as_array().into_iter().flatten().any(|f| f["path"].as_str() == Some(path));
        if !sent {
            return Err(format!("{path} is not one of this session's instruction files"));
        }
        let meta = std::fs::metadata(path).map_err(|_| format!("{path} is no longer there"))?;
        if !meta.is_file() {
            return Err(format!("{path} is not a file"));
        }
        if text.len() as u64 > leeway_core::activity::FULL_TEXT_BYTES {
            return Err(format!("the new text of {path} is too large to save here"));
        }
        std::fs::write(path, text).map_err(|e| format!("{path}: {e}"))
    }

    /// Show one of the open session's folders in the file manager (see [`crate::reveal`]). Desktop only: it is not
    /// among [`Backend::call`]'s commands, so the web app's server can't be asked for it.
    pub fn open_folder(&self, path: &str) -> Res<()> {
        let activity = self.session_activity()?;
        let dir = crate::reveal::allowed(&activity, path)?;
        crate::reveal::open(&dir)
    }

    /// Open one of a project's own folders (its working folder or a source folder) in the file manager, from the
    /// project's page. Only those exact folders may be opened, as `open_folder` allows only the open session's.
    pub fn open_project_folder(&self, id: &str, path: &str) -> Res<()> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = store.get(id).ok_or_else(|| format!("no project {id:?}"))?;
        let want = std::fs::canonicalize(path.trim()).map_err(|_| format!("{path} doesn't exist"))?;
        let mine = std::iter::once(&p.workdir)
            .chain(&p.sources)
            .filter_map(|f| f.local_path())
            .filter_map(|f| std::fs::canonicalize(f).ok())
            .any(|f| f == want);
        if !mine || !want.is_dir() {
            return Err(format!("{path} is not one of {}'s folders", p.name));
        }
        crate::reveal::open(&want)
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

    /// The open session's folders: its working folder, then its source folders. The review panel reads only these.
    pub(crate) fn session_folders(&self) -> Res<Vec<PathBuf>> {
        let open = self.pool.open.lock().map_err(err)?;
        let open = open.as_ref().ok_or("no session is open")?;
        let mut out = vec![open.workdir.clone()];
        out.extend(open.sources.iter().filter(|s| **s != open.workdir).cloned());
        Ok(out)
    }

    /// The Dev workbench's review panel: branches, the files that differ between two sides and one file's diff.
    /// See [`crate::review`] for the actions.
    pub fn review(&self, action: &str, args: Value) -> Res<Value> {
        crate::review::run(self, action, &args)
    }

    /// The open session's folders for the Dev workbench's Files view (see [`crate::files`]): a project's own folders,
    /// on whichever computer they are, or the session's working folder and source folders.
    fn file_roots(&self) -> Res<Vec<crate::files::Root>> {
        let (workdir, project) = {
            let open = self.pool.open.lock().map_err(err)?;
            let open = open.as_ref().ok_or("no session is open")?;
            (open.workdir.clone(), open.project.clone())
        };
        let mut folders: Vec<(project::Folder, &str)> = vec![];
        if let Some(p) = project.and_then(|id| Projects::load(&project::default_path()).ok()?.get(&id).cloned()) {
            folders.push((p.workdir.clone(), "working"));
            folders.extend(p.sources.iter().map(|f| (f.clone(), "source")));
        } else {
            folders.push((project::Folder::local(workdir), "working"));
            let activity = self.session_activity().unwrap_or(Value::Null);
            for d in activity["source_dirs"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                folders.push((project::Folder::local(d), "source"));
            }
        }
        Ok(crate::files::roots(&folders))
    }

    /// The session an artifact request is about: the one it names, else the open one. None: the open session has no
    /// id yet (nothing was sent), so it has no artifacts.
    fn artifact_session(&self, args: &Value) -> Res<Option<Session>> {
        let id = match args.get("session").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            Some(s) => Some(s.to_string()),
            None => match self.pool.open.lock().map_err(err)?.as_ref() {
                Some(open) => open.session_id(),
                None => None,
            },
        };
        match id {
            Some(id) => Session::find_exact(&Session::root(), &id).map(Some).ok_or_else(|| format!("no session {id}")),
            None => Ok(None),
        }
    }

    /// The side panel's Artifacts view and the project's Artifacts tab (see [`leeway_core::artifact`]):
    /// `list {session?}` (newest first), `text {session?, id}` (a text artifact's start, up to 1 MB, for the viewer),
    /// `pdf {session?, id}` (a PDF's bytes as base64, for the PDF viewer, up to 64 MB),
    /// `canvas {session?, id}` (a canvas page with its media, tables and plan filled in, see
    /// [`leeway_core::canvas::shown`]), `remove {session?, id}` and `project {project}` (every artifact of the
    /// project's chats and threads, newest first, each with `chat` and `gone`). Without `session`, the open session's.
    /// `part {session?, id, from, length}` gives a stretch of an artifact's file (`{size, data, mime, sandbox, name}`,
    /// at most 4 MB) for a window on another computer, and `download {session?, id}` copies an artifact of a chat on
    /// a host into this computer's Downloads folder (`{saved}`). A chat on a host has its artifacts there: every
    /// action but `project` and `download` is the host's.
    pub fn artifacts(&self, action: &str, args: Value) -> Res<Value> {
        use leeway_core::artifact;
        if action == "project" {
            let project = args.get("project").and_then(Value::as_str).filter(|p| !p.is_empty()).ok_or("project needs a project id")?;
            // A project on a host (a bot's Library) has its chats there.
            let p = Projects::load(&project::default_path()).ok().and_then(|s| s.find(project).ok().cloned());
            if let Some(on) = p.as_ref().and_then(|p| self.on_its_host(p)) {
                let (key, theirs) = on?;
                let mut v = self.host_call(&key, "artifacts", json!({"action": "project", "args": {"project": theirs}}))?;
                v["project"] = json!(project);
                return Ok(v);
            }
            return Ok(json!({"project": project, "artifacts": artifact::in_project(&Session::root(), project)}));
        }
        if let Some(key) = self.artifact_host(&args) {
            if action == "download" {
                return self.artifact_download(&key, &args);
            }
            return self.host_call(&key, "artifacts", json!({"action": action, "args": args}));
        }
        let session = self.artifact_session(&args)?;
        match action {
            "list" => {
                let Some(s) = session else { return Ok(json!({"session": null, "artifacts": []})) };
                let mut list = artifact::Index::load(&s.dir).artifacts;
                list.reverse();
                let missing: Vec<&str> = list.iter().filter(|a| !a.path(&s.dir).is_file()).map(|a| a.id.as_str()).collect();
                let id = s.load_meta().map(|m| m.session_id).unwrap_or_default();
                Ok(json!({"session": id, "artifacts": list, "missing": missing}))
            }
            "text" => {
                let s = session.ok_or("the session has no artifacts")?;
                let id = args.get("id").and_then(Value::as_str).ok_or("text needs an id")?;
                let index = artifact::Index::load(&s.dir);
                let a = index.get(id).ok_or_else(|| format!("no artifact {id}"))?;
                if !artifact::is_text(&a.mime) {
                    return Err(format!("{} isn't a text file", a.title));
                }
                let mut buf = vec![];
                let f = std::fs::File::open(a.path(&s.dir)).map_err(|e| format!("{}: {e}", a.title))?;
                std::io::Read::read_to_end(&mut std::io::Read::take(f, TEXT_SHOW_MAX + 1), &mut buf).map_err(err)?;
                let cut = buf.len() as u64 > TEXT_SHOW_MAX;
                buf.truncate(TEXT_SHOW_MAX as usize);
                Ok(json!({"text": String::from_utf8_lossy(&buf), "cut": cut}))
            }
            "pdf" => {
                let s = session.ok_or("the session has no artifacts")?;
                let id = args.get("id").and_then(Value::as_str).ok_or("pdf needs an id")?;
                let index = artifact::Index::load(&s.dir);
                let a = index.get(id).ok_or_else(|| format!("no artifact {id}"))?;
                let mut buf = vec![];
                let f = std::fs::File::open(a.path(&s.dir)).map_err(|e| format!("{}: {e}", a.title))?;
                let limit = crate::files::PDF_LIMIT as u64;
                std::io::Read::read_to_end(&mut std::io::Read::take(f, limit + 1), &mut buf).map_err(err)?;
                if buf.len() as u64 > limit {
                    return Err(format!("{} is over {} MB, too big to show here", a.title, limit >> 20));
                }
                if !crate::files::looks_like_pdf(&buf) {
                    return Err(format!("{} isn't a PDF", a.title));
                }
                Ok(json!({"data": b64(&buf)}))
            }
            "canvas" => {
                let s = session.ok_or("the session has no artifacts")?;
                let id = args.get("id").and_then(Value::as_str).ok_or("canvas needs an id")?;
                leeway_core::canvas::shown(&s.dir, id, TEXT_SHOW_MAX).ok_or_else(|| format!("no canvas {id}"))
            }
            "remove" => {
                let s = session.ok_or("the session has no artifacts")?;
                let id = args.get("id").and_then(Value::as_str).ok_or("remove needs an id")?;
                Ok(json!(artifact::remove(&s.dir, id)?))
            }
            "part" => {
                use std::io::{Read, Seek, SeekFrom};
                let s = session.ok_or("the session has no artifacts")?;
                let id = args.get("id").and_then(Value::as_str).ok_or("part needs an id")?;
                let index = artifact::Index::load(&s.dir);
                let a = index.get(id).ok_or_else(|| format!("no artifact {id}"))?;
                let path = a.path(&s.dir);
                let mut f = std::fs::File::open(&path).map_err(|_| format!("{} is no longer there", a.title))?;
                let size = f.metadata().map(|m| m.len()).unwrap_or(0);
                let from = args.get("from").and_then(Value::as_u64).unwrap_or(0);
                let length = args.get("length").and_then(Value::as_u64).unwrap_or(ARTIFACT_PART).min(ARTIFACT_PART);
                let mut bytes = Vec::new();
                if from < size && length > 0 {
                    f.seek(SeekFrom::Start(from)).map_err(err)?;
                    f.take(length).read_to_end(&mut bytes).map_err(err)?;
                }
                // The name the file had where it was made; the copy here is named by its content.
                let name = Path::new(&a.source).file_name().or_else(|| path.file_name()).and_then(|n| n.to_str()).unwrap_or("artifact");
                let sandbox = a.kind == artifact::Kind::Html || a.mime.starts_with("image/svg");
                Ok(json!({"size": size, "data": b64(&bytes), "mime": a.mime, "sandbox": sandbox, "name": name}))
            }
            "download" => Err("the file is on this computer already".into()),
            other => Err(format!("unknown artifacts action {other}")),
        }
    }

    /// The host whose chat an artifact request is about: the session it names is one of the host's, or the open
    /// chat runs on a host and the session it names isn't here (another chat of the host's project). None: here.
    fn artifact_host(&self, args: &Value) -> Option<String> {
        let open = || self.on_host.open().map(|(key, _)| key);
        match args.get("session").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => self.session_on_host(id).or_else(|| Session::find_exact(&Session::root(), id).is_none().then(open).flatten()),
            None => open(),
        }
    }

    /// Copy an artifact of a chat on host `key` into this computer's Downloads folder, a stretch at a time.
    fn artifact_download(&self, key: &str, args: &Value) -> Res<Value> {
        let part = |from: u64, length: u64| {
            let mut ask = args.clone();
            ask["from"] = json!(from);
            ask["length"] = json!(length);
            self.host_call(key, "artifacts", json!({"action": "part", "args": ask}))
        };
        let first = part(0, 0)?;
        let name = first["name"].as_str().map(|n| Path::new(n).file_name().and_then(|n| n.to_str()).unwrap_or("").to_string()).filter(|n| !n.is_empty() && !n.starts_with('.')).unwrap_or_else(|| "artifact".into());
        studio::save_to_downloads(&name, |from| studio::unpack(&part(from, ARTIFACT_PART)?))
    }

    /// An artifact's file for the window's images, players and viewers (`path` is `/<session>/<artifact>`; see
    /// [`crate::media::serve`]): from the session's folder here, or a range at a time from the host a chat runs on.
    pub fn serve_artifact(&self, path: &str, range: Option<&str>) -> crate::media::Reply {
        use crate::media::Reply;
        let clean = path.split(['?', '#']).next().unwrap_or("");
        let mut parts = clean.trim_start_matches('/').split('/');
        if let (Some(session), Some(id), None) = (parts.next(), parts.next(), parts.next()) {
            if let Some(key) = self.artifact_host(&json!({"session": session})) {
                let part = |from: u64, length: u64| self.host_call(&key, "artifacts", json!({"action": "part", "args": {"session": session, "id": id, "from": from, "length": length}}));
                let first = match part(0, 0) {
                    Ok(v) => v,
                    Err(e) => return Reply::text(404, &e),
                };
                let mime = first["mime"].as_str().unwrap_or("application/octet-stream").to_string();
                let sandbox = first["sandbox"].as_bool().unwrap_or(true);
                return crate::media::serve_read_as(&mime, sandbox, range, |from, length| studio::unpack(&part(from, length)?));
            }
        }
        crate::media::serve(&Session::root(), path, range)
    }

    /// Open an artifact in the computer's default app for its kind, or, with `reveal`, show it in the file manager.
    /// Desktop only, like [`Backend::open_folder`]: only files on the session's artifact list can be opened. An
    /// artifact of a chat on a host is downloaded instead (`artifacts download`).
    pub fn open_artifact(&self, session: &str, id: &str, reveal: bool) -> Res<()> {
        if let Some(key) = self.artifact_host(&json!({"session": session})) {
            return Err(format!("The file is on {key}; download it to open it here."));
        }
        let s = self.artifact_session(&json!({"session": session}))?.ok_or("no session is open")?;
        let index = leeway_core::artifact::Index::load(&s.dir);
        let a = index.get(id).ok_or_else(|| format!("no artifact {id}"))?;
        let path = a.path(&s.dir);
        if !path.is_file() {
            return Err(format!("{} is no longer there", path.display()));
        }
        if reveal {
            crate::reveal::open(path.parent().unwrap_or(&s.dir))
        } else {
            crate::reveal::open(&path)
        }
    }

    /// The Dev workbench's Files view: `roots`, `list {root, path}`, `read {root, path}`, `pdf {root, path}` (a PDF's
    /// bytes as base64, for the PDF viewer),
    /// `save {root, path, text, crlf, version, force}` and `find {query}`. Paths are inside a root, with `/`.
    /// The Research workbench's paper library (one for all projects, in `~/.leeway/library`; see
    /// `leeway_workbench_research::library`):
    /// `list {project?}` (pinned in `project` first, each with `notes`, its notes count), `lookup {ref}` (an arXiv id
    /// or link, or a DOI, looked up on arXiv or Crossref), `add {title, authors, year?, venue?, arxiv?, doi?, url?,
    /// pdf? (base64), project? (pins it there)}` (an arXiv paper without a PDF gets arXiv's), `edit {id, title,
    /// authors, year?, venue?}`, `remove {id}`, `pin {id, project, pinned}`, `set_pdf {id, data}`, `pdf {id}`,
    /// `bibtex {id}`, `notes {id}`, `add_note {id, page, quote?, text?}`, `edit_note {id, note, text}` and
    /// `remove_note {id, note}`.
    pub fn library(&self, action: &str, args: Value) -> Res<Value> {
        use leeway_workbench_research::library as lib;
        let home = home();
        let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let id = s("id");
        let details = || lib::Details {
            title: s("title"),
            authors: args.get("authors").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default(),
            year: args.get("year").and_then(Value::as_u64).and_then(|y| u32::try_from(y).ok()),
            venue: s("venue"),
            arxiv: s("arxiv"),
            doi: s("doi"),
            url: s("url"),
        };
        let bytes = |k: &str| -> Res<Option<Vec<u8>>> {
            use base64::Engine as _;
            match args.get(k).and_then(Value::as_str).filter(|v| !v.is_empty()) {
                None => Ok(None),
                Some(v) => base64::engine::general_purpose::STANDARD.decode(v).map(Some).map_err(|_| "the PDF didn't come through".to_string()),
            }
        };
        let paper = |p: &lib::Paper| {
            let mut v = serde_json::to_value(p).unwrap_or(Value::Null);
            v["notes"] = json!(lib::notes(&home, &p.id).len());
            v
        };
        match action {
            "list" => {
                let project = s("project");
                let mut list = lib::papers(&home);
                lib::sort(&mut list, Some(project.as_str()).filter(|p| !p.is_empty()));
                let counts = lib::note_counts(&home);
                let papers: Vec<Value> = list
                    .iter()
                    .map(|p| {
                        let mut v = serde_json::to_value(p).unwrap_or(Value::Null);
                        v["notes"] = json!(counts.get(&p.id).copied().unwrap_or(0));
                        v
                    })
                    .collect();
                Ok(json!({"papers": papers}))
            }
            "lookup" => {
                let r = s("ref");
                let parsed = lib::parse_ref(&r).ok_or("That isn't an arXiv link or id, or a DOI.")?;
                serde_json::to_value(lib::lookup(&parsed)?).map_err(err)
            }
            "add" => {
                let d = details();
                let mut pdf = bytes("pdf")?;
                let source = if pdf.is_some() && d.arxiv.is_empty() && d.doi.is_empty() {
                    "pdf"
                } else if !d.arxiv.is_empty() {
                    "arxiv"
                } else if !d.doi.is_empty() {
                    "doi"
                } else {
                    "manual"
                };
                if pdf.is_none() && !d.arxiv.is_empty() {
                    pdf = lib::fetch_arxiv_pdf(&d.arxiv).ok();
                }
                let project = s("project");
                let (p, fresh) = lib::add(&home, d, source, pdf.as_deref(), Some(project.as_str()).filter(|p| !p.is_empty()))?;
                Ok(json!({"paper": paper(&p), "added": fresh}))
            }
            "edit" => Ok(paper(&lib::edit(&home, &id, details())?)),
            "remove" => lib::remove(&home, &id).map(|()| Value::Null),
            "pin" => {
                let on = args.get("pinned").and_then(Value::as_bool).unwrap_or(true);
                Ok(paper(&lib::pin(&home, &id, &s("project"), on)?))
            }
            "set_pdf" => {
                let data = bytes("data")?.ok_or("no PDF was chosen")?;
                Ok(paper(&lib::set_pdf(&home, &id, &data)?))
            }
            "pdf" => {
                let p = lib::get(&home, &id)?;
                if !p.pdf {
                    return Err(format!("{} has no PDF yet", p.title));
                }
                let data = std::fs::read(lib::pdf_path(&home, &id)).map_err(|e| format!("can't read its PDF: {e}"))?;
                Ok(json!({"data": b64(&data)}))
            }
            "bibtex" => Ok(json!({"text": lib::bibtex(&lib::get(&home, &id)?)})),
            "notes" => serde_json::to_value(lib::notes(&home, &id)).map_err(err),
            "add_note" => {
                let page = args.get("page").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()).unwrap_or(0);
                serde_json::to_value(lib::add_note(&home, &id, page, &s("quote"), &s("text"))?).map_err(err)
            }
            "edit_note" => serde_json::to_value(lib::edit_note(&home, &id, &s("note"), &s("text"))?).map_err(err),
            "remove_note" => lib::remove_note(&home, &id, &s("note")).map(|()| Value::Null),
            other => Err(format!("unknown library action {other}")),
        }
    }

    /// The Research workbench's experiments of one project (see `leeway_workbench_research::experiments`). Actions:
    /// `list {project}` (each without its blocks), `get {project, id}` (with its blocks, media filled in), `create
    /// {project, title, question?}`, `edit {project, id, title?, question?}`, `status {project, id, status, note?}` and
    /// `remove {project, id}`. Changes made here are by `you`.
    pub fn experiments(&self, action: &str, args: Value) -> Res<Value> {
        use leeway_workbench_research::experiments as xp;
        let home = home();
        let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let opt = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_string);
        let project = s("project");
        if project.is_empty() {
            return Err("experiments belong to a project".into());
        }
        let id = s("id");
        let brief = |x: &xp::Experiment| {
            let mut v = serde_json::to_value(x).unwrap_or(Value::Null);
            if let Some(o) = v.as_object_mut() {
                o.remove("blocks");
            }
            v
        };
        match action {
            "list" => Ok(json!({"experiments": xp::list(&home, &project).iter().map(brief).collect::<Vec<_>>()})),
            "get" => {
                let x = xp::get(&home, &project, &id)?;
                Ok(xp::shown(&x, &Session::root(), &project, TEXT_SHOW_MAX))
            }
            "create" => Ok(brief(&xp::create(&home, &project, &s("title"), &s("question"), xp::YOU, |_| Ok(()))?)),
            "edit" => Ok(brief(&xp::edit(&home, &project, &id, opt("title").as_deref(), opt("question").as_deref(), xp::YOU)?)),
            "status" => Ok(brief(&xp::set_status(&home, &project, &id, &s("status"), opt("note").as_deref(), None, xp::YOU)?)),
            "remove" => {
                xp::remove(&home, &project, &id)?;
                Ok(json!({"removed": id}))
            }
            other => Err(format!("unknown experiments action {other:?}")),
        }
    }

    /// The Research workbench's paper editor: `build {root, path}` builds the LaTeX paper a file of the session's
    /// folders is part of (see [`leeway_workbench_research::paper::build`]), and answers whether it built, the PDF's
    /// path in that folder, the errors and warnings and the end of Tectonic's output; `cites` lists the library's papers
    /// for `\cite{` completion; `tectonic` says whether Tectonic is downloaded yet. Papers on another computer aren't
    /// built yet.
    pub fn paper(&self, action: &str, args: Value) -> Res<Value> {
        use leeway_workbench_research::paper;
        match action {
            "cites" => Ok(json!({"papers": paper::citable(&home())})),
            "tectonic" => Ok(json!({"ready": paper::tectonic_ready(&home()).is_some(), "version": paper::TECTONIC_VERSION})),
            "build" => {
                let roots = self.file_roots()?;
                let id = args.get("root").and_then(Value::as_u64).unwrap_or(0) as usize;
                let r = roots.get(id).ok_or_else(|| format!("no folder {id} in this session"))?;
                if r.info.host != "local" {
                    return Err("papers on another computer can't be built from here yet".into());
                }
                let path = args.get("path").and_then(Value::as_str).unwrap_or("");
                let rel = crate::files::components(path)?;
                let top = std::fs::canonicalize(&r.path).map_err(|_| format!("{} doesn't exist", r.path))?;
                let file = std::fs::canonicalize(rel.iter().fold(top.clone(), |p, c| p.join(c))).map_err(|_| format!("{path} doesn't exist"))?;
                if !file.starts_with(&top) {
                    return Err(format!("{path} leads outside the folder"));
                }
                let run = paper::Runner { command: &paper::plain, cancel: None };
                let b = paper::build(&home(), &file, &top, &run)?;
                let rel_of = |p: &Path| p.strip_prefix(&top).map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect::<Vec<_>>().join("/")).ok();
                Ok(json!({
                    "ok": b.ok,
                    "summary": paper::summary(&b),
                    "root": rel_of(&b.root),
                    "pdf": b.pdf.as_deref().and_then(rel_of),
                    "issues": b.issues,
                    "bib": {"file": b.bib.file.as_deref().and_then(rel_of), "added": b.bib.added, "missing": b.bib.missing},
                    "log": b.log,
                    "secs": b.secs,
                    "at": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0),
                }))
            }
            other => Err(format!("unknown paper action {other:?}")),
        }
    }

    /// The Security workbench's vulnerability database, shared by every security project (see
    /// `leeway_workbench_security::vulndb`). Actions: `vulns_status` (when each source was read, whether an update is
    /// running, the products with the most entries; it starts the daily update when the copy is a day old),
    /// `vulns_search {query, version, severity, known_exploited, exploit, limit}`, `vuln_get {id}`, `vuln_write
    /// {change, add}` (the person's entry or change) and `vulns_update` (reads the public feeds in the background).
    pub fn vulns(&self, action: &str, args: Value) -> Res<Value> {
        use leeway_workbench_security::vulndb as vdb;
        let home = home();
        let shown = |v: &vdb::Vuln| {
            let mut j = serde_json::to_value(v).unwrap_or(Value::Null);
            j["nvd"] = v.nvd_url().into();
            j["headline"] = v.headline().into();
            j["fixed"] = json!(v.fixed());
            if let Some(list) = j.get_mut("exploits").and_then(Value::as_array_mut) {
                for (e, x) in list.iter_mut().zip(&v.exploits) {
                    e["url"] = x.url().into();
                    e["label"] = x.label().into();
                }
            }
            if let Some(list) = j.get_mut("affected").and_then(Value::as_array_mut) {
                for (a, x) in list.iter_mut().zip(&v.affected) {
                    a["versions"] = x.versions().into();
                    a["name"] = x.name().into();
                    a["fixed_in"] = x.fixed_in().into();
                }
            }
            j
        };
        match action {
            "vulns_status" => {
                if vdb::due(&home) {
                    vdb::start(home.clone());
                }
                let mut st = vdb::status(&home);
                st.running = st.running || vdb::updating();
                let products: Vec<Value> = vdb::products(&home, 12).into_iter().map(|(k, n)| json!({"key": k, "count": n})).collect();
                Ok(json!({"status": st, "products": products, "empty": vdb::is_empty(&home)}))
            }
            "vulns_search" => {
                let q: vdb::Query = serde_json::from_value(args).map_err(|e| format!("not a search: {e}"))?;
                let f = vdb::search(&home, &q);
                Ok(json!({"entries": f.entries.iter().map(shown).collect::<Vec<_>>(), "total": f.total, "products": f.products}))
            }
            "vuln_get" => {
                let id = args.get("id").and_then(Value::as_str).unwrap_or("");
                Ok(shown(&vdb::get(&home, id)?))
            }
            "vuln_write" => {
                let c: vdb::Change = serde_json::from_value(args.get("change").cloned().unwrap_or(Value::Null)).map_err(|e| format!("not an entry: {e}"))?;
                let add = args.get("add").and_then(Value::as_bool).unwrap_or(false);
                Ok(shown(&vdb::write(&home, c, vdb::YOU, add)?))
            }
            "vulns_update" => {
                vdb::start(home.clone());
                let mut st = vdb::status(&home);
                st.running = true;
                Ok(json!({"status": st}))
            }
            other => Err(format!("unknown security action {other:?}")),
        }
    }

    /// The Security workbench's engagement of one project (see `leeway_workbench_security::engagement`). Actions:
    /// `get {project}` (the engagement, empty when it hasn't been filled in, and the kinds of target) and `save
    /// {project, engagement, version}` (the person's change; refused when it changed since `version` was read); the
    /// project's assessments, reports and imported SBOMs are below.
    pub fn security(&self, action: &str, args: Value) -> Res<Value> {
        use leeway_workbench_security::engagement as eng;
        let home = home();
        if action.starts_with("vuln") {
            return self.vulns(action, args);
        }
        let project = args.get("project").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if project.is_empty() {
            return Err("an engagement belongs to a project".into());
        }
        match action {
            "get" => Ok(json!({"engagement": eng::load(&home, &project)?, "kinds": eng::KINDS})),
            "save" => {
                let e: eng::Engagement = serde_json::from_value(args.get("engagement").cloned().unwrap_or(Value::Null)).map_err(|e| format!("not an engagement: {e}"))?;
                let version = args.get("version").and_then(Value::as_u64);
                Ok(json!({"engagement": eng::save(&home, &project, e, version)?}))
            }
            // The project's assessments and findings (files in its folder), with the engagement's targets for the
            // coverage grid.
            "assessments" => {
                use leeway_workbench_security::assessments as asm;
                let p = Projects::load(&project::default_path()).map_err(err)?.get(&project).cloned().ok_or("there's no such project")?;
                let Some(dir) = p.workdir.local_path() else {
                    return Err("assessments of a project on another computer can't be shown here yet".into());
                };
                let targets = eng::load(&home, &project)?.targets;
                // With each file's text, so the panel can show it as it was written.
                let with_text = |v: Result<Value, serde_json::Error>, text: String| {
                    v.map(|mut v| {
                        v["text"] = text.into();
                        v
                    })
                };
                let assessments = asm::assessments(dir).into_iter().map(|a| with_text(serde_json::to_value(&a), a.text)).collect::<Result<Vec<_>, _>>().map_err(err)?;
                let findings = asm::findings(dir).into_iter().map(|f| with_text(serde_json::to_value(&f), f.text)).collect::<Result<Vec<_>, _>>().map_err(err)?;
                Ok(json!({"assessments": assessments, "findings": findings, "targets": targets}))
            }
            // The project's reports (`reports`: each without its blocks, with how many live parts are out of date),
            // one report as the app shows it (`report {id}`: its blocks, media filled in, and `stale`, the live
            // blocks out of date), and the person's Update of a report's live parts (`report_update {id}`).
            "reports" | "report" | "report_update" => {
                use leeway_workbench_security::reports as rp;
                let p = Projects::load(&project::default_path()).map_err(err)?.get(&project).cloned().ok_or("there's no such project")?;
                let Some(dir) = p.workdir.local_path() else {
                    return Err("reports of a project on another computer can't be shown here yet".into());
                };
                let e = eng::load(&home, &project).ok().filter(|e| !e.is_empty());
                let src = rp::Sources::read(dir, e);
                let shown = |r: &rp::Report, blocks: bool| {
                    let mut v = serde_json::to_value(r).unwrap_or(Value::Null);
                    v["file"] = r.file().into();
                    v["stale"] = json!(rp::stale(r, &src));
                    if let Some(o) = v.as_object_mut() {
                        if !blocks {
                            o.remove("blocks");
                        } else if let Some(b) = o.get_mut("blocks").and_then(Value::as_array_mut) {
                            let all = leeway_core::artifact::in_project(&Session::root(), &project);
                            let mut lookup = |aid: &str| all.iter().find(|f| f.entry.id == aid).map(|f| (f.entry.clone(), f.path()));
                            leeway_core::canvas::fill_media(b, &mut lookup, TEXT_SHOW_MAX);
                        }
                    }
                    v
                };
                let id = args.get("id").and_then(Value::as_str).unwrap_or("");
                match action {
                    "reports" => Ok(json!({"reports": rp::list(dir).iter().map(|r| shown(r, false)).collect::<Vec<_>>()})),
                    "report" => Ok(shown(&rp::get(dir, id)?, true)),
                    _ => {
                        let (r, changed) = rp::refresh(dir, id, &src, rp::YOU)?;
                        let mut v = shown(&r, true);
                        v["changed"] = json!(changed);
                        Ok(v)
                    }
                }
            }
            // The project's imported SBOMs (`sboms`: each with how many components it lists and how many have known
            // vulnerabilities), one checked against the database now (`sbom {id}`: its components, worst first), a
            // CycloneDX file the person picked (`sbom_import {name, text}`), and removing an import (`sbom_remove
            // {id}`; the database entries it added stay).
            "sboms" | "sbom" | "sbom_import" | "sbom_remove" => {
                use leeway_workbench_security::sbom;
                let brief = |b: &sbom::Sbom, rows: &[sbom::Row]| {
                    let (n, bad) = sbom::counts(rows);
                    json!({"id": b.id, "name": b.name(), "file": b.file, "format": b.format, "imported": b.imported, "by": b.by, "components": n, "vulnerable": bad, "vulnerabilities": b.vulnerabilities.len()})
                };
                let id = args.get("id").and_then(Value::as_str).unwrap_or("");
                match action {
                    "sboms" => Ok(json!({"sboms": sbom::list(&home, &project).iter().map(|b| brief(b, &sbom::check(&home, b))).collect::<Vec<_>>()})),
                    "sbom" => {
                        let b = sbom::get(&home, &project, id)?;
                        let rows = sbom::check(&home, &b);
                        Ok(json!({"sbom": brief(&b, &rows), "rows": rows}))
                    }
                    "sbom_import" => {
                        let name = args.get("name").and_then(Value::as_str).unwrap_or("sbom.json");
                        let text = args.get("text").and_then(Value::as_str).ok_or("pick a file to import")?;
                        let r = sbom::import(&home, &project, name, text.as_bytes(), leeway_workbench_security::vulndb::YOU)?;
                        let rows = sbom::check(&home, &r.sbom);
                        Ok(json!({"sbom": brief(&r.sbom, &rows), "added": r.added, "known": r.known}))
                    }
                    _ => {
                        sbom::remove(&home, &project, id)?;
                        Ok(json!({}))
                    }
                }
            }
            other => Err(format!("unknown security action {other:?}")),
        }
    }

    pub fn files(&self, action: &str, args: Value) -> Res<Value> {
        use crate::files;
        // A chat on an SSH host reads its own folders there.
        if let Some(on) = self.open_on_host() {
            return self.files_on_host(on?, action, args);
        }
        let roots = self.file_roots()?;
        let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let b = |k: &str| args.get(k).and_then(Value::as_bool).unwrap_or(false);
        let root = args.get("root").and_then(Value::as_u64).unwrap_or(0) as usize;
        let to = |v: Result<Value, serde_json::Error>| v.map_err(err);
        match action {
            "roots" => to(serde_json::to_value(roots.iter().map(|r| &r.info).collect::<Vec<_>>())),
            "list" => to(serde_json::to_value(files::list(&roots, root, &s("path"))?)),
            "read" => to(serde_json::to_value(files::read(&roots, root, &s("path"))?)),
            "pdf" => Ok(json!({"data": b64(&files::pdf(&roots, root, &s("path"))?)})),
            "save" => {
                let text = args.get("text").and_then(Value::as_str).ok_or("save needs text")?;
                to(serde_json::to_value(files::save(&roots, root, &s("path"), text, b("crlf"), &s("version"), b("force"))?))
            }
            "copy" => {
                let to = args.get("to_root").and_then(Value::as_u64).unwrap_or(0) as usize;
                Ok(json!({"path": files::copy(&roots, root, &s("path"), to, &s("to"), b("dir"))?}))
            }
            "find" => {
                let (found, more) = files::find(&roots, &s("query"))?;
                to(Ok(json!({"found": found, "more": more})))
            }
            "part" => {
                // A part of a picture, recording or video, for a window on another computer (see
                // [`crate::media::file_part`]).
                let from = args.get("from").and_then(Value::as_u64).unwrap_or(0);
                let length = args.get("length").and_then(Value::as_u64).unwrap_or(0);
                let (size, bytes) = crate::media::file_part(&roots, &s("path"), from, length, &self.media)?;
                Ok(json!({"size": size, "data": b64(&bytes)}))
            }
            "mention" => {
                let mut lists = vec![];
                for r in &roots {
                    lists.push(self.walked(r)?);
                }
                let infos: Vec<files::RootInfo> = roots.iter().map(|r| r.info.clone()).collect();
                let paths: Vec<String> = roots.iter().map(|r| r.path.clone()).collect();
                let found = files::mentions(&infos, &paths, &lists, &s("query"), files::MENTION_LIMIT);
                to(Ok(json!({"roots": infos, "found": found})))
            }
            other => Err(format!("unknown files action {other}")),
        }
    }

    /// One of the open session's pictures, recordings or videos for the window (`path` is what follows
    /// `leeway-media://localhost/file`; see [`crate::media::serve_file`]).
    pub fn serve_file(&self, path: &str, range: Option<&str>) -> crate::media::Reply {
        // A project's own files for the Studio panels, on this computer or its host: `/p/<project>/<path>`.
        if let Some((project, enc)) = path.strip_prefix("/p/").and_then(|r| r.split_once('/')) {
            return self.serve_project_file(project, enc.split(['?', '#']).next().unwrap_or(""), range);
        }
        if let Some(on) = self.open_on_host() {
            return self.serve_file_on_host(on, path, range);
        }
        match self.file_roots() {
            Ok(roots) => crate::media::serve_file(&roots, path, range, &self.media),
            Err(_) => crate::media::Reply { status: 404, headers: vec![("Content-Type", "text/plain; charset=utf-8".into())], body: b"no session is open".to_vec() },
        }
    }

    /// A folder's files for the @ menu: the walk from the last few seconds, else a new one.
    fn walked(&self, r: &crate::files::Root) -> Res<Vec<String>> {
        let key = r.info.label.clone();
        if let Some((at, files)) = self.walks.lock().map_err(err)?.get(&key) {
            if at.elapsed() < WALK_FRESH {
                return Ok(files.clone());
            }
        }
        let (files, _) = r.host.walk(&r.path, crate::files::WALK_LIMIT)?;
        let mut walks = self.walks.lock().map_err(err)?;
        walks.retain(|_, (at, _)| at.elapsed() < WALK_FRESH);
        walks.insert(key, (std::time::Instant::now(), files.clone()));
        Ok(files)
    }

    /// Settings' list of workbenches: the installed ones, then the ones that ship with Leeway.
    pub fn list_workbenches(&self) -> crate::workbenches::List {
        crate::workbenches::list()
    }

    /// Install a workbench: one that ships with Leeway, by `name`, or a folder on disk, by `path`. `replace`
    /// installs over an installed copy (an update). New sessions get it; open ones keep what they started with.
    pub fn install_workbench(&self, name: Option<&str>, path: Option<&str>, replace: bool) -> Res<WorkbenchInfo> {
        let w = match (name.map(str::trim).filter(|s| !s.is_empty()), path.map(str::trim).filter(|s| !s.is_empty())) {
            (_, Some(path)) => catalog().install_folder(Path::new(path), replace),
            (Some(name), None) => catalog().install(name, replace),
            (None, None) => return Err("give a workbench name or a folder".into()),
        }
        .map_err(|e| format!("{e:#}"))?;
        Ok(w.info())
    }

    /// Settings > Plugins and a project's plugins: marketplaces and the plugins installed from them (or from a
    /// folder). `action` is one of `list` (which adds the default marketplace the first time), `add_marketplace
    /// {source}`, `remove_marketplace {name}`, `update_marketplace {name}`, `browse {name}`, `preview {name,
    /// marketplace}`, `install {spec, project?}`, `remove_from_project {id, project}`, `uninstall {id}`, `update
    /// {id}`, `set_enabled {id, enabled}` and `allow_hooks {id, allowed}`. With `project`, an install is for that
    /// project only. A plugin's hooks run from the start; `allow_hooks` with `allowed: false` (Stop hooks in Settings)
    /// turns them off. New sessions get the changes; open ones keep what they started with.
    pub fn plugin_market(&self, action: &str, args: Value) -> Res<Value> {
        let store = leeway_market::Store::default();
        let s = |k: &str| -> Res<String> {
            args.get(k).and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).ok_or_else(|| format!("{action} needs {k}"))
        };
        let b = |k: &str| args.get(k).and_then(Value::as_bool);
        let cwd = dirs_home();
        let e = |e: anyhow::Error| format!("{e:#}");
        let to = |v: Result<Value, serde_json::Error>| v.map_err(err);
        let project = args.get("project").and_then(Value::as_str).map(str::trim).filter(|p| !p.is_empty()).map(str::to_string);
        match action {
            "list" => {
                let default_error = store.ensure_default(&cwd).err().map(|x| format!("{x:#}"));
                let marketplaces = store.marketplaces().map_err(e)?;
                // Every plugin of every marketplace, for one list to search.
                let mut available = vec![];
                for m in marketplaces.iter().filter(|m| m.error.is_none()) {
                    if let Ok(rows) = store.browse(&m.name) {
                        available.extend(rows);
                    }
                }
                to(Ok(json!({
                    "marketplaces": marketplaces,
                    "installed": store.installed().map_err(e)?,
                    "available": available,
                    "default_marketplace": leeway_market::store::DEFAULT_MARKETPLACE,
                    "default_error": default_error,
                })))
            }
            "preview" => to(serde_json::to_value(store.preview(&s("name")?, &s("marketplace")?).map_err(e)?)),
            "add_marketplace" => to(serde_json::to_value(store.add_marketplace(&s("source")?, &cwd).map_err(e)?)),
            "remove_marketplace" => to(Ok(json!({"kept": store.remove_marketplace(&s("name")?).map_err(e)?}))),
            "update_marketplace" => to(serde_json::to_value(store.update_marketplace(&s("name")?).map_err(e)?)),
            "browse" => to(serde_json::to_value(store.browse(&s("name")?).map_err(e)?)),
            "install" => match project {
                Some(pid) => {
                    // The project must be there before anything is fetched.
                    Projects::load(&project::default_path()).map_err(err)?.find(&pid).map_err(err)?;
                    let r = store.install_scoped(&s("spec")?, &cwd, true).map_err(e)?;
                    self.with_projects(|p| p.set_plugin(&pid, &r.id, true))?;
                    to(serde_json::to_value(r))
                }
                None => to(serde_json::to_value(store.install(&s("spec")?, &cwd).map_err(e)?)),
            },
            "remove_from_project" => {
                let pid = project.ok_or("remove_from_project needs project")?;
                let id = s("id")?;
                let used = self.with_projects(|p| {
                    p.set_plugin(&pid, &id, false)?;
                    Ok(p.plugin_used(&id, None))
                })?;
                // A plugin installed for projects only goes once no project uses it.
                let rec = store.installed().map_err(e)?.into_iter().find(|r| r.id == id);
                let removed = rec.is_some_and(|r| r.project_only) && !used;
                if removed {
                    store.uninstall(&id).map_err(e)?;
                }
                to(Ok(json!({"id": id, "uninstalled": removed})))
            }
            "uninstall" => {
                let id = store.uninstall(&s("id")?).map_err(e)?;
                // Projects that listed it go on without it.
                let _ = self.with_projects(|p| {
                    let ids: Vec<String> = p.projects.iter().filter(|x| x.plugins.contains(&id)).map(|x| x.id.clone()).collect();
                    for pid in ids {
                        p.set_plugin(&pid, &id, false)?;
                    }
                    Ok(())
                });
                to(Ok(json!({"removed": id})))
            }
            "update" => to(serde_json::to_value(store.update(&s("id")?, &cwd).map_err(e)?)),
            "set_enabled" => {
                let on = b("enabled").ok_or("set_enabled needs enabled")?;
                to(Ok(json!({"id": store.set_enabled(&s("id")?, on).map_err(e)?.id()})))
            }
            "allow_hooks" => {
                let on = b("allowed").ok_or("allow_hooks needs allowed")?;
                to(Ok(json!({"id": store.allow_hooks(&s("id")?, on).map_err(e)?.id()})))
            }
            other => Err(format!("unknown plugin action {other}")),
        }
    }

    /// Remove an installed workbench. Sessions that used it carry on without it.
    pub fn uninstall_workbench(&self, name: &str) -> Res<()> {
        catalog().uninstall(name.trim()).map_err(|e| format!("{e:#}"))
    }

    /// The open session's workbenches, with their panels and starters, for the right side of the window.
    pub fn session_workbench_list(&self) -> Res<Vec<WorkbenchInfo>> {
        let open = self.pool.open.lock().map_err(err)?;
        let open = open.as_ref().ok_or("no session is open")?;
        Ok(open
            .workbenches
            .iter()
            .filter_map(|n| catalog().find(n)?.ok())
            .map(|w| w.info())
            .collect())
    }

    /// Run one of an open session's workbench panels and return what it prints (JSON for one of the built-in views).
    pub fn workbench_panel(&self, name: &str, panel: &str) -> Res<Value> {
        let (workdir, session) = {
            let open = self.pool.open.lock().map_err(err)?;
            let open = open.as_ref().ok_or("no session is open")?;
            if !open.workbenches.iter().any(|n| n == name) {
                return Err(format!("this session does not use the {name} workbench"));
            }
            let id = open.shared.session_id.lock().map_err(err)?.clone();
            (open.workdir.clone(), id.map(|id| Session::root().join(id)))
        };
        let w = catalog().find(name).ok_or_else(|| format!("the {name} workbench is not installed"))?.map_err(|e| format!("{e:#}"))?;
        w.run_panel(panel, &workdir, session.as_deref())
    }

    /// Resume a session by id (a unique prefix is enough).
    pub fn resume_session(&self, id: &str) -> Res<Opened> {
        if let Some(key) = self.session_on_host(id) {
            return self.resume_on_host(&key, id.trim());
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        if let Some(schedule) = session.load_meta().ok().and_then(|m| m.schedule) {
            let file = Schedules::load(&sched::default_path()).unwrap_or_default();
            let sid = session.load_meta().map(|m| m.session_id).unwrap_or_default();
            let running = file.get(&schedule).is_some_and(|s| s.runs.iter().any(|r| r.status == "running" && r.session.as_deref() == Some(sid.as_str())));
            if running {
                return Err("This scheduled run is still going. Open it once it finishes, or stop it from Scheduled.".into());
            }
        }
        let store = Projects::load(&project::default_path()).unwrap_or_default();
        // A session still at work (in the background, or open and asked for again) is shown as it runs.
        let sid = session.load_meta().map_err(err)?.session_id;
        if let Some(o) = self.pool.take_bg(&sid) {
            let opened = self.live_opened(&session, &o, &store)?;
            self.shown_here();
            self.pool.show(o);
            return Ok(opened);
        }
        {
            let open = self.pool.open.lock().map_err(err)?;
            if let Some(o) = open.as_ref().filter(|o| o.session_id().as_deref() == Some(sid.as_str())) {
                if o.shared.busy.load(Ordering::SeqCst) {
                    return self.live_opened(&session, o, &store);
                }
            }
        }
        // The window shows the saved conversation at once; the agent (its tools, MCP servers and model) starts on the
        // session's own thread, and a message sent meanwhile waits for it there.
        self.install(|_| {
            let (config, workdir) = worker::resume_config(&session).map_err(|e| format!("{e:#}"))?;
            let meta = session.load_meta().map_err(err)?;
            let items = session.items().map_err(err)?;
            let (mut history, last) = crate::history::entries(&items);
            // What starting the agent adds, shown now so the window needn't be told again: a result for each call a
            // stopped program left without one, and the messages it never took in.
            let mut shown = items.len() + leeway_core::item::open_calls(&items).len();
            if !session.is_running() {
                let sent = session.sent();
                shown += sent.len();
                history.extend(sent.into_iter().map(|text| Entry::User { text }));
            }
            let window = config.context_window.or_else(|| catalog::lookup(&config, &config.provider, &config.model).context_window);
            let sid = &meta.session_id;
            let opened = Opened {
                worker: 0,
                session_id: Some(sid.clone()),
                title: meta.title.clone(),
                workdir: workdir.display().to_string(),
                provider: config.provider.clone(),
                model: config.model.clone(),
                history,
                meter: last.unwrap_or_else(|| meta.meter.status_line(window, meta.meter.elapsed_s)),
                transcript: Some(session.transcript_path().display().to_string()),
                project: meta.project.clone(),
                title_by: meta.title_by,
                pinned: store.is_pinned(sid),
                archived: store.is_archived(sid),
                view: store.view_of(sid).map(str::to_string),
                workbenches: catalog().active(&config),
                models: self.model_choices(&config.provider, &config.model, &workdir),
                source_dirs: config.source_dirs.iter().map(|d| d.display().to_string()).collect(),
                permission: String::new(),
                forked_from: ForkParent::of(meta.forked_from.as_deref()),
                thread_of: ForkParent::of(meta.thread_of.as_deref()),
                busy: false,
                asking: None,
                plan: leeway_core::plan::Plan::load(&session.dir),
            };
            Ok((Start::Open { session, config: Box::new(config), shown }, opened))
        })
    }

    /// Session `id` as saved so far, with whether it is at work, for the side panel: reading it doesn't open it or
    /// change which conversation the window shows.
    pub fn read_session(&self, id: &str) -> Res<SessionView> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "read_session", json!({"id": id})));
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let meta = session.load_meta().map_err(err)?;
        let items = session.items().map_err(err)?;
        let (mut history, _) = crate::history::entries(&items);
        // Messages sent while the turn runs show at the end until the agent takes them in.
        history.extend(session.sent().into_iter().map(|text| Entry::User { text }));
        let busy = self.pool.live(&meta.session_id).is_some_and(|(_, shared)| shared.busy.load(Ordering::SeqCst)) || session.is_running();
        // Its model as saved with it (a switch is saved at once), or the settings it was made with.
        let saved: Value = std::fs::read(session.config_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let field = |k: &str| saved.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let (provider, model) = (field("provider"), field("model"));
        let cwd = saved.get("workdir").and_then(Value::as_str).map(PathBuf::from).unwrap_or_else(|| session.dir.clone());
        Ok(SessionView {
            id: meta.session_id.clone(),
            title: meta.title.clone(),
            history,
            busy,
            waiting: session.waiting().is_some(),
            thread_of: ForkParent::of(meta.thread_of.as_deref()),
            project: meta.project.clone(),
            models: self.model_choices(&provider, &model, &cwd),
            provider,
            model,
            permission: self.pool.mode_of(&meta.session_id).as_str().to_string(),
            plan: leeway_core::plan::Plan::load(&session.dir),
        })
    }

    /// The side panel's model picker: switch session `id` to `value` ("provider/model") from its next model call on.
    pub fn set_session_model(&self, id: &str, value: &str) -> Res<()> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "set_session_model", json!({"id": id, "model": value})));
        }
        let switch = self.switch_to(value)?;
        let sid = Session::find(&Session::root(), id.trim()).map_err(err)?.load_meta().map_err(err)?.session_id;
        if self.pool.live(&sid).is_some_and(|(_, shared)| shared.busy.load(Ordering::SeqCst)) {
            return Err("a turn is still running; wait for it or press Stop".into());
        }
        if !self.pool.deliver(&sid, Cmd::SetModel(switch)).map_err(err)? {
            return Err("That conversation is open in another window or the CLI.".into());
        }
        Ok(())
    }

    /// The side panel's permission picker, for session `id` (see [`Backend::set_permission`]). Returns its mode now.
    pub fn set_session_permission(&self, id: &str, mode: &str) -> Res<String> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "set_session_permission", json!({"id": id, "mode": mode})));
        }
        let m = leeway_core::permission::Mode::parse(mode)
            .ok_or_else(|| format!("unknown permission mode {mode:?}; use auto, bypass or ask"))?;
        let sid = Session::find(&Session::root(), id.trim()).map_err(err)?.load_meta().map_err(err)?.session_id;
        self.pool.pick_mode(&sid, m);
        Ok(self.pool.mode_of(&sid).as_str().to_string())
    }

    /// The side panel's Edit in place, for session `id` (see [`Backend::edit_message`]).
    pub fn edit_session_message(&self, id: &str, message: usize, text: &str, new_text: &str) -> Res<()> {
        if let Some(key) = self.session_on_host(id) {
            let args = json!({"id": id, "message": message, "text": text, "new_text": new_text});
            return on_host::typed(self.host_call(&key, "edit_session_message", args));
        }
        let new_text = new_text.trim();
        if new_text.is_empty() {
            return Err("the message is empty".into());
        }
        let sid = Session::find(&Session::root(), id.trim()).map_err(err)?.load_meta().map_err(err)?.session_id;
        if self.pool.live(&sid).is_some_and(|(_, shared)| shared.busy.load(Ordering::SeqCst)) {
            return Err("Wait for the turn to finish, or press Stop, then edit.".into());
        }
        let cmd = Cmd::Edit { message, text: text.to_string(), new_text: new_text.to_string() };
        if !self.pool.deliver(&sid, cmd).map_err(err)? {
            return Err("That conversation is open in another window or the CLI.".into());
        }
        Ok(())
    }

    /// Send `text` to session `id` from the side panel, without opening it: it joins a running turn or starts one in
    /// the background, as a thread's messages do. A `spoken` turn (said to a bot from the voice panel) is answered
    /// short, as in talking mode.
    pub fn send_to_session(&self, id: &str, text: &str, spoken: bool) -> Res<()> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "send_to_session", json!({"id": id, "text": text, "spoken": spoken})));
        }
        let text = text.trim();
        if text.is_empty() {
            return Err("the message is empty".into());
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let sid = session.load_meta().map_err(err)?.session_id;
        let cmd = if spoken { Cmd::Say(text.to_string()) } else { Cmd::Send(text.to_string()) };
        if !self.pool.deliver(&sid, cmd).map_err(err)? {
            return Err("That conversation is open in another window or the CLI.".into());
        }
        Ok(())
    }

    /// The threads session `id` started, with their state and last report, and the session that started it, for
    /// a thread.
    pub fn session_threads(&self, id: &str) -> Res<SessionThreads> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "session_threads", json!({"id": id})));
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let meta = session.load_meta().map_err(err)?;
        Ok(SessionThreads {
            parent: ForkParent::of(meta.thread_of.as_deref()),
            threads: leeway_core::thread::list(&session.dir),
        })
    }

    /// Every tool call waiting for the person's approval: in sessions and threads (run by this window or another)
    /// and in scheduled runs. Oldest first.
    pub fn waiting_on_you(&self) -> Res<Vec<WaitingItem>> {
        let mut out = vec![];
        for (s, m) in Session::list(&Session::root()) {
            let Some(w) = s.waiting() else { continue };
            out.push(WaitingItem {
                session: m.session_id,
                title: m.title,
                thread_of: ForkParent::of(m.thread_of.as_deref()),
                schedule: None,
                schedule_id: None,
                tool: w.tool,
                what: w.what,
                reason: w.reason,
                since: w.since,
            });
        }
        let file = Schedules::load(&sched::default_path()).unwrap_or_default();
        for sch in &file.schedules {
            for r in sch.runs.iter().filter(|r| r.status == "running") {
                let (Some(w), Some(sid)) = (&r.waiting, &r.session) else { continue };
                let title = Session::find_exact(&Session::root(), sid).and_then(|s| s.load_meta().ok()).and_then(|m| m.title);
                out.push(WaitingItem {
                    session: sid.clone(),
                    title,
                    thread_of: None,
                    schedule: Some(sch.name.clone()),
                    schedule_id: Some(sch.id.clone()),
                    tool: w.tool.clone(),
                    what: w.what.clone(),
                    reason: w.reason.clone(),
                    since: w.since,
                });
            }
        }
        out.sort_by(|a, b| a.since.total_cmp(&b.since));
        Ok(out)
    }

    /// Bots' notifications for the rail's bell: every item kept, newest first, and how many are unread.
    pub fn notifications(&self) -> Res<Value> {
        let store = crate::notifications::Store::load(&crate::notifications::default_path()).map_err(err)?;
        let unread = store.unread();
        let items: Vec<&crate::notifications::Item> = store.items.iter().rev().collect();
        Ok(json!({"items": items, "unread": unread}))
    }

    /// Mark notifications read: `ids`, or every one when `ids` is empty.
    pub fn notifications_read(&self, ids: &[String]) -> Res<()> {
        crate::notifications::Store::update(&crate::notifications::default_path(), |s| {
            s.mark_read(ids);
            Ok(())
        })
        .map_err(err)
    }

    /// The system notifications due now, marked shown, for the window to show. `looking` is the session the person
    /// has on screen in a focused window: its items are marked read and not shown.
    pub fn notifications_due(&self, looking: Option<&str>) -> Res<Vec<crate::notifications::Out>> {
        self.pull_host_notifications();
        let path = crate::notifications::default_path();
        let prefs = DesktopSettings::load(&leeway_core::config::home()).notifications.normalized();
        let now = leeway_core::util::now();
        crate::notifications::Store::update(&path, |s| {
            s.window = now;
            Ok(s.take_due(&prefs, now, |id| looking == Some(id)))
        })
        .map_err(err)
    }

    /// On an SSH host: the notifications its bots sent that the person's computer hasn't had yet, marked had.
    pub fn notifications_take(&self) -> Res<Vec<crate::notifications::Item>> {
        let path = crate::notifications::default_path();
        if !path.exists() {
            return Ok(vec![]);
        }
        crate::notifications::Store::update(&path, |s| Ok(s.take_unrelayed())).map_err(err)
    }

    /// Stop the turn running in session `id`, open in the window or in the background. Returns whether one ran here.
    pub fn stop_session(&self, id: &str) -> Res<bool> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "stop_session", json!({"id": id})));
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let sid = session.load_meta().map_err(err)?.session_id;
        Ok(match self.pool.live(&sid) {
            Some((_, shared)) if shared.busy.load(Ordering::SeqCst) => {
                shared.interrupt();
                true
            }
            _ => false,
        })
    }

    /// What the window shows for `session`, whose worker `o` is live: its transcript as saved so far (the rest
    /// arrives as the worker's events), and the approval prompt if one waits.
    fn live_opened(&self, session: &Session, o: &Open, store: &Projects) -> Res<Opened> {
        let meta = session.load_meta().map_err(err)?;
        let items = session.items().map_err(err)?;
        let (mut history, last) = crate::history::entries(&items);
        // Messages sent while the turn runs show at the end until the agent takes them in.
        history.extend(session.sent().into_iter().map(|text| Entry::User { text }));
        let config = &o.config;
        let sid = &meta.session_id;
        Ok(Opened {
            worker: o.id,
            session_id: Some(sid.clone()),
            title: meta.title.clone(),
            workdir: o.workdir.display().to_string(),
            provider: config.provider.clone(),
            model: config.model.clone(),
            history,
            meter: last.unwrap_or_else(|| meta.meter.status_line(leeway_core::compaction::cap(config, SpendBook::default_book().limits().context_tokens).or(config.context_window), meta.meter.elapsed_s)),
            transcript: Some(session.transcript_path().display().to_string()),
            project: meta.project.clone(),
            title_by: meta.title_by,
            pinned: store.is_pinned(sid),
            archived: store.is_archived(sid),
            view: store.view_of(sid).map(str::to_string),
            workbenches: o.workbenches.clone(),
            models: self.model_choices(&config.provider, &config.model, &o.workdir),
            source_dirs: o.sources.iter().map(|d| d.display().to_string()).collect(),
            permission: o.shared.mode().as_str().to_string(),
            forked_from: ForkParent::of(meta.forked_from.as_deref()),
            thread_of: ForkParent::of(meta.thread_of.as_deref()),
            busy: o.shared.busy.load(Ordering::SeqCst),
            asking: o.shared.asking.lock().map_err(err)?.clone(),
            plan: leeway_core::plan::Plan::load(&session.dir),
        })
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

    fn choices(&self, own: Option<ModelChoice>, cwd: &Path) -> Vec<ModelChoice> {
        let s = DesktopSettings::load(&home());
        let mut out: Vec<ModelChoice> = own.into_iter().collect();
        let Ok(cfg) = self.new_config(&s, cwd) else { return out };
        let Ok(probe) = (self.registry)(&cfg, cwd, Use::Probe) else { return out };
        let names = probe.provider_names();
        let keys = self.keys.lock().unwrap_or_else(|e| e.into_inner());
        let signed_in = account_info(false).signed_in;
        let entries = catalog::provider_entries(&cfg);
        // Only providers the person added offer models; the open session's own model is always there.
        let added: Vec<String> = names
            .iter()
            .filter(|n| cfg.providers.get(n.as_str()).and_then(|v| v.get("hidden")).and_then(Value::as_bool) != Some(true))
            .filter(|n| entries.iter().any(|e| &e.name == *n) || set_up_here(&probe, &keys, n, signed_in))
            .cloned()
            .collect();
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
        rest.retain(|c| !c.model.trim().is_empty());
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

    /// The switch to `value` ("provider/model"), with the person's settings for its provider.
    fn switch_to(&self, value: &str) -> Res<worker::Switch> {
        let (provider, model) = value
            .trim()
            .split_once('/')
            .map(|(p, m)| (p.trim().to_string(), m.trim().to_string()))
            .filter(|(p, m)| !p.is_empty() && !m.is_empty())
            .ok_or_else(|| format!("{value:?} is not provider/model"))?;
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        if !probe.provider_names().contains(&provider) {
            return Err(format!("unknown provider {provider:?}"));
        }
        // The address and key variable in the person's settings belong to the provider those settings pick.
        let (api_base, api_key_env) =
            if cfg.provider == provider { (cfg.api_base.clone(), cfg.api_key_env.clone()) } else { (None, None) };
        Ok(worker::Switch { provider, model, api_base, api_key_env })
    }

    /// Hand `cmd` to the open session, unless a turn is running.
    fn command(&self, cmd: Cmd) -> Res<()> {
        let open = self.pool.open.lock().map_err(err)?;
        let open = open.as_ref().ok_or("no session is open")?;
        if open.shared.busy.swap(true, Ordering::SeqCst) {
            return Err("a turn is still running; wait for it or press Stop".into());
        }
        open.tx.send(cmd).map_err(|_| {
            open.shared.busy.store(false, Ordering::SeqCst);
            "the session has stopped; open it again".to_string()
        })
    }

    /// Send the person's message in the open session. `spoken`: they said it out loud in talking mode, so the agent
    /// is told to answer in a sentence or two of plain speech (see [`leeway_core::spoken`]). While a turn runs
    /// the message joins it (steering): the model reads it before its next call.
    pub fn send_message(&self, text: &str, spoken: bool) -> Res<()> {
        if let Some(r) = self.open_host_call("send_message", json!({"text": text, "spoken": spoken})) {
            return on_host::typed(r);
        }
        let text = text.trim();
        if text.is_empty() {
            return Err("the message is empty".into());
        }
        {
            let open = self.pool.open.lock().map_err(err)?;
            let open = open.as_ref().ok_or("no session is open")?;
            if open.shared.busy.load(Ordering::SeqCst) && open.shared.steer(text) {
                return Ok(());
            }
        }
        self.command(if spoken { Cmd::Say(text.to_string()) } else { Cmd::Send(text.to_string()) })
    }

    /// The message box's permission picker: `auto` (ask only before destructive steps), `bypass` (run
    /// every call without asking) or `ask` (ask before each one), for the open session only, from its next tool call
    /// on (a call already waiting still waits for an answer). New sessions follow Settings > Session > Permissions.
    /// Returns the session's mode now.
    pub fn set_permission(&self, mode: &str) -> Res<String> {
        if let Some(r) = self.open_host_call("set_permission", json!({"mode": mode})) {
            return on_host::typed(r);
        }
        let m = leeway_core::permission::Mode::parse(mode)
            .ok_or_else(|| format!("unknown permission mode {mode:?}; use auto, bypass or ask"))?;
        let open = self.pool.open.lock().map_err(err)?;
        let open = open.as_ref().ok_or("no session is open")?;
        *open.shared.mode.lock().map_err(err)? = Some(m);
        Ok(open.shared.mode().as_str().to_string())
    }

    /// The message box's slash menu for the open session: Leeway's own commands, then its skills and plugin
    /// commands (as `/name`, which [`leeway_core::skills::slash_prompt`] turns into an ask to follow the skill).
    pub fn slash_commands(&self) -> Res<Value> {
        if let Some(r) = self.open_host_call("slash_commands", json!({})) {
            return on_host::typed(r);
        }
        let (config, workdir) = {
            let open = self.pool.open.lock().map_err(err)?;
            let open = open.as_ref().ok_or("no session is open")?;
            (open.config.clone(), open.workdir.clone())
        };
        let mut out = vec![
            json!({"name": "undo", "description": "Take back the last message and the file changes after it", "kind": "command"}),
            json!({"name": "compact", "description": "Summarize the older part of the conversation now", "kind": "command"}),
            json!({"name": "fork", "description": "Go on in a copy of this session; the original stays as it is", "kind": "command"}),
        ];
        let probe = (self.registry)(&config, &workdir, Use::Probe).map_err(err)?;
        for k in probe.skills(&workdir) {
            if out.iter().any(|c| c["name"] == k.name.as_str()) {
                continue;
            }
            let (kind, from) = skill_origin(&k.path, &home(), &workdir);
            out.push(json!({"name": k.name, "description": k.description, "kind": kind, "from": from}));
        }
        Ok(Value::Array(out))
    }

    /// Take back the last message and what the agent did after it, files included.
    pub fn undo(&self) -> Res<()> {
        if let Some(r) = self.open_host_call("undo", json!({})) {
            return on_host::typed(r);
        }
        self.command(Cmd::Undo)
    }

    /// Send the person's message number `message` (from 0; `text` as the window shows it) again as `new_text` in the
    /// open session, in place: it and everything after it are dropped first, files included where the undo history
    /// has them. Refused while a turn runs.
    pub fn edit_message(&self, message: usize, text: &str, new_text: &str) -> Res<()> {
        if let Some(r) = self.open_host_call("edit_message", json!({"message": message, "text": text, "new_text": new_text})) {
            return on_host::typed(r);
        }
        let new_text = new_text.trim();
        if new_text.is_empty() {
            return Err("the message is empty".into());
        }
        self.command(Cmd::Edit { message, text: text.to_string(), new_text: new_text.to_string() })
    }

    /// Summarize the older part of the context now.
    pub fn compact(&self) -> Res<()> {
        if let Some(r) = self.open_host_call("compact", json!({})) {
            return on_host::typed(r);
        }
        self.command(Cmd::Compact)
    }

    /// Stop the current turn: a running command is killed and the turn ends after the current model call.
    pub fn interrupt(&self) -> Res<()> {
        if let Some(r) = self.open_host_call("interrupt", json!({})) {
            return on_host::typed(r);
        }
        if let Some(open) = self.pool.open.lock().map_err(err)?.as_ref() {
            open.shared.interrupt();
        }
        Ok(())
    }

    /// Allow or decline the tool call waiting for approval.
    pub fn answer_approval(&self, worker: u64, allow: bool) -> Res<bool> {
        if let Some((key, w)) = self.on_host.from_window(worker) {
            return on_host::typed(self.host_call(&key, "answer_approval", json!({"worker": w, "allow": allow})));
        }
        let open = self.pool.open.lock().map_err(err)?;
        match open.as_ref() {
            Some(o) if o.id == worker => Ok(o.shared.answer(allow)),
            _ => Ok(false),
        }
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

    /// The `mcp_servers` entry of `name`, for project `project`'s sessions, or else for the folder of the last session.
    fn mcp_entry(&self, name: &str, project: Option<&str>) -> Res<Value> {
        let (cfg, cwd) = self.mcp_config(project)?;
        mcp_servers(&cfg, &cwd).get(name).cloned().ok_or_else(|| format!("no MCP server {name:?}"))
    }

    /// The settings a new session of `project` (or, without one, in the last session's folder) would start with.
    fn mcp_config(&self, project: Option<&str>) -> Res<(Config, PathBuf)> {
        let s = DesktopSettings::load(&home());
        let p = match project.filter(|p| !p.trim().is_empty()) {
            Some(id) => Some(Projects::load(&project::default_path()).map_err(err)?.find(id).map_err(err)?.clone()),
            None => None,
        };
        let cwd = p
            .as_ref()
            .and_then(|p| p.workdir.local_path().map(Path::to_path_buf))
            .or_else(|| s.last_workdir.clone())
            .unwrap_or_else(|| PathBuf::from("."));
        let mut cfg = self.new_config(&s, &cwd).map_err(err)?;
        if let Some(p) = &p {
            p.apply(&mut cfg);
            catalog().settle(&mut cfg, p.workbench.as_deref());
        }
        Ok((cfg, cwd))
    }

    /// A project's MCP servers, in its settings. `action` is one of `list {project}` (its own servers and those its
    /// sessions get elsewhere: config.json, plugins, its workbench, each with `from`), `add {project, name, entry}`,
    /// `remove {project, name}`, `retry {project, name}`, `login {project, name}` and `logout {project, name}`.
    pub fn project_mcp(&self, action: &str, args: Value) -> Res<Value> {
        let s = |k: &str| -> Res<String> {
            args.get(k).and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).ok_or_else(|| format!("{action} needs {k}"))
        };
        let pid = s("project")?;
        match action {
            "list" => {}
            "add" => {
                let entry = args.get("entry").cloned().ok_or("add needs entry")?;
                let name = s("name")?.replace(' ', "-");
                self.with_projects(|p| p.set_mcp_server(&pid, &name, entry).map(|_| ()))?;
            }
            "remove" => {
                let name = s("name")?;
                self.with_projects(|p| p.remove_mcp_server(&pid, &name).map(|_| ()))?;
            }
            "retry" => leeway_mcp::link::retry(&s("name")?)?,
            "login" => return serde_json::to_value(self.mcp_login_in(&s("name")?, Some(&pid))?).map_err(err),
            "logout" => {
                let name = s("name")?;
                let (url, settings) = leeway_mcp::auth::sign_in_target(&name, &self.mcp_entry(&name, Some(&pid))?)?;
                leeway_mcp::auth::logout(&url, &settings, &leeway_mcp::auth_path())?;
            }
            other => return Err(format!("unknown MCP action {other}")),
        }
        let (cfg, cwd) = self.mcp_config(Some(&pid))?;
        let sources = mcp_sources(&cfg, &cwd);
        let map: serde_json::Map<String, Value> = sources.iter().map(|(k, v, _)| (k.clone(), v.clone())).collect();
        let infos = mcp_info(&map, self.mcp_signing_in.lock().map_err(err)?.as_deref());
        let rows: Vec<Value> = sources
            .into_iter()
            .filter_map(|(name, entry, from)| {
                let info = infos.iter().find(|i| i.name == name)?;
                let mut row = serde_json::to_value(info).ok()?;
                row["from"] = json!(from);
                row["enabled"] = json!(entry.get("enabled") != Some(&Value::Bool(false)));
                if from == "project" {
                    row["entry"] = entry;
                }
                Some(row)
            })
            .collect();
        Ok(json!(rows))
    }

    fn mcp_status(&self) -> Res<Vec<McpServerInfo>> {
        Ok(self.app_info()?.mcp)
    }

    /// Sign in to the MCP server `name` in the browser. Returns the address to open, if the sign-in got that far; an
    /// `mcp_account` event says how it ended.
    pub fn mcp_login(&self, name: &str) -> Res<Option<String>> {
        self.mcp_login_in(name, None)
    }

    fn mcp_login_in(&self, name: &str, project: Option<&str>) -> Res<Option<String>> {
        self.mcp_login_entry(name, &self.mcp_entry(name, project)?)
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
            "media_add" if wb == "studio" => {
                let t = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                leeway_workbench_studio::media::add(&t("known"), &t("name"), &t("api"), &t("base"))?;
                self.push_settings_everywhere();
            }
            #[cfg(feature = "studio")]
            "media_remove" if wb == "studio" => {
                leeway_workbench_studio::media::remove(&s("id")?)?;
                self.push_settings_everywhere();
            }
            #[cfg(feature = "studio")]
            "media_base" if wb == "studio" => {
                leeway_workbench_studio::media::set_base(&s("id")?, &s("base")?)?;
                self.push_settings_everywhere();
            }
            #[cfg(feature = "studio")]
            "media_pick" if wb == "studio" => {
                let t = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                leeway_workbench_studio::media::pick(&s("kind")?, &t("provider"), &t("model"), &t("voice"))?;
                self.push_settings_everywhere();
            }
            #[cfg(feature = "studio")]
            "media_key" if wb == "studio" => {
                let var = leeway_workbench_studio::media::key_env(&s("id")?)?;
                let key = args.get("key").and_then(Value::as_str).unwrap_or("").trim().to_string();
                let mut ks = self.keys.lock().map_err(err)?;
                ks.set(&var, &key);
                if !key.is_empty() {
                    leeway_log::redact::remember(&var, &key);
                }
                leeway_providers::http::set_api_key(&var, (!key.is_empty()).then(|| key.clone()));
                ks.save(&home()).map_err(err)?;
                drop(ks);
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
            // A key Settings > Providers holds (OpenAI's, Gemini's or Groq's, once added there) is the one Studio uses.
            let providers = read_home_config().ok().and_then(|c| c.get("providers").cloned()).unwrap_or(Value::Null);
            let held: Vec<String> = [("openai", "OPENAI_API_KEY"), ("gemini", "GEMINI_API_KEY"), ("groq", "GROQ_API_KEY")]
                .into_iter()
                .filter(|(name, _)| providers[*name].is_object() && providers[*name].get("hidden").and_then(Value::as_bool) != Some(true))
                .map(|(_, var)| var.to_string())
                .collect();
            out["studio"] = leeway_workbench_studio::voices::view(&held);
        }
        Ok(out)
    }

    fn mcp_login_entry(&self, name: &str, entry: &Value) -> Res<Option<String>> {
        let (url, settings) = leeway_mcp::auth::sign_in_target(name, entry)?;
        {
            let mut busy = self.mcp_signing_in.lock().map_err(err)?;
            if let Some(other) = busy.as_ref() {
                return Err(format!("a sign-in to {other} is already waiting in the browser"));
            }
            *busy = Some(name.to_string());
        }
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let busy = self.mcp_signing_in.clone();
        let sink = self.sink.clone();
        let name = name.to_string();
        std::thread::Builder::new()
            .name("leeway-mcp-login".into())
            .spawn(move || {
                let open = |u: &str| {
                    let _ = tx.send(u.to_string());
                    if !open_url(u) {
                        eprintln!("leeway: to sign in to {name}, open {u}");
                    }
                };
                let got = leeway_mcp::auth::login(
                    &name,
                    &url,
                    &settings,
                    &leeway_mcp::auth_path(),
                    &open,
                    Duration::from_secs(600),
                );
                if let Ok(mut b) = busy.lock() {
                    *b = None;
                }
                sink(match got {
                    Ok(_) => json!({"kind": "mcp_account", "server": name}),
                    Err(e) => json!({"kind": "mcp_account", "server": name, "error": e}),
                });
            })
            .map_err(err)?;
        match rx.recv_timeout(Duration::from_secs(20)) {
            Ok(u) => Ok(Some(u)),
            // The sign-in stopped before it had an address (discovery failed); the event says why.
            Err(_) => Ok(None),
        }
    }

    /// Try now to reach the MCP server `name` again, where an open session gave up on it.
    pub fn mcp_retry(&self, name: &str) -> Res<Vec<McpServerInfo>> {
        leeway_mcp::link::retry(name)?;
        self.mcp_status()
    }

    pub fn mcp_logout(&self, name: &str) -> Res<Vec<McpServerInfo>> {
        let (url, settings) = leeway_mcp::auth::sign_in_target(name, &self.mcp_entry(name, None)?)?;
        leeway_mcp::auth::logout(&url, &settings, &leeway_mcp::auth_path())?;
        self.mcp_status()
    }

    // ---- review comments on diffs (docs/review-comments.md) -----------------------------------------------------------

    /// The review store of `workdir`'s repository (one of the open session's folders), or of the session's working
    /// folder; with the session's id and project, which a new thread records.
    fn reviews(&self, workdir: Option<&str>) -> Res<(Reviews, Option<String>, Option<String>)> {
        let open = self.pool.open.lock().map_err(err)?;
        let o = open.as_ref().ok_or("no session is open")?;
        let session = o.shared.session_id.lock().map_err(err)?.clone();
        let activity = o.shared.activity.lock().map_err(err)?.clone().unwrap_or(Value::Null);
        let project = activity["session"]["project"]["id"].as_str().map(str::to_string);
        let dir = match workdir.map(str::trim).filter(|w| !w.is_empty()) {
            // Only the session's folders (its working folder and its source folders) or their repositories.
            Some(w) => {
                let dir = check_dir(w)?;
                let root = review::repo_root(&dir);
                let ours = std::iter::once(&o.workdir).chain(o.sources.iter()).any(|f| {
                    let f = f.canonicalize().unwrap_or_else(|_| f.clone());
                    dir.starts_with(&f) || review::repo_root(&f) == root
                });
                if !ours {
                    return Err(format!("{w} is not one of this session's folders"));
                }
                dir
            }
            None => o.workdir.clone(),
        };
        Ok((Reviews::for_folder(&dir), session, project))
    }

    /// The review threads of the repository, each with where it sits in `diff` (the diff it was made on when None).
    pub fn review_threads(&self, workdir: Option<&str>, diff: Option<&DiffRef>, include_resolved: bool) -> Res<ReviewList> {
        let (r, _, _) = self.reviews(workdir)?;
        let threads = r.placed(diff, include_resolved).map_err(err)?;
        Ok(ReviewList {
            repo: r.repo.display().to_string(),
            threads: threads.into_iter().map(|(thread, place)| PlacedThread { thread, place }).collect(),
        })
    }

    /// Start a thread on the lines `anchor` names, with the person's first comment.
    pub fn review_add(&self, workdir: Option<&str>, anchor: Anchor, body: &str) -> Res<Thread> {
        let (r, session, project) = self.reviews(workdir)?;
        r.add(anchor, body, session.as_deref(), project.as_deref()).map_err(err)
    }

    pub fn review_reply(&self, workdir: Option<&str>, thread: &str, body: &str) -> Res<Thread> {
        let (r, _, _) = self.reviews(workdir)?;
        r.reply(thread, Author::User, body, None).map_err(err)
    }

    pub fn review_edit(&self, workdir: Option<&str>, thread: &str, comment: &str, body: &str) -> Res<Thread> {
        let (r, _, _) = self.reviews(workdir)?;
        r.edit(thread, comment, body).map_err(err)
    }

    /// Delete one of the person's comments; None when that was the thread's last and the thread went with it.
    pub fn review_delete(&self, workdir: Option<&str>, thread: &str, comment: &str) -> Res<Option<Thread>> {
        let (r, _, _) = self.reviews(workdir)?;
        r.delete(thread, comment).map_err(err)
    }

    pub fn review_resolve(&self, workdir: Option<&str>, thread: &str, resolved: bool) -> Res<Thread> {
        let (r, _, _) = self.reviews(workdir)?;
        r.resolve(thread, Author::User, resolved, None, None).map_err(err)
    }

    /// Send open threads to the open session as one message: `threads` when given, else the ones with something new
    /// from the person. Returns how many went.
    pub fn review_send(&self, workdir: Option<&str>, threads: Option<&[String]>, diff: Option<&DiffRef>) -> Res<usize> {
        let (r, _, _) = self.reviews(workdir)?;
        let list = r.to_send(threads, diff).map_err(err)?;
        if list.is_empty() {
            return Err("there are no open review comments to send".into());
        }
        let shown = diff.cloned().unwrap_or_else(|| list[0].0.anchor.diff.clone());
        self.send_message(&review::message(&list, &shown), false)?;
        let ids: Vec<String> = list.iter().map(|(t, _)| t.id.clone()).collect();
        r.mark_sent(&ids).map_err(err)?;
        Ok(ids.len())
    }

    // ---- replies: hook stats, forks and bookmarks -------------------------------------------------------------------

    /// The hooks that ran in the turn that ended with the reply whose key is `reply_key` (see
    /// [`leeway_core::hooks::reply_key`]). `found` is false for a reply from before hook stats were kept.
    pub fn hook_stats(&self, session_id: &str, reply_key: &str) -> Res<HookStatsReply> {
        if let Some(key) = self.session_on_host(session_id) {
            let args = json!({"session_id": session_id, "reply_key": reply_key});
            return on_host::typed(self.host_call(&key, "hook_stats", args));
        }
        let session = Session::find(&Session::root(), session_id.trim()).map_err(err)?;
        Ok(match session.hook_stats(reply_key.trim()) {
            Some((stats, at)) => {
                HookStatsReply { found: true, recorded: Some(at), rows: stats.rows, runs: session.hook_runs_of(reply_key.trim()) }
            }
            None => HookStatsReply { found: false, recorded: None, rows: vec![], runs: vec![] },
        })
    }

    /// Fork a session at a reply: a new session with the conversation up to and including that turn, opened in place
    /// of the current one. The original session is left as it was.
    pub fn fork_session(&self, session_id: &str, turn: usize, reply_key: &str) -> Res<Opened> {
        self.not_busy()?;
        let root = Session::root();
        let session = Session::find(&root, session_id.trim()).map_err(err)?;
        let items = leeway_core::agent::parse_transcript(&std::fs::read(session.transcript_path()).map_err(err)?)?;
        let cut = crate::history::fork_point(&items, turn, reply_key.trim()).ok_or(
            "that reply is no longer in the session's context (compaction folded it into a summary), so the \
             session can't be forked there; fork from a later reply",
        )?;
        let fork = session.fork_at(&root, cut).map_err(err)?;
        let id = fork.load_meta().map_err(err)?.session_id;
        self.resume_session(&id)
    }

    /// Fork a session just before one of the person's messages: a new session holding the conversation as it stood
    /// when they sent it, opened in place of the current one, for them to send the message again, changed (the window
    /// puts it back in the message box). `message` counts their messages from 0 and `text` is the one shown, which
    /// picks the right message when compaction has folded earlier ones away. The original session is left as it was.
    pub fn fork_before_message(&self, session_id: &str, message: usize, text: &str) -> Res<Opened> {
        self.not_busy()?;
        let root = Session::root();
        let session = Session::find(&root, session_id.trim()).map_err(err)?;
        let items = session.items().map_err(err)?;
        let at = crate::history::message_point(&items, message, text).ok_or(
            "that message is no longer in the session's context (compaction folded it into a summary), so the \
             session can't be forked there; fork from a later message",
        )?;
        let fork = session.fork_at(&root, at).map_err(err)?;
        let id = fork.load_meta().map_err(err)?.session_id;
        self.resume_session(&id)
    }

    /// Go on in a copy of a session: the whole conversation, in a new session opened in place of the current one (the
    /// `/fork` command). The original session is left as it was.
    pub fn fork_copy(&self, session_id: &str) -> Res<Opened> {
        self.not_busy()?;
        let root = Session::root();
        let session = Session::find(&root, session_id.trim()).map_err(err)?;
        let n = session.items().map_err(err)?.len();
        let fork = session.fork_at(&root, n).map_err(err)?;
        let id = fork.load_meta().map_err(err)?.session_id;
        self.resume_session(&id)
    }

    /// A fork is refused while a turn runs in the open session: the transcript is still being written.
    fn not_busy(&self) -> Res<()> {
        if let Some(open) = self.pool.open.lock().map_err(err)?.as_ref() {
            if open.shared.busy.load(Ordering::SeqCst) {
                return Err("a turn is still running; wait for it or press Stop, then fork".into());
            }
        }
        Ok(())
    }

    /// Every bookmark, newest first, with its session's title and project when the session is still there. A chat on
    /// an SSH host is looked up on the host while it is connected, and waits for it otherwise.
    pub fn list_bookmarks(&self) -> Res<Vec<BookmarkRow>> {
        let store = Bookmarks::load(&bookmarks::default_path()).map_err(err)?;
        let root = Session::root();
        let here: Vec<Option<_>> = store
            .bookmarks
            .iter()
            .map(|b| Session::find_exact(&root, &b.session_id).and_then(|s| s.load_meta().ok()))
            .collect();
        let on_hosts = if here.iter().any(Option::is_none) {
            let q = SessionQuery { include_archived: true, include_threads: true, limit: Some(100_000), ..SessionQuery::default() };
            self.host_sessions(&q)
        } else {
            Vec::new()
        };
        let connected = self.hosts.relays();
        let mut rows: Vec<BookmarkRow> = store
            .bookmarks
            .into_iter()
            .zip(here)
            .map(|(b, meta)| {
                let (exists, title, project, waiting_for) = match meta {
                    Some(m) => (true, m.title, m.project, None),
                    None => match on_hosts.iter().find(|r| r.id == b.session_id) {
                        Some(r) => (true, r.title.clone(), r.project.clone(), None),
                        None => {
                            let offline = b.host.clone().filter(|k| !connected.iter().any(|(c, _)| c == k));
                            (false, None, None, offline)
                        }
                    },
                };
                BookmarkRow { exists, title, project, waiting_for, bookmark: b }
            })
            .collect();
        rows.sort_by(|a, b| b.bookmark.created.partial_cmp(&a.bookmark.created).unwrap_or(std::cmp::Ordering::Equal));
        Ok(rows)
    }

    /// Bookmark a reply: `text` is the reply, `message` the message it answers, `turn` which turn of the session.
    pub fn add_bookmark(&self, session_id: &str, turn: usize, text: &str, message: &str) -> Res<Bookmark> {
        let _held = self.bookmarks.lock().map_err(err)?;
        let path = bookmarks::default_path();
        let mut store = Bookmarks::load(&path).map_err(err)?;
        let mut b = store.add(session_id, turn, text, message).map_err(err)?;
        if let Some(key) = self.session_on_host(session_id) {
            b.host = Some(key);
            if let Some(kept) = store.bookmarks.iter_mut().find(|k| k.id == b.id) {
                kept.host = b.host.clone();
            }
        }
        store.save(&path).map_err(err)?;
        Ok(b)
    }

    /// Take a bookmark off. Returns whether there was one.
    pub fn remove_bookmark(&self, id: &str) -> Res<bool> {
        let _held = self.bookmarks.lock().map_err(err)?;
        let path = bookmarks::default_path();
        let mut store = Bookmarks::load(&path).map_err(err)?;
        let gone = store.remove(id);
        if gone {
            store.save(&path).map_err(err)?;
        }
        Ok(gone)
    }

    /// Where a new terminal opens: a project's working folder (on this computer or, for a project kept on another
    /// computer, there over SSH), else the open session's working folder, else the last folder used, else the home
    /// folder. Its title and project come with it.
    fn terminal_place(&self, project: Option<&str>) -> Res<(HostPlace, String, Option<String>)> {
        if let Some(id) = project.map(str::trim).filter(|p| !p.is_empty()) {
            let store = Projects::load(&project::default_path()).map_err(err)?;
            let p = store.find(id).map_err(err)?;
            return Ok((p.workdir.place(), p.name.clone(), Some(p.id.clone())));
        }
        if let Some(open) = self.pool.open.lock().map_err(err)?.as_ref() {
            let place = HostPlace::local(&open.workdir);
            let title = place.name();
            return Ok((place, title, None));
        }
        let dir = DesktopSettings::load(&home()).last_workdir.filter(|d| d.is_dir()).unwrap_or_else(leeway_host::home_dir);
        let place = HostPlace::local(&dir);
        let title = place.name();
        Ok((place, title, None))
    }

    /// Open a terminal (see [`Backend::terminal_place`] for where), sized `cols`×`rows` cells. The window's
    /// Settings > Appearance > Terminal say how many lines it keeps (`scrollback`, 10,000 when unset) and its
    /// character set; a terminal in UTF-8 gets a UTF-8 locale when the app has none.
    pub fn terminal_open(&self, project: Option<&str>, cols: u16, rows: u16, scrollback: Option<u32>, charset: Option<&str>) -> Res<TerminalInfo> {
        if let Some(p) = self.project_on_host(project)? {
            return self.host_terminal_open(&p, json!({"cols": cols, "rows": rows, "scrollback": scrollback, "charset": charset}));
        }
        let (place, title, project) = self.terminal_place(project)?;
        let utf8 = charset.is_none_or(|c| c.trim().eq_ignore_ascii_case("utf-8"));
        let shell = Shell { locale: utf8.then(leeway_host::pty::utf8_locale).flatten(), ..Shell::default() };
        let keep = crate::terminals::kept_bytes(scrollback.unwrap_or(10_000));
        let size = Size { cols, rows };
        if let Some(k) = self.keeper.get() {
            match k.open(self.terminals.new_id(), &place, &title, project.clone(), size, &shell, keep) {
                Ok(opened) => return opened,
                // Without the keeper the terminal still opens, here; it ends when the app quits.
                Err(e) => tracing::warn!("terminal keeper: {e}"),
            }
        }
        self.terminals.open(&place, &title, project, size, &shell, keep)
    }

    /// Run the window's terminals on this computer in the terminal keeper (see [`crate::keeper`]), so they keep
    /// running when the app quits and come back when it opens again. The desktop app does this once, at start.
    pub fn keep_terminals(&self) {
        let _ = self.keeper.set(crate::keeper::Keeper::standard(self.sink.clone()));
    }

    /// Type into a terminal; `charset` is the terminal's character set (Settings > Appearance > Terminal).
    pub fn terminal_write(&self, id: u64, data: &str, charset: Option<&str>) -> Res<()> {
        if let Some(r) = self.host_terminal_call(id, "terminal_write", json!({"data": data, "charset": charset})) {
            return r.map(drop);
        }
        if let Some(r) = self.keeper.get().and_then(|k| k.write(id, data, charset)) {
            return r;
        }
        self.terminals.write(id, data, charset)
    }

    pub fn terminal_resize(&self, id: u64, cols: u16, rows: u16) -> Res<()> {
        if let Some(r) = self.host_terminal_call(id, "terminal_resize", json!({"cols": cols, "rows": rows})) {
            return r.map(drop);
        }
        if let Some(r) = self.keeper.get().and_then(|k| k.resize(id, Size { cols, rows })) {
            return r;
        }
        self.terminals.resize(id, Size { cols, rows })
    }

    /// Close a terminal; one on a host ends there, so it can be closed only while the host is connected.
    pub fn terminal_close(&self, id: u64) -> Res<()> {
        if let Some(r) = self.host_terminal_call(id, "terminal_close", json!({})) {
            r?;
            self.host_terms.remove(id);
            return Ok(());
        }
        if let Some(r) = self.keeper.get().and_then(|k| k.close(id)) {
            return r;
        }
        self.terminals.close(id)
    }

    /// This computer's terminals (the app's own and the keeper's) and those of connected hosts, oldest first.
    pub fn terminal_list(&self) -> Res<Vec<TerminalInfo>> {
        let mut list = self.terminals.list()?;
        if let Some(k) = self.keeper.get() {
            list.extend(k.list(&|| self.terminals.new_id()));
        }
        list.extend(self.host_terminals());
        list.sort_by_key(|t| t.id);
        Ok(list)
    }

    pub fn terminal_buffer(&self, id: u64) -> Res<Buffer> {
        if let Some(r) = self.host_terminal_call(id, "terminal_buffer", json!({})) {
            return serde_json::from_value(r?).map_err(err);
        }
        if let Some(r) = self.keeper.get().and_then(|k| k.buffer(id)) {
            return r;
        }
        self.terminals.buffer(id)
    }

    /// How many shells still run in this backend's terminals.
    pub fn terminals_running_here(&self) -> usize {
        self.terminals.running()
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
            "voice_status" => {
                let prefs = DesktopSettings::load(&home()).voice;
                // Voice was turned on before a model was added (the voice for spoken replies): fetch what is missing.
                let d = leeway_voice::state();
                if prefs.enabled && !d.running && d.error.is_none() && !leeway_voice::ready(&voice_models(), &prefs) {
                    let _ = leeway_voice::start(&voice_models(), &prefs);
                }
                out(leeway_voice::status(&voice_models(), &prefs))
            }
            // Download again after an error, with the settings as saved.
            "voice_download" => {
                let prefs = DesktopSettings::load(&home()).voice;
                if !prefs.enabled {
                    return Err("Voice is off".into());
                }
                leeway_voice::start(&voice_models(), &prefs)?;
                out(leeway_voice::status(&voice_models(), &prefs))
            }
            "voice_delete" => {
                let prefs = DesktopSettings::load(&home()).voice;
                if prefs.enabled {
                    return Err("Turn voice off before deleting its models".into());
                }
                leeway_voice::delete(&voice_models())?;
                out(leeway_voice::status(&voice_models(), &prefs))
            }
            // The microphone, for a message box or a window's voice panel (`owner`): start (dictation, or talking
            // mode with `talk`), stop (listen `id`, when given), and what has been heard so far.
            "voice_listen_start" => {
                #[cfg(feature = "voice")]
                {
                    let talk = args.get("talk").and_then(Value::as_bool).unwrap_or(false);
                    let owner = args.get("owner").and_then(Value::as_str).unwrap_or_default();
                    out(leeway_voice::listen::start(&voice_models(), &DesktopSettings::load(&home()).voice, talk, owner)?)
                }
                #[cfg(not(feature = "voice"))]
                {
                    Err("Voice input runs in the desktop app".into())
                }
            }
            "voice_listen_stop" => {
                #[cfg(feature = "voice")]
                {
                    out(leeway_voice::listen::stop(args.get("id").and_then(Value::as_u64)))
                }
                #[cfg(not(feature = "voice"))]
                {
                    out(serde_json::json!({"listening": false}))
                }
            }
            // Talking mode: say the reply `id`, whose text so far is `text` (all of it once `done`); and stop saying.
            // Settings > Voice models previews a voice by passing it as `voice`.
            "voice_speak" => {
                #[cfg(feature = "voice")]
                {
                    let id = args.get("id").and_then(Value::as_str).unwrap_or_default();
                    let text = args.get("text").and_then(Value::as_str).unwrap_or_default();
                    let done = args.get("done").and_then(Value::as_bool).unwrap_or(false);
                    let mut prefs = DesktopSettings::load(&home()).voice;
                    if let Some(voice) = args.get("voice").and_then(Value::as_str) {
                        if !leeway_voice::is_voice(voice) {
                            return Err(format!("No voice named {voice}"));
                        }
                        prefs.voice = voice.to_string();
                    }
                    leeway_voice::speak::say(&voice_models(), &prefs, id, text, done)?;
                    out(Value::Null)
                }
                #[cfg(not(feature = "voice"))]
                {
                    Err("Spoken replies run in the desktop app".into())
                }
            }
            "voice_hush" => {
                #[cfg(feature = "voice")]
                leeway_voice::speak::hush();
                out(Value::Null)
            }
            // The voice panel's recording of what the person said: play turn `index` of the last listen back.
            "voice_play_turn" => {
                #[cfg(feature = "voice")]
                {
                    let index = args.get("index").and_then(Value::as_u64).unwrap_or_default() as usize;
                    let sound = leeway_voice::listen::recording(index).ok_or("That recording is gone")?;
                    leeway_voice::speak::play(sound)?;
                    out(Value::Null)
                }
                #[cfg(not(feature = "voice"))]
                {
                    Err("Recordings play in the desktop app".into())
                }
            }
            "voice_listen_poll" => {
                #[cfg(feature = "voice")]
                {
                    out(leeway_voice::listen::poll())
                }
                #[cfg(not(feature = "voice"))]
                {
                    out(serde_json::json!({"listening": false}))
                }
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
            "browser_download" => out(crate::browsers::download_now()),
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
    /// Start running scheduled sessions in this program (once). `kind` is `app` or `serve`.
    /// Let the browser ask which Chrome to use, and keep a downloaded Chrome up to date (the app and `leeway serve` call
    /// this once at start; see [`crate::browsers`]).
    pub fn start_browser(&self) {
        crate::browsers::start(&self.sink);
    }

    pub fn start_scheduler(&self, kind: &str) {
        self.scheduler_as(kind).start();
        // This program is the app: it carries work between bots on different computers.
        crate::bot_post::start(self.hosts.clone(), self.on_host.clone(), self.registry.clone(), self.pool.thread_host());
    }

    /// This program's scheduler, made as `kind` the first time; it reaches SSH hosts through the app's connections.
    fn scheduler_as(&self, kind: &str) -> Arc<Scheduler> {
        self.scheduler
            .get_or_init(|| {
                let s = Scheduler::new(self.registry.clone(), self.sink.clone(), kind);
                s.reach_hosts(crate::host_runs::HostRuns::new(self.hosts.clone(), self.on_host.clone()));
                s.wake_through(self.pool.thread_host());
                s
            })
            .clone()
    }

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

    /// The hosts that are always connected: every host in Settings > SSH hosts, and every host a project's folder
    /// is on.
    fn host_targets(&self) -> Vec<String> {
        let mut targets: Vec<String> =
            leeway_host::hosts::HostsFile::load().unwrap_or_default().hosts.into_iter().map(|h| h.name).collect();
        if let Ok(store) = Projects::load(&project::default_path()) {
            for p in &store.projects {
                for f in std::iter::once(&p.workdir).chain(p.sources.iter()) {
                    if let project::Folder::Ssh { host, .. } = f {
                        if !targets.iter().any(|t| crate::remote::key(t) == crate::remote::key(host)) {
                            targets.push(host.clone());
                        }
                    }
                }
            }
        }
        targets
    }

    /// The folders in one folder, on this computer or (with `host`) on an SSH host through its relay: the folder
    /// browser a project's folders are picked with. With `name`, that folder is made first and its listing returned.
    pub fn browse_folder(&self, a: Browse) -> Res<Value> {
        let host = a.host.as_deref().map(str::trim).filter(|h| !h.is_empty());
        if let Some(host) = host {
            let relay = self.hosts.relay(host).ok_or_else(|| format!("{host} isn't connected."))?;
            let args = serde_json::json!({"path": a.path, "hidden": a.hidden, "name": a.name});
            return relay.call("browse_folder", args, std::time::Duration::from_secs(20));
        }
        let path = a.path.as_deref().unwrap_or("");
        let listing = match a.name.as_deref() {
            Some(name) => crate::browse::make(path, name, a.hidden)?,
            None => crate::browse::list(path, a.hidden)?,
        };
        serde_json::to_value(listing).map_err(err)
    }

    /// Connect every host that should be connected (see [`crate::remote`]), each on its own thread. The desktop app
    /// and `leeway serve` call this once they start.
    pub fn start_hosts(&self) {
        self.hosts.start(&self.host_targets());
    }

    /// The SSH hosts and their connections (see [`crate::remote`]).
    pub fn ssh_hosts(&self) -> &crate::remote::Hosts {
        &self.hosts
    }

    /// Settings > SSH hosts: `list`; `save` (`entry`, `original` when editing, `password` to keep or `forget_password`);
    /// `remove`; and for one host (`name`): `connect` (also Install, after a failed install), `trust` (accept its key)
    /// and `stop`; `set_downloads` (`url`, or none for the GitHub release). Each answers with the list, as `list` does;
    /// connections change after, as `hosts` events.
    pub fn hosts(&self, action: &str, args: Value) -> Res<Value> {
        use leeway_host::hosts::{HostEntry, HostsFile};
        #[derive(Deserialize)]
        struct Save {
            entry: HostEntry,
            #[serde(default)]
            original: Option<String>,
            #[serde(default)]
            password: Option<String>,
            #[serde(default)]
            forget_password: bool,
        }
        #[derive(Deserialize)]
        struct Name {
            name: String,
        }
        #[derive(Deserialize)]
        struct Url {
            #[serde(default)]
            url: Option<String>,
        }
        fn arg<T: for<'de> Deserialize<'de>>(args: Value) -> Res<T> {
            serde_json::from_value(args).map_err(|e| format!("bad arguments: {e}"))
        }
        let name = |args: Value| -> Res<String> {
            let n = arg::<Name>(args)?.name;
            leeway_host::ssh::check_target(&n)?;
            Ok(n)
        };
        match action {
            "list" => {}
            "save" => {
                let a: Save = arg(args)?;
                let mut file = HostsFile::load()?;
                let kept = file.upsert(&a.entry, a.original.as_deref())?;
                let password = a.password.filter(|p| !p.is_empty());
                if password.is_some() && !crate::secrets::available() {
                    return Err("this Leeway can't keep passwords; use the desktop app, or a key".into());
                }
                file.save()?;
                if let Some(old) = a.original.as_deref().filter(|o| !o.eq_ignore_ascii_case(&kept.name)) {
                    let _ = crate::secrets::set_password(old, None);
                    self.hosts.forget(old);
                }
                if let Some(p) = password {
                    crate::secrets::set_password(&kept.name, Some(&p))?;
                } else if a.forget_password {
                    crate::secrets::set_password(&kept.name, None)?;
                } else if kept.auth != leeway_host::hosts::Auth::Password {
                    let _ = crate::secrets::set_password(&kept.name, None);
                }
                if self.hosts.started() {
                    self.hosts.connect(&kept.name);
                }
            }
            "remove" => {
                let n = name(args)?;
                let mut file = HostsFile::load()?;
                if file.remove(&n) {
                    file.save()?;
                }
                let _ = crate::secrets::set_password(&n, None);
                let used = self.host_targets().iter().any(|t| crate::remote::key(t) == crate::remote::key(&n));
                if used {
                    self.hosts.sync(&self.host_targets());
                } else {
                    self.hosts.forget(&n);
                }
            }
            "import" => {
                let n = name(args)?;
                let config = leeway_host::sshconfig::hosts(&leeway_host::sshconfig::user_config());
                let mut file = HostsFile::load()?;
                let c = file
                    .importable(&config)
                    .into_iter()
                    .find(|c| c.name.eq_ignore_ascii_case(&n))
                    .ok_or_else(|| match file.get(&n) {
                        Some(_) => format!("{n} is already added"),
                        None => format!("~/.ssh/config names no host {n}"),
                    })?
                    .clone();
                // Only the name: the rest keeps coming from ~/.ssh/config, as ssh reads it.
                file.upsert(&HostEntry { name: c.name.clone(), ..Default::default() }, None)?;
                file.save()?;
                if self.hosts.started() {
                    self.hosts.connect(&c.name);
                }
            }
            "connect" => self.hosts.connect(&name(args)?),
            "trust" => self.hosts.trust(&name(args)?),
            "stop" => self.hosts.stop(&name(args)?),
            "set_downloads" => {
                let url = arg::<Url>(args)?.url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
                if let Some(u) = &url {
                    if !(u.starts_with("https://") || u.starts_with("http://") || u.starts_with("file://")) {
                        return Err("the download address must start with https://".into());
                    }
                    if u.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\'' || c == '"') {
                        return Err("the download address can't have spaces or quotes in it".into());
                    }
                }
                let mut file = HostsFile::load()?;
                file.downloads = url;
                file.save()?;
            }
            other => return Err(format!("unknown hosts action: {other}")),
        }
        self.host_list()
    }

    fn host_list(&self) -> Res<Value> {
        let file = leeway_host::hosts::HostsFile::load()?;
        let config = leeway_host::sshconfig::hosts(&leeway_host::sshconfig::user_config());
        let statuses = self.hosts.statuses();
        let rows: Vec<Value> = file
            .rows(&config)
            .into_iter()
            .map(|r| {
                let k = crate::remote::key(&r.name);
                let status = statuses
                    .iter()
                    .find(|s| s.name == k)
                    .cloned()
                    .unwrap_or(crate::remote::HostStatus { name: k, ..Default::default() });
                let password = r.auth == leeway_host::hosts::Auth::Password
                    && crate::secrets::password(&r.name).ok().flatten().is_some();
                let mut v = serde_json::to_value(&r).unwrap_or_default();
                v["status"] = serde_json::to_value(status).unwrap_or_default();
                v["password_saved"] = json!(password);
                v
            })
            .collect();
        // Hosts connected for a project's folder that neither list names.
        let named: Vec<String> = rows.iter().filter_map(|r| r["name"].as_str()).map(crate::remote::key).collect();
        let extra: Vec<Value> = statuses
            .iter()
            .filter(|s| !named.contains(&s.name))
            .map(|s| json!({"name": s.name, "leeway": false, "ssh_config": false, "hostname": s.name, "auth": "key",
                            "entry": {"name": s.name}, "status": s, "password_saved": false}))
            .collect();
        let version = crate::remote::relay_version();
        Ok(json!({
            "hosts": rows.into_iter().chain(extra).collect::<Vec<_>>(),
            "importable": file.importable(&config),
            "downloads": file.downloads,
            "default_downloads": leeway_host::install::DEFAULT_DOWNLOADS,
            "version": version,
            "passwords": crate::secrets::available(),
        }))
    }

    fn scheduler(&self) -> Arc<Scheduler> {
        self.scheduler_as("app")
    }

    /// A schedule suggested from the person's recent chats (see [`crate::recommend`]), for the new-schedule dialog
    /// to open with; nothing is created. `{"suggestion": null}` when the model saw nothing worth scheduling. The call
    /// goes to the fast tier's model when there is one, else to the model new sessions use.
    fn recommend_schedule(&self, project: Option<&str>) -> Res<Value> {
        let projects = Projects::load(&project::default_path()).map_err(err)?;
        let chats = crate::recommend::recent_chats(&Session::root(), &projects, project);
        if chats.is_empty() {
            return Err(if project.is_some() { "This project has no chats to recommend from yet." } else { "There are no chats to recommend from yet." }.into());
        }
        let existing = Schedules::load(&sched::default_path()).map_err(|e| format!("{e:#}"))?.schedules;
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        let ask = |cfg: &Config| -> Res<Option<crate::recommend::Suggestion>> {
            let provider = probe.provider(cfg).map_err(|e| format!("{e:#}"))?;
            crate::recommend::recommend(provider.as_ref(), cfg, &chats, &projects, &existing).map(|(s, _)| s).map_err(|e| e.to_string())
        };
        // The cheapest selected model first; the usual one if there is none or it fails.
        let fast = leeway_core::suggest::choose(&cfg, &probe).map(|c| leeway_core::catalog::subagent_config(&cfg, &c));
        let found = match fast.map(|f| ask(&f)) {
            Some(Ok(s)) => s,
            _ => ask(&cfg)?,
        };
        Ok(json!({"suggestion": found, "chats": chats.len()}))
    }

    /// The Scheduled page's actions: `list`, `create`, `edit`, `remove`, `pause`, `resume`, `run_now`, `stop`,
    /// `answer` (allow or decline the tool call a run is waiting on), `preview` (the next runs of a recurrence
    /// being edited, before its `ends` if given, as Unix seconds) and `recommend` (a schedule suggested from recent chats; nothing is made).
    pub fn schedules(&self, action: &str, args: Value) -> Res<Value> {
        let path = sched::default_path();
        let e = |e: anyhow::Error| format!("{e:#}");
        let key = || -> Res<String> {
            args.get("key").and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).ok_or_else(|| format!("{action} needs key"))
        };
        let draft = || -> Res<sched::Draft> { serde_json::from_value(args.get("draft").cloned().unwrap_or(json!({}))).map_err(|e| format!("bad schedule: {e}")) };
        let row = |s: &sched::Schedule| serde_json::to_value(ScheduleRow::of(s)).map_err(err);
        let changed = |v: Res<Value>| {
            if v.is_ok() {
                (self.sink)(json!({"kind": "schedules"}));
            }
            v
        };
        match action {
            "list" => {
                let all = Schedules::load(&path).map_err(e)?;
                let rows: Vec<ScheduleRow> = all.schedules.iter().map(ScheduleRow::of).collect();
                let runners: Vec<&sched::Runner> = all.live_runners();
                Ok(json!({"schedules": rows, "runners": runners, "timezone": sched::system_timezone(), "now": leeway_core::util::now()}))
            }
            "create" => changed(row(&Schedules::update(&path, |all| all.create(draft().map_err(anyhow::Error::msg)?)).map_err(e)?)),
            "edit" => changed(row(&Schedules::update(&path, |all| all.edit(&key().map_err(anyhow::Error::msg)?, draft().map_err(anyhow::Error::msg)?)).map_err(e)?)),
            "pause" | "resume" => {
                let d = sched::Draft { paused: Some(action == "pause"), ..sched::Draft::default() };
                changed(row(&Schedules::update(&path, |all| all.edit(&key().map_err(anyhow::Error::msg)?, d)).map_err(e)?))
            }
            "remove" => changed(row(&Schedules::update(&path, |all| all.remove(&key().map_err(anyhow::Error::msg)?)).map_err(e)?)),
            "run_now" => changed(Ok(json!({"run": self.scheduler().run_now(&key()?).map_err(e)?}))),
            "stop" => {
                let run = args.get("run").and_then(Value::as_str).ok_or("stop needs run")?;
                self.scheduler().stop(&key()?, run).map_err(e)?;
                changed(Ok(json!({})))
            }
            "answer" => {
                let run = args.get("run").and_then(Value::as_str).ok_or("answer needs run")?;
                let allow = args.get("allow").and_then(Value::as_bool).ok_or("answer needs allow")?;
                crate::scheduler::answer(&path, &key()?, run, allow).map_err(e)?;
                changed(Ok(json!({})))
            }
            "preview" => {
                let when: sched::Recurrence = serde_json::from_value(args.get("when").cloned().unwrap_or(Value::Null)).map_err(|e| format!("bad recurrence: {e}"))?;
                let when = when.normalized().map_err(e)?;
                let tz = jiff::tz::TimeZone::system();
                let ends = match args.get("ends").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()) {
                    Some(t) => Some(sched::parse_end(t, &tz).map_err(e)?),
                    None => None,
                };
                let mut at = leeway_core::util::now();
                let mut next = vec![];
                while next.len() < 3 {
                    let Some(n) = when.next_after(&tz, at).filter(|n| ends.is_none_or(|e| *n <= e)) else { break };
                    next.push(n);
                    at = n;
                }
                Ok(json!({"describe": when.describe(), "next": next, "ends": ends}))
            }
            "recommend" => {
                let project = args.get("project").and_then(Value::as_str).filter(|p| !p.is_empty());
                self.recommend_schedule(project)
            }
            other => Err(format!("unknown schedules action {other}")),
        }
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
