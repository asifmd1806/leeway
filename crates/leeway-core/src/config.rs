//! Runtime settings: `~/.leeway/config.json` (the person's defaults), then the session's own `config.json`, then
//! command-line flags. Keys a plugin needs live in `extra` and are read by the plugin itself.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The explicitly typed owner of a session. A Space never borrows a Project or Bot identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceOwner<'a> {
    Standalone,
    Project(&'a str),
    Space(&'a str),
}

impl<'a> WorkspaceOwner<'a> {
    /// Validate the owner fields shared by persisted session metadata and its live configuration.
    /// Both set is invalid, and a malformed Space id cannot become a standalone session.
    pub fn checked(project: Option<&'a str>, space: Option<&'a str>) -> anyhow::Result<Self> {
        match (project, space) {
            (None, None) => Ok(Self::Standalone),
            (Some(id), None) => {
                anyhow::ensure!(!id.trim().is_empty(), "empty project owner");
                Ok(Self::Project(id))
            }
            (None, Some(id)) => {
                anyhow::ensure!(crate::space::Space::valid_id(id), "invalid Space owner");
                Ok(Self::Space(id))
            }
            (Some(_), Some(_)) => anyhow::bail!("a session cannot have both a Project and a Space owner"),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Model name sent to the API.
    pub model: String,
    /// Provider name, as registered: `openai-responses`, `openai-chat`, `anthropic`, `bedrock`, `vertex`,
    /// `azure-openai`, or one a plugin adds.
    pub provider: String,
    /// API base URL including the version; None = the provider's default.
    pub api_base: Option<String>,
    /// Environment variable holding the API key; None = the provider's default.
    pub api_key_env: Option<String>,
    /// Where the provider's model list is asked for, as a whole address; None = `api_base` + `/models`. Set from the
    /// provider's own `models_url` in `providers`, never saved with the session.
    #[serde(skip)]
    pub models_url: Option<String>,
    /// How hard the model thinks: one of [`crate::catalog::EFFORT_LEVELS`] the model takes; None = the model's own
    /// default. A level the model doesn't take is fitted to its nearest one when the provider is made.
    pub reasoning_effort: Option<String>,
    /// Cap on output tokens per model call.
    pub max_output_tokens: Option<u64>,
    /// Keep opaque reasoning items in the transcript, for continuity across turns.
    pub keep_reasoning: bool,
    /// Extra request fields merged into every request body, e.g. `{"temperature": 0}`.
    pub request_extra: Option<Value>,
    /// Extra HTTP headers sent with every request to the provider, the model list included, e.g. a company gateway's
    /// `{"X-Team": "platform"}`. A value of `$NAME` is read from the key saved under NAME, else that environment
    /// variable. A provider's own `headers` in `providers` apply when this is empty.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// A command that prints the provider's API key, run when a call needs the key (see
    /// `leeway_providers::helper`). Set from the provider's own `api_key_command` in `providers`, never saved with the
    /// session.
    #[serde(skip)]
    pub api_key_command: Option<String>,
    /// A command that prints extra HTTP headers for the provider, as a JSON object or `Name: value` lines. Set from
    /// the provider's own `headers_command` in `providers`, never saved with the session.
    #[serde(skip)]
    pub headers_command: Option<String>,
    /// Seconds a command's key or headers are reused before it runs again; None = an hour. Set from the provider's
    /// own `key_command_ttl_s` in `providers`.
    #[serde(skip)]
    pub key_command_ttl_s: Option<u64>,
    /// cwd of bash and the base for relative paths; None = the directory the session was started in.
    pub workdir: Option<PathBuf>,
    /// Default seconds before a bash command is killed (the model may pass `timeout_s` per call).
    pub bash_timeout_s: u64,
    /// A tool result longer than this is truncated in the middle; the full text stays under `log/outputs/`.
    pub tool_output_max_chars: usize,
    /// Largest image file the model can view.
    pub image_max_bytes: u64,
    /// Append the one-line meter after every turn.
    pub status_line: bool,
    /// Maximum loop iterations per run or message; None = unlimited.
    pub max_turns: Option<u64>,
    /// Stop when the accumulated cost exceeds this; None = unlimited.
    pub max_cost_usd: Option<f64>,
    /// The most context a session may grow to, in tokens: it compacts before a call would pass it (see
    /// [`crate::compaction::compact_at`]). The model's window is the upper bound. None = no cap but the window.
    pub max_context_tokens: Option<u64>,
    /// USD per token: `{"input", "cached_input", "cache_write", "output"}`; None = the built-in price of the model.
    pub pricing_per_token: Option<crate::meter::Pricing>,
    /// The model's context window, shown in the status line; None = not shown.
    pub context_window: Option<u64>,
    /// Filter for the environment bash commands get; see [`crate::shellenv`].
    pub shell_environment_policy: Option<Value>,
    /// HTTP request retries for retryable failures (429, 5xx, network).
    pub request_max_retries: u32,
    /// Seconds before an HTTP request to the model times out.
    pub request_timeout_s: u64,
    /// Command hooks: `{"pre_tool": [...], "post_tool": [...], "post_turn": [...], "on_session_start": [...]}`, and
    /// beside them hooks under event names (`PreToolUse`, `Stop`, ...), which the market crate runs (`hooks::config_hooks`).
    pub hooks: Option<Value>,
    /// Turn off every hook the person set up: config.json's, plugins' and plugin folders'. Leeway's own built-in
    /// hooks keep running. A later layer wins, so a session's `false` turns them back on under a home `true`.
    pub disable_all_hooks: bool,
    /// Compiled-in plugins to enable, by name.
    pub plugins: Vec<String>,
    /// The installed workbench (`~/.leeway/workbenches/NAME`) a session uses, as a list of at most one name. A new
    /// session gets its project's (see the workbench crate's `Catalog::settle`) and writes it into its own
    /// config.json, so it keeps it when resumed. Unset or empty: none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workbenches: Option<Vec<String>>,
    /// Load AGENTS.md and project skills from the working directory's repository.
    pub load_project_files: bool,
    /// Folders the project's code lives in besides the working directory (a project's source folders). The agent is
    /// told about them, and reads their AGENTS.md when `load_project_files` is on.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub source_dirs: Vec<PathBuf>,
    /// The session's own git worktree, when it works in one (see [`crate::worktree`]); `workdir` is in it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<crate::worktree::Worktree>,
    /// Where worktrees are made (the Worktrees folder setting, `~` allowed); None: `worktrees` in Leeway's folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktrees_folder: Option<String>,
    /// Show the reply as it arrives (providers that cannot stream answer in one piece).
    pub stream: bool,
    /// Snapshot the working directory before every message, so `/undo` can restore files too (needs `git`).
    /// The transcript is always checkpointed.
    pub undo_files: bool,
    /// Automatic compaction: None = off (the default; the model manages its context by editing its transcript).
    pub compaction: Option<crate::compaction::CompactionConfig>,
    /// MCP servers: `{"name": {"command": "...", "args": [...], "env": {...}}}` or `{"name": {"url": "..."}}`.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub mcp_servers: Map<String, Value>,
    /// The MCP servers of the session's project (its `mcp_servers` in projects.json), set by the app each time the
    /// session starts or resumes, so a project's change reaches its sessions. A name here wins over `mcp_servers`.
    /// Never saved with the session.
    #[serde(skip)]
    pub project_mcp_servers: Map<String, Value>,
    /// Plugins installed for the session's project only (`name@marketplace`), set like `project_mcp_servers`.
    #[serde(skip)]
    pub project_plugins: Vec<String>,
    /// The id of the session's project, set like `project_mcp_servers` (None for a chat outside any project). Never
    /// saved with the session.
    #[serde(skip)]
    pub project: Option<String>,
    /// The Space's ID, mutually exclusive from the project/bot identity. Resolved from session metadata
    /// against spaces.json; never accepted from or saved in config.json.
    #[serde(skip)]
    pub space: Option<String>,
    /// Selected Space skills and their stable original working folder. Runtime-only, reapplied from Space storage.
    #[serde(skip)]
    pub space_skills: Vec<crate::skills::SpaceSkillRef>,
    #[serde(skip)]
    pub space_skill_root: Option<PathBuf>,
    #[serde(skip)]
    pub space_resource_version: u64,
    /// The project's own network for commands in the sandbox, set like `project_mcp_servers`; None: the one in
    /// Settings. Read afresh from the projects file before each command when it's there (see
    /// [`crate::sandbox::effective`]). Never saved with the session.
    #[serde(skip)]
    pub project_network: Option<leeway_sandbox::Network>,
    /// Who the session works for when its project is a bot (see [`crate::bot::prompt_block`]), set like
    /// `project_mcp_servers`. Never saved with the session.
    #[serde(skip)]
    pub bot: Option<crate::bot::Persona>,
    /// How MCP server tools reach the model: `tools` (each one a tool, the default), `code` (called from bash with
    /// the `mcp` command or over local HTTP, so their schemas stay out of the context), or `both`. A server's own
    /// `"mode"` overrides it.
    pub mcp_mode: String,
    /// The lowest match score (0 to 1) a tool needs for `search_tools` and `leeway tools search` to return it.
    pub tool_search_threshold: f64,
    /// The model tool search matches meaning with: a Hugging Face repository of a Model2Vec model (downloaded once
    /// into `~/.leeway/models`), a folder holding one, or `off` to match words only.
    pub tool_search_model: String,
    /// Tell the model about a memory folder that lasts across sessions, and read the `MEMORY.md` in it at the start
    /// of each session (see [`crate::memory`]).
    pub memory: bool,
    /// The memory folder; None = `memory` in Leeway's directory (`~/.leeway/memory`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_dir: Option<PathBuf>,
    /// Providers defined or adjusted by the person: `{"NAME": {"type": "openai-chat", "api_base": "...",
    /// "api_key_env": "...", "models": {...}}}` (see [`crate::catalog::ProviderEntry`]).
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub providers: Map<String, Value>,
    /// Give the model the `subagent` tool, which hands a task to a fresh session on a model it picks from the models
    /// file (see [`crate::models_file`]).
    pub subagents: bool,
    /// Give the model the thread tools, which hand work to background sessions that report back (see
    /// [`crate::thread`]). Only where the program running the session hosts threads (the app).
    pub threads: bool,
    /// Give the model the `review_comments` tool in a git repository, to answer review comments on diffs.
    pub review_comments: bool,
    /// Give the model the `update_plan` tool, to keep the steps of its work where the person can see them (see
    /// [`crate::plan`]).
    pub plan: bool,
    /// Give the model the artifact tools, to keep files for the person to see in the app (see [`crate::artifact`]).
    pub artifacts: bool,
    /// Give the model the canvas tools, to write plans, reports and notes as pages the app shows (see
    /// [`crate::canvas`]). Needs `artifacts`.
    pub canvas: bool,
    /// Keep as artifacts, without the model saving them, the images, videos, recordings and PDFs that tool calls make
    /// and the documents they create (see [`crate::artifact::capture`]).
    pub artifacts_auto: bool,
    /// Copy artifact files up to this many megabytes into the session's folder; bigger ones are linked where they are.
    pub artifact_copy_max_mb: u64,
    /// Let `artifact_read` show the model images.
    pub artifact_images: bool,
    /// The sandbox the model's commands run in (see [`crate::sandbox`]). The one in Leeway's own config.json is read
    /// before every command, so it wins over a session's.
    pub sandbox: leeway_sandbox::Policy,
    /// Everything else: settings read by plugins.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            model: "gpt-6-astra".into(),
            provider: "openai-responses".into(),
            api_base: None,
            api_key_env: None,
            models_url: None,
            reasoning_effort: None,
            max_output_tokens: None,
            keep_reasoning: true,
            request_extra: None,
            headers: BTreeMap::new(),
            api_key_command: None,
            headers_command: None,
            key_command_ttl_s: None,
            workdir: None,
            bash_timeout_s: 120,
            tool_output_max_chars: 40_000,
            image_max_bytes: 4_000_000,
            status_line: true,
            max_turns: Some(1000),
            max_cost_usd: None,
            max_context_tokens: None,
            pricing_per_token: None,
            context_window: None,
            shell_environment_policy: None,
            request_max_retries: 4,
            request_timeout_s: 600,
            hooks: None,
            plugins: Vec::new(),
            workbenches: None,
            load_project_files: true,
            disable_all_hooks: false,
            source_dirs: Vec::new(),
            worktree: None,
            worktrees_folder: None,
            stream: true,
            undo_files: true,
            compaction: None,
            mcp_servers: Map::new(),
            project_mcp_servers: Map::new(),
            project_plugins: Vec::new(),
            project: None,
            space: None,
            space_skills: Vec::new(),
            space_skill_root: None,
            space_resource_version: 0,
            project_network: None,
            bot: None,
            mcp_mode: "tools".into(),
            tool_search_threshold: 0.4,
            tool_search_model: "minishlab/potion-base-8M".into(),
            memory: true,
            memory_dir: None,
            providers: Map::new(),
            subagents: true,
            threads: true,
            review_comments: true,
            plan: true,
            artifacts: true,
            canvas: true,
            artifacts_auto: true,
            artifact_copy_max_mb: 100,
            artifact_images: true,
            sandbox: leeway_sandbox::Policy::default(),
            extra: Map::new(),
        }
    }
}

impl Config {
    pub fn workspace_owner(&self) -> anyhow::Result<WorkspaceOwner<'_>> {
        WorkspaceOwner::checked(self.project.as_deref(), self.space.as_deref())
    }

    /// The MCP servers the session uses from its settings: `mcp_servers`, with its project's servers over them.
    pub fn session_mcp_servers(&self) -> Map<String, Value> {
        let mut all = self.mcp_servers.clone();
        for (k, v) in &self.project_mcp_servers {
            all.insert(k.clone(), v.clone());
        }
        all
    }

    /// Select a provider without carrying connection or model-specific overrides belonging to another provider.
    /// Provider entries remain intact: the selected factory supplies its own connection settings.
    pub fn select_provider(&mut self, provider: &str) {
        if self.provider == provider {
            return;
        }
        self.api_base = None;
        self.api_key_env = None;
        self.models_url = None;
        self.request_extra = None;
        self.headers.clear();
        self.api_key_command = None;
        self.headers_command = None;
        self.key_command_ttl_s = None;
        self.pricing_per_token = None;
        self.context_window = None;
        self.provider = provider.to_owned();
    }

    /// Remove connection and costing overrides from a JSON layer when a caller deliberately keeps its new
    /// provider instead of the provider that authored that layer. Runtime-only fields are skipped by serde.
    pub fn clear_layer_provider_overrides(layer: &mut Map<String, Value>) {
        for key in ["api_base", "api_key_env", "request_extra", "headers", "pricing_per_token", "context_window"] {
            layer.remove(key);
        }
    }

    /// Defaults overlaid with each JSON object in turn (later wins, key by key).
    /// A layer selecting a different provider replaces inherited provider-scoped overrides, but its own explicit
    /// overrides are applied normally. This also prevents omitted empty headers on a saved session from inheriting
    /// credentials from another provider's home configuration.
    pub fn layered(layers: &[Value]) -> anyhow::Result<Config> {
        let mut merged = serde_json::to_value(Config::default())?;
        for layer in layers {
            if let (Value::Object(base), Value::Object(top)) = (&mut merged, layer) {
                if top
                    .get("provider")
                    .and_then(Value::as_str)
                    .is_some_and(|p| base.get("provider").and_then(Value::as_str) != Some(p))
                {
                    Self::clear_layer_provider_overrides(base);
                }
                for (k, v) in top {
                    match (base.get_mut(k), v) {
                        (Some(Value::Object(had)), Value::Object(more)) if k == "hooks" => merge_hooks(had, more),
                        _ => {
                            base.insert(k.clone(), v.clone());
                        }
                    }
                }
            }
        }
        Ok(serde_json::from_value(merged)?)
    }

    /// Read a JSON object from `path`; a missing file is an empty object.
    pub fn read_layer(path: &Path) -> anyhow::Result<Value> {
        if let Some(v) = HOME_LAYER.read().ok().and_then(|l| l.clone()) {
            if path == home().join("config.json") {
                return Ok(v);
            }
        }
        match std::fs::read_to_string(path) {
            Ok(s) => {
                let v: Value = serde_json::from_str(&s).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
                if !v.is_object() {
                    anyhow::bail!("{}: expected a JSON object", path.display());
                }
                Ok(v)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Object(Map::new())),
            Err(e) => Err(anyhow::anyhow!("{}: {e}", path.display())),
        }
    }

    /// The memory folder when memory is on.
    pub fn memory_folder(&self) -> Option<PathBuf> {
        self.memory.then(|| self.memory_dir.clone().unwrap_or_else(|| home().join("memory")))
    }

    /// A plugin's own setting.
    pub fn plugin_setting(&self, key: &str) -> Option<&Value> {
        self.extra.get(key)
    }
}

/// The home `config.json` layer this process uses in place of the file, when set: Leeway's relay on another computer
/// runs sessions with the settings of the app that connected to it, held in memory and never written there.
static HOME_LAYER: std::sync::RwLock<Option<Value>> = std::sync::RwLock::new(None);

/// Use `layer` in place of the home `config.json` (see [`HOME_LAYER`]); `None` goes back to the file.
pub fn set_home_layer(layer: Option<Value>) {
    if let Ok(mut l) = HOME_LAYER.write() {
        *l = layer.filter(Value::is_object);
    }
}

/// The home `config.json` layer this process uses in place of the file, when one is set (see [`set_home_layer`]).
pub fn home_layer() -> Option<Value> {
    HOME_LAYER.read().ok().and_then(|l| l.clone())
}

/// The person's Leeway directory: `$LEEWAY_HOME`, else `~/.leeway`.
pub fn home() -> PathBuf {
    if let Some(h) = std::env::var_os("LEEWAY_HOME") {
        return PathBuf::from(h);
    }
    let base = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join(".leeway")
}

/// `hooks` from two layers: events (`PreToolUse`, `Stop`, ...) keep the handlers of both, so the hooks of every layer
/// run; the older keys (`pre_tool`, `post_turn`, ...) take the later layer's.
fn merge_hooks(had: &mut Map<String, Value>, more: &Map<String, Value>) {
    for (event, list) in more {
        let event_hook = event.starts_with(|c: char| c.is_ascii_uppercase());
        match (had.get_mut(event), list) {
            (Some(Value::Array(a)), Value::Array(b)) if event_hook => a.extend(b.iter().cloned()),
            _ => {
                had.insert(event.clone(), list.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hooks_from_every_layer_run() {
        let stop = |c: &str| json!([{"hooks": [{"type": "command", "command": c}]}]);
        let c = Config::layered(&[
            json!({"hooks": {"Stop": stop("home.sh"), "post_turn": ["./home.sh"]}}),
            json!({"hooks": {"Stop": stop("project.sh"), "post_turn": ["./project.sh"], "PreToolUse": stop("check.sh")}}),
        ])
        .unwrap();
        let hooks = serde_json::to_value(&c).unwrap()["hooks"].clone();
        let commands: Vec<&str> =
            hooks["Stop"].as_array().unwrap().iter().map(|m| m["hooks"][0]["command"].as_str().unwrap()).collect();
        assert_eq!(commands, ["home.sh", "project.sh"]);
        assert_eq!(hooks["post_turn"], json!(["./project.sh"]), "Leeway's own keys: the later layer wins");
        assert_eq!(hooks["PreToolUse"][0]["hooks"][0]["command"], "check.sh");
    }

    #[test]
    fn workspace_owner_is_explicit_and_not_a_config_file_setting() {
        let mut c = Config::default();
        assert_eq!(c.workspace_owner().unwrap(), WorkspaceOwner::Standalone);
        c.project = Some("p-bot".into());
        assert_eq!(c.workspace_owner().unwrap(), WorkspaceOwner::Project("p-bot"));
        c.space = Some("space-test".into());
        assert!(c.workspace_owner().is_err());
        c.project = None;
        assert_eq!(c.workspace_owner().unwrap(), WorkspaceOwner::Space("space-test"));
        let value = serde_json::to_value(&c).unwrap();
        assert!(value.get("project").is_none() && value.get("space").is_none());
        let loaded = Config::layered(&[json!({"space": "space-test", "project": "p-bot"})]).unwrap();
        assert_eq!(loaded.workspace_owner().unwrap(), WorkspaceOwner::Standalone);
        c.space = Some("p-bot".into());
        assert!(c.workspace_owner().is_err());
    }

    #[test]
    fn space_and_project_apply_replace_the_live_owner_context() {
        use crate::{project, space};
        let t = tempfile::tempdir().unwrap();
        let mut spaces = space::Spaces::default();
        let mut s = spaces.create(space::Draft {
            name: "Space".into(),
            workdir: Some(project::Folder::local(t.path())),
            ..Default::default()
        }).unwrap();
        s.plugins = vec!["space@market".into()];
        s.mcp_servers.insert("space-tool".into(), json!({"command": "space-tool"}));
        let mut projects = project::Projects::default();
        let mut p = projects.create(project::Draft {
            name: "Project".into(),
            workdir: Some(project::Folder::local(t.path())),
            ..Default::default()
        }).unwrap();
        p.plugins = vec!["project@market".into()];
        p.mcp_servers.insert("project-tool".into(), json!({"command": "project-tool"}));
        let mut c = Config::default();
        p.apply(&mut c);
        c.plugins = vec!["machine-default".into()];
        c.mcp_servers.insert("global".into(), json!({"command":"never"}));
        c.hooks = Some(json!({"pre_tool":[]}));
        c.workbenches = Some(vec!["global-bench".into()]);
        c.disable_all_hooks = true;
        let load_project_files = c.load_project_files;
        s.apply(&mut c).unwrap();
        assert!(c.plugins.is_empty() && c.mcp_servers.is_empty() && c.hooks.is_none());
        assert_eq!(c.workbenches, Some(vec![]));
        assert!(c.disable_all_hooks);
        assert_eq!(c.load_project_files, load_project_files);
        assert_eq!(c.space_skill_root.as_deref(), s.workdir.local_path());
        assert!(c.space_skills.is_empty());
        assert_eq!(c.workspace_owner().unwrap(), WorkspaceOwner::Space(&s.id));
        assert_eq!(c.memory_dir, s.memory_dir());
        assert_eq!(c.project_plugins, s.plugins);
        assert_eq!(c.project_mcp_servers, s.mcp_servers);
        assert!(c.bot.is_none() && c.project.is_none());

        let mut invalid = s.clone();
        invalid.id = "../project".into();
        assert!(invalid.apply(&mut c).is_err());
        assert_eq!(c.workspace_owner().unwrap(), WorkspaceOwner::Space(&s.id));

        p.apply(&mut c);
        assert_eq!(c.workspace_owner().unwrap(), WorkspaceOwner::Project(&p.id));
        assert_eq!(c.memory_dir, p.memory_dir());
        assert_eq!(c.project_plugins, p.plugins);
        assert_eq!(c.project_mcp_servers, p.mcp_servers);
        assert!(c.space.is_none());
    }

    #[test]
    fn a_later_layer_turns_hooks_back_on() {
        let off = Config::layered(&[json!({"disable_all_hooks": true})]).unwrap();
        assert!(off.disable_all_hooks);
        let on = Config::layered(&[json!({"disable_all_hooks": true}), json!({"disable_all_hooks": false})]).unwrap();
        assert!(!on.disable_all_hooks);
        assert!(!Config::default().disable_all_hooks);
    }

    #[test]
    fn switching_provider_clears_connection_overrides_but_retains_scope() {
        let mut c = Config::layered(&[json!({
            "provider": "old", "api_base": "https://old.invalid/v1", "api_key_env": "OLD_FAKE_KEY",
            "headers": {"X-Fake-Sentinel": "old"}, "request_extra": {"old": true},
            "context_window": 1234, "providers": {"new": {"api_base": "https://new.invalid/v1"}},
            "bash_timeout_s": 42
        })])
        .unwrap();
        c.models_url = Some("https://old.invalid/models".into());
        c.api_key_command = Some("never-run-old-key".into());
        c.headers_command = Some("never-run-old-headers".into());
        c.key_command_ttl_s = Some(123);
        c.select_provider("old");
        assert_eq!(c.headers["X-Fake-Sentinel"], "old");
        assert!(c.headers_command.is_some());
        c.select_provider("new");
        assert_eq!(c.provider, "new");
        assert!(c.api_base.is_none() && c.api_key_env.is_none() && c.models_url.is_none());
        assert!(c.headers.is_empty() && c.request_extra.is_none());
        assert!(c.api_key_command.is_none() && c.headers_command.is_none() && c.key_command_ttl_s.is_none());
        assert!(c.context_window.is_none());
        assert_eq!(c.bash_timeout_s, 42);
        assert_eq!(c.providers["new"]["api_base"], "https://new.invalid/v1");
    }

    #[test]
    fn layered_provider_boundary_keeps_only_new_explicit_overrides() {
        let home = json!({
            "provider": "old", "api_base": "https://old.invalid/v1", "api_key_env": "OLD_FAKE_KEY",
            "headers": {"X-Fake-Sentinel": "old"}, "request_extra": {"old": true}, "context_window": 1234,
            "bash_timeout_s": 42
        });
        let same = Config::layered(&[home.clone(), json!({"provider": "old", "model": "another"})]).unwrap();
        assert_eq!(same.headers["X-Fake-Sentinel"], "old");
        assert_eq!(same.request_extra, Some(json!({"old": true})));
        let new = Config::layered(&[
            home.clone(),
            json!({
                "provider": "new", "model": "small", "api_key_env": "NEW_FAKE_KEY", "headers": {"X-New": "new"}
            }),
        ])
        .unwrap();
        assert_eq!(new.api_key_env.as_deref(), Some("NEW_FAKE_KEY"));
        assert_eq!(new.headers["X-New"], "new");
        assert!(!new.headers.contains_key("X-Fake-Sentinel"));
        assert!(new.api_base.is_none() && new.request_extra.is_none() && new.context_window.is_none());
        assert_eq!(new.bash_timeout_s, 42);
        // Empty headers are omitted by serialization, including on sessions saved following a switch.
        let saved =
            serde_json::to_value(Config::layered(&[home.clone(), json!({"provider": "new"})]).unwrap()).unwrap();
        assert!(saved.get("headers").is_none());
        let resumed = Config::layered(&[home, saved]).unwrap();
        assert!(resumed.headers.is_empty());
    }

    #[test]
    fn layers_override_and_keep_plugin_keys() {
        let c = Config::layered(&[
            json!({"model": "a", "bash_timeout_s": 5, "audit": {"path": "/tmp/a"}}),
            json!({"model": "b"}),
        ])
        .unwrap();
        assert_eq!(c.model, "b");
        assert_eq!(c.bash_timeout_s, 5);
        assert_eq!(c.plugin_setting("audit").unwrap()["path"], "/tmp/a");
        assert_eq!(c.provider, "openai-responses");
    }
}
