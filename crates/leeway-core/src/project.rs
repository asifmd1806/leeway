//! Projects: a name, one working folder where a project's sessions start, and the source folders its code lives in.
//! They are kept in `~/.leeway/projects.json`, with the sections they are filed under in the sidebar (named groups the
//! person makes, in their order; a project is in one section or in none), and the app's choices about single
//! sessions: which are archived (put away: hidden from the lists, still on disk and still resumable), which are pinned
//! (listed first), and the transcript view a session was switched to (the app's default otherwise).
//!
//! ```json
//! {
//!   "projects": [{
//!     "id": "p-20261209-062211-3fa2c1",
//!     "name": "Billing",
//!     "workdir": {"kind": "local", "path": "/home/me/work/billing"},
//!     "sources": [{"kind": "local", "path": "/home/me/src/billing-api"}, {"kind": "local", "path": "/home/me/src/ui"}],
//!     "workbench": "dev",
//!     "pinned": true,
//!     "archived": false,
//!     "section": "s-20261209-062000-9a8b7c",
//!     "created": 1765261331.0,
//!     "updated": 1765261331.0
//!   }],
//!   "sections": [{"id": "s-20261209-062000-9a8b7c", "name": "Work", "created": 1765261200.0}],
//!   "archived_sessions": ["20261209-063015-a1b2c3"],
//!   "pinned_sessions": ["20261209-071502-9d8e7f"],
//!   "session_views": {"20261209-071502-9d8e7f": "verbose"}
//! }
//! ```
//!
//! A session belongs to a project through its meta (`.state/meta.json` `project`), written when it is created; its
//! settings carry the source folders (`source_dirs`) so the agent is told about them, also when resumed elsewhere.
//!
//! A project picks one installed workbench (`workbench`) or none when it is created, and keeps it: an edit can't change
//! it. Its sessions get that workbench's tools, skills, instructions and panels; sessions without a project get no
//! workbench.
//!
//! A project also keeps the MCP servers its sessions connect to (`mcp_servers`, in config.json's form) and the plugins
//! installed for it (`plugins`, by id `name@marketplace`; see `leeway_market`). The app hands both to each of its
//! sessions when the session starts or resumes, over the person's own settings.
//!
//! A project of kind `bot` (`"kind": "bot"`) is a bot: a standing worker with a purpose, its own chats, memory and
//! settings (see [`crate::bot`]). Bots are listed apart from projects; everything else about them is a project's.
//!
//! A folder is tagged with its kind, so a project can live on another computer: `{"kind": "ssh", "host":
//! "me@build-box", "path": "/srv/billing"}`. Such a project's terminals run on that computer (see
//! [`leeway_host`]); its sessions can't run there yet, so starting one says so.

use crate::util::now;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// A folder a project uses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Folder {
    /// A folder on this computer.
    Local { path: PathBuf },
    /// A folder on another computer, reached over SSH: `host` as `ssh` takes it (`box`, `me@box`, a `Host` alias from
    /// `~/.ssh/config`), `path` absolute or in the home folder (`~/src/app`). Terminals run there; sessions don't yet.
    Ssh { host: String, path: String },
}

impl Folder {
    pub fn local(path: impl Into<PathBuf>) -> Folder {
        Folder::Local { path: path.into() }
    }

    /// The path on this computer, for a local folder.
    pub fn local_path(&self) -> Option<&Path> {
        match self {
            Folder::Local { path } => Some(path),
            Folder::Ssh { .. } => None,
        }
    }

    /// The computer the folder is on: none for this one, else the SSH host's name (lower case, without user or port).
    pub fn machine(&self) -> Option<String> {
        match self {
            Folder::Local { .. } => None,
            Folder::Ssh { host, .. } => Some(leeway_host::hosts::host_part(host).to_lowercase()),
        }
    }

    /// The folder as a place things run in (see [`leeway_host`]).
    pub fn place(&self) -> leeway_host::Place {
        match self {
            Folder::Local { path } => leeway_host::Place::local(path),
            Folder::Ssh { host, path } => {
                leeway_host::Place { host: leeway_host::Host::Ssh { target: host.clone() }, path: path.clone() }
            }
        }
    }

    pub fn is_local(&self) -> bool {
        matches!(self, Folder::Local { .. })
    }

    /// How the folder reads to a person: a path, or `host:path`.
    pub fn label(&self) -> String {
        match self {
            Folder::Local { path } => path.display().to_string(),
            Folder::Ssh { host, path } => format!("{host}:{path}"),
        }
    }

    /// Whether `other` is the same folder on the same computer, both as kept.
    pub fn same_place(&self, other: &Folder) -> bool {
        match (self, other) {
            (Folder::Local { path: a }, Folder::Local { path: b }) => a == b,
            (Folder::Ssh { path: a, .. }, Folder::Ssh { path: b, .. }) => self.machine() == other.machine() && a == b,
            _ => false,
        }
    }

    /// The folder as it is kept: a local folder must exist and is stored as its absolute, resolved path.
    pub fn checked(&self) -> anyhow::Result<Folder> {
        match self {
            Folder::Local { path } => {
                let raw = path.to_string_lossy();
                let p = PathBuf::from(raw.trim());
                if p.as_os_str().is_empty() {
                    anyhow::bail!("a folder is empty");
                }
                if !p.is_absolute() {
                    anyhow::bail!("{} is not an absolute path", p.display());
                }
                if !p.is_dir() {
                    anyhow::bail!("{} is not a folder", p.display());
                }
                Ok(Folder::Local { path: p.canonicalize()? })
            }
            // Another computer isn't reached when a project is saved (it may be asleep, or need a password the
            // terminal asks for); the host and path are only checked for shape.
            Folder::Ssh { host, path } => {
                let (host, path) = (host.trim(), path.trim());
                leeway_host::Place::ssh(host, path).map_err(|e| anyhow::anyhow!(e))?;
                let path = if path.len() > 1 { path.trim_end_matches('/') } else { path };
                Ok(Folder::Ssh { host: host.to_string(), path: path.to_string() })
            }
        }
    }
}

/// What a project is: a plain project, or a bot (see [`crate::bot`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Project,
    Bot,
}

impl Kind {
    pub fn is_project(&self) -> bool {
        *self == Kind::Project
    }
}

/// How a Space is operated. It is chosen once at creation, not a mutable session preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpaceMode {
    Collaborative,
    Managed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    /// A plain project, or a bot; left out: a project.
    #[serde(default, skip_serializing_if = "Kind::is_project")]
    pub kind: Kind,
    /// Every new non-bot space persists its chosen mode. Older project records without a mode are
    /// Collaborative on read; bots are independent and have no space mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_mode: Option<SpaceMode>,
    /// A few words on what the project is; empty: none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Where the project's sessions start: the agent's working directory.
    pub workdir: Folder,
    /// Where the project's code lives. The agent is told about them; the working folder may be one of them.
    #[serde(default)]
    pub sources: Vec<Folder>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    /// The installed workbench its sessions use, by name; None: no workbench. A project uses one workbench at most.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workbench: Option<String>,
    /// The section it is filed under in the sidebar, by id; None: no section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    /// The model its new chats start on, as `provider/model`; None: the one in the person's settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The MCP servers its sessions connect to, by name, as in config.json's `mcp_servers`.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub mcp_servers: Map<String, Value>,
    /// Plugins installed for it, by id (`name@marketplace`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugins: Vec<String>,
    /// The network its commands get when the sandbox is on; None: the one in Settings > Sandbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<leeway_sandbox::Network>,
    /// The media models its chats make media with, in place of Studio's: what is made (`image`, `video`, `sound`,
    /// `speech_to_text`, `text_to_speech`, `video_to_text`) to `{"provider", "model"}`. Left out: Studio's.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub media: Map<String, Value>,
    /// Whether its chats can make pictures, video and sound with the media tools. A Studio project always can.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generation: bool,
    pub created: f64,
    pub updated: f64,
}

impl Project {
    /// Hand a session of this project its id, MCP servers, plugins and memory folder (see
    /// `Config::project_mcp_servers`).
    pub fn apply(&self, config: &mut crate::Config) {
        config.project_mcp_servers = self.mcp_servers.clone();
        config.project_plugins = self.plugins.clone();
        config.project = Some(self.id.clone());
        config.project_network = self.network.clone();
        if let Some(dir) = self.memory_dir() {
            config.memory_dir = Some(dir);
        }
        // A bot's sessions learn who they work for, and which other bots there are, from the files as they are now.
        config.bot =
            self.is_bot().then(|| crate::bot::persona(self, &Projects::load(&default_path()).unwrap_or_default()));
    }

    /// The project's own memory folder, `~/.leeway/projects/ID/memory`: its chats read and keep notes there, apart
    /// from other projects'. None for an id that isn't a plain name (never made by Leeway).
    pub fn memory_dir(&self) -> Option<PathBuf> {
        self.data_dir().map(|d| d.join("memory"))
    }

    /// Where Leeway keeps the project's own files, `~/.leeway/projects/ID`. None for an id that isn't a plain name.
    pub fn data_dir(&self) -> Option<PathBuf> {
        let plain = !self.id.is_empty() && self.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        plain.then(|| crate::config::home().join("projects").join(&self.id))
    }

    pub fn is_bot(&self) -> bool {
        self.kind == Kind::Bot
    }

    /// Compatibility for projects from before Spaces; never assign a space mode to a bot.
    pub fn effective_space_mode(&self) -> Option<SpaceMode> {
        self.kind.is_project().then(|| self.space_mode.unwrap_or(SpaceMode::Collaborative))
    }

    /// Whether its chats make media: a Studio project's always do, any other's when generation is on.
    pub fn makes_media(&self) -> bool {
        self.generation || self.workbench.as_deref() == Some("studio")
    }

    /// The local source folders, for a session's `source_dirs`.
    pub fn source_dirs(&self) -> Vec<PathBuf> {
        self.sources.iter().filter_map(|f| f.local_path().map(Path::to_path_buf)).collect()
    }
}

/// What a person enters for a project.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Draft {
    pub name: String,
    /// A project or a bot; left out: a project. Bots are made with [`crate::bot::create`].
    #[serde(default)]
    pub kind: Kind,
    /// Required by create_space; legacy project creation is Collaborative-only.
    #[serde(default)]
    pub space_mode: Option<SpaceMode>,
    #[serde(default)]
    pub description: String,
    pub workdir: Option<Folder>,
    #[serde(default)]
    pub sources: Vec<Folder>,
    /// The workbench its sessions use; None, blank or left out: none.
    #[serde(default)]
    pub workbench: Option<String>,
    /// The section to file it under, by id or name; None or left out: no section.
    #[serde(default)]
    pub section: Option<String>,
}

/// A named group of projects in the sidebar, such as "Work" or "Side projects".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub id: String,
    pub name: String,
    pub created: f64,
}

/// A change to a project: fields left out stay as they are.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Edit {
    /// Omitted or the existing mode is fine; changing it or clearing it is forbidden.
    #[serde(default, deserialize_with = "present")]
    pub space_mode: Option<Option<SpaceMode>>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub workdir: Option<Folder>,
    pub sources: Option<Vec<Folder>>,
    pub pinned: Option<bool>,
    pub archived: Option<bool>,
    /// A project keeps the workbench it was created with: left out or the same is fine, anything else is an error.
    #[serde(default, deserialize_with = "present")]
    pub workbench: Option<Option<String>>,
    /// Left out: unchanged; `null`: no section; a section's id or name: that section.
    #[serde(default, deserialize_with = "present")]
    pub section: Option<Option<String>>,
    /// Left out: unchanged; `null` or blank: the settings' model; `provider/model`: that model.
    #[serde(default, deserialize_with = "present")]
    pub model: Option<Option<String>>,
    /// Left out: unchanged; `null`: the network in Settings; a network: that one.
    #[serde(default, deserialize_with = "present")]
    pub network: Option<Option<leeway_sandbox::Network>>,
}

/// A project's network as kept: each site trimmed, blanks and repeats dropped, at most 500.
fn checked_network(n: leeway_sandbox::Network) -> anyhow::Result<leeway_sandbox::Network> {
    let mut allow: Vec<String> = vec![];
    for s in n.allow {
        let s = s.trim();
        if s.is_empty() || s == "!" || allow.iter().any(|a| a.eq_ignore_ascii_case(s)) {
            continue;
        }
        if s.len() > 253 || s.chars().any(char::is_whitespace) {
            anyhow::bail!("{s:?} isn't a site");
        }
        allow.push(s.to_string());
    }
    if allow.len() > 500 {
        anyhow::bail!("a project can list at most 500 sites");
    }
    Ok(leeway_sandbox::Network { mode: n.mode, allow })
}

/// A field that may be `null`: given (even as `null`) is `Some`, left out is `None`.
pub(crate) fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

/// A workbench name as kept: trimmed; blank is none.
fn checked_workbench(name: Option<String>) -> Option<String> {
    name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty())
}

/// `~/.leeway/projects.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Projects {
    #[serde(default)]
    pub projects: Vec<Project>,
    /// The sidebar's sections, in the order they are shown.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<Section>,
    /// Ids of archived sessions.
    #[serde(default)]
    pub archived_sessions: BTreeSet<String>,
    /// Ids of pinned sessions.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub pinned_sessions: BTreeSet<String>,
    /// The transcript view (`normal`, `thinking`, `verbose`) chosen for a session, by session id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub session_views: BTreeMap<String, String>,
    /// Keys written by a newer Leeway, kept as they are.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Where projects are kept: `~/.leeway/projects.json`.
pub fn default_path() -> PathBuf {
    crate::config::home().join("projects.json")
}

fn new_id() -> String {
    format!("p-{}", crate::util::new_session_id())
}

fn new_section_id() -> String {
    format!("s-{}", crate::util::new_session_id())
}

impl Projects {
    /// Read `path`; a missing file is no projects.
    pub fn load(path: &Path) -> anyhow::Result<Projects> {
        crate::json_store::load(path, crate::json_store::EmptyFile::Reject)
    }

    /// Write `path` whole, through a temporary file so a crash never leaves half a file.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        crate::json_store::save(path, self)
    }

    pub fn get(&self, id: &str) -> Option<&Project> {
        self.projects.iter().find(|p| p.id == id)
    }

    /// A project by id, or by name (ignoring case).
    pub fn find(&self, id_or_name: &str) -> anyhow::Result<&Project> {
        let want = id_or_name.trim();
        self.get(want)
            .or_else(|| self.projects.iter().find(|p| p.name.eq_ignore_ascii_case(want)))
            .ok_or_else(|| anyhow::anyhow!("no project {want:?}"))
    }

    /// Add or replace the MCP server `name` of project `id`. `entry` is as in config.json's `mcp_servers`: a
    /// `command` (with `args`, `env`) or a `url`.
    pub fn set_mcp_server(&mut self, id: &str, name: &str, entry: Value) -> anyhow::Result<Project> {
        let name = name.trim();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.') {
            anyhow::bail!("{name:?} is not a server name (letters, digits, -, _ or .)");
        }
        let has = |k: &str| entry.get(k).and_then(Value::as_str).is_some_and(|v| !v.trim().is_empty());
        if !entry.is_object() || !(has("command") || has("url")) {
            anyhow::bail!("an MCP server needs a command or a url");
        }
        let i = self.index(id)?;
        let p = &mut self.projects[i];
        p.mcp_servers.insert(name.to_string(), entry);
        p.updated = now();
        Ok(p.clone())
    }

    /// Take the MCP server `name` off project `id`.
    pub fn remove_mcp_server(&mut self, id: &str, name: &str) -> anyhow::Result<Project> {
        let i = self.index(id)?;
        let p = &mut self.projects[i];
        if p.mcp_servers.remove(name.trim()).is_none() {
            anyhow::bail!("{} has no MCP server {name:?}", p.name);
        }
        p.updated = now();
        Ok(p.clone())
    }

    /// Make `what` (such as `video`) in project `id` with `provider`'s `model`; an empty provider goes back to
    /// Studio's pick.
    pub fn set_media(&mut self, id: &str, what: &str, provider: &str, model: &str) -> anyhow::Result<Project> {
        let what = what.trim();
        if what.is_empty() || !what.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
            anyhow::bail!("{what:?} isn't something Studio makes");
        }
        let i = self.index(id)?;
        let p = &mut self.projects[i];
        match provider.trim() {
            "" => {
                p.media.remove(what);
            }
            provider => {
                p.media.insert(what.to_string(), json!({"provider": provider, "model": model.trim()}));
            }
        }
        p.updated = now();
        Ok(p.clone())
    }

    /// Turn media generation on or off for project `id`.
    pub fn set_generation(&mut self, id: &str, on: bool) -> anyhow::Result<Project> {
        let i = self.index(id)?;
        let p = &mut self.projects[i];
        p.generation = on;
        p.updated = now();
        Ok(p.clone())
    }

    /// Add (`on`) or take off the plugin `plugin` (`name@marketplace`) of project `id`.
    pub fn set_plugin(&mut self, id: &str, plugin: &str, on: bool) -> anyhow::Result<Project> {
        let i = self.index(id)?;
        let p = &mut self.projects[i];
        let plugin = plugin.trim().to_string();
        p.plugins.retain(|x| x != &plugin);
        if on {
            p.plugins.push(plugin);
            p.plugins.sort();
        }
        p.updated = now();
        Ok(p.clone())
    }

    /// Whether any project but `except` lists the plugin `plugin`.
    pub fn plugin_used(&self, plugin: &str, except: Option<&str>) -> bool {
        self.projects.iter().any(|p| Some(p.id.as_str()) != except && p.plugins.iter().any(|x| x == plugin))
    }

    fn index(&self, id: &str) -> anyhow::Result<usize> {
        self.projects.iter().position(|p| p.id == id).ok_or_else(|| anyhow::anyhow!("no project {id:?}"))
    }

    /// A trimmed name no other project has.
    pub(crate) fn checked_name(&self, name: &str, except: Option<&str>) -> anyhow::Result<String> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            anyhow::bail!("give the project a name");
        }
        if name.chars().count() > 100 {
            anyhow::bail!("the name is longer than 100 characters");
        }
        if let Some(p) =
            self.projects.iter().find(|p| Some(p.id.as_str()) != except && p.name.eq_ignore_ascii_case(&name))
        {
            anyhow::bail!("there is already a {} called {name:?}", if p.is_bot() { "bot" } else { "project" });
        }
        Ok(name)
    }

    /// Checked source folders, each once, in the order given.
    fn checked_sources(sources: &[Folder]) -> anyhow::Result<Vec<Folder>> {
        let mut out: Vec<Folder> = Vec::new();
        for f in sources {
            if matches!(f, Folder::Local { path } if path.as_os_str().is_empty() || path.to_string_lossy().trim().is_empty())
            {
                continue;
            }
            let f = f.checked()?;
            if !out.contains(&f) {
                out.push(f);
            }
        }
        Ok(out)
    }

    /// Source folders are on the working folder's computer: a project lives on one computer.
    fn same_machine(workdir: &Folder, sources: &[Folder]) -> anyhow::Result<()> {
        match sources.iter().find(|f| f.machine() != workdir.machine()) {
            Some(f) => anyhow::bail!("{} isn't on the same computer as the working folder", f.label()),
            None => Ok(()),
        }
    }

    /// The project (not a bot, not archived) whose working folder is `folder`, as kept (see [`Folder::checked`]).
    pub fn at_folder(&self, folder: &Folder) -> Option<&Project> {
        self.projects.iter().find(|p| p.kind.is_project() && !p.archived && p.workdir.same_place(folder))
    }

    /// Add a project. Folders must exist on this computer. A folder has one project: a second one there is refused.
    /// Strict Space creation: a new Space must explicitly specify its immutable mode.
    /// Managed is reserved until its single-conversation orchestration runtime is ready.
    pub fn create_space(&mut self, draft: Draft) -> anyhow::Result<Project> {
        if !draft.kind.is_project() {
            anyhow::bail!("A bot is independent of Spaces and cannot have a space mode.");
        }
        if draft.space_mode.is_none() {
            anyhow::bail!("Choose a space mode before creating a space.");
        }
        self.create(draft)
    }

    /// Compatibility for older project callers and internal bot creation. Plain projects on this path
    /// are Collaborative only, including older host relays that do not send a mode.
    pub fn create(&mut self, draft: Draft) -> anyhow::Result<Project> {
        let space_mode = if draft.kind.is_project() {
            match draft.space_mode {
                Some(SpaceMode::Managed) => anyhow::bail!("Managed spaces are not available yet."),
                Some(SpaceMode::Collaborative) | None => Some(SpaceMode::Collaborative),
            }
        } else {
            if draft.space_mode.is_some() {
                anyhow::bail!("A bot is independent of Spaces and cannot have a space mode.");
            }
            None
        };
        let name = self.checked_name(&draft.name, None)?;
        let workdir = draft.workdir.ok_or_else(|| anyhow::anyhow!("choose the working folder"))?.checked()?;
        if draft.kind.is_project() {
            if let Some(p) = self.at_folder(&workdir) {
                anyhow::bail!("{} already has a project, {}", workdir.label(), p.name);
            }
        }
        let sources = Self::checked_sources(&draft.sources)?;
        Self::same_machine(&workdir, &sources)?;
        let t = now();
        let workbench = checked_workbench(draft.workbench);
        let section = match draft.section.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => Some(self.find_section(s)?.id.clone()),
            None => None,
        };
        let p = Project {
            id: new_id(),
            name,
            kind: draft.kind,
            space_mode,
            description: draft.description.trim().to_string(),
            workdir,
            sources,
            pinned: false,
            archived: false,
            workbench,
            section,
            model: None,
            mcp_servers: Map::new(),
            plugins: Vec::new(),
            network: None,
            media: Map::new(),
            generation: false,
            created: t,
            updated: t,
        };
        self.projects.push(p.clone());
        Ok(p)
    }

    pub fn update(&mut self, id: &str, edit: Edit) -> anyhow::Result<Project> {
        let i = self.index(id)?;
        if let Some(mode) = edit.space_mode {
            if mode.is_none() || mode != self.projects[i].effective_space_mode() {
                anyhow::bail!("A space mode is chosen when the space is created and can't be changed or removed.");
            }
        }
        let name = match &edit.name {
            Some(n) => Some(self.checked_name(n, Some(id))?),
            None => None,
        };
        let workdir = edit.workdir.as_ref().map(Folder::checked).transpose()?;
        if let Some(w) = &workdir {
            if w.machine() != self.projects[i].workdir.machine() {
                anyhow::bail!("A project's computer is picked when the project is created and can't be changed.");
            }
        }
        let sources = edit.sources.as_deref().map(Self::checked_sources).transpose()?;
        if let Some(s) = &sources {
            // Folders the project already had stay, as an older project's may be elsewhere; new ones are on its computer.
            let added: Vec<Folder> = s.iter().filter(|f| !self.projects[i].sources.contains(f)).cloned().collect();
            Self::same_machine(workdir.as_ref().unwrap_or(&self.projects[i].workdir), &added)?;
        }
        if let Some(w) = edit.workbench {
            if checked_workbench(w) != self.projects[i].workbench {
                anyhow::bail!("A project's workbench is picked when the project is created and can't be changed.");
            }
        }
        let section = match &edit.section {
            Some(Some(s)) if !s.trim().is_empty() => Some(Some(self.find_section(s)?.id.clone())),
            Some(_) => Some(None),
            None => None,
        };
        let model = match edit.model {
            Some(Some(m)) if !m.trim().is_empty() => {
                let m = m.trim();
                if !m.split_once('/').is_some_and(|(p, n)| !p.trim().is_empty() && !n.trim().is_empty()) {
                    anyhow::bail!("{m:?} is not provider/model");
                }
                Some(Some(m.to_string()))
            }
            Some(_) => Some(None),
            None => None,
        };
        let network = edit.network.map(|n| n.map(checked_network).transpose()).transpose()?;
        let p = &mut self.projects[i];
        if let Some(n) = network {
            p.network = n;
        }
        if let Some(m) = model {
            p.model = m;
        }
        if let Some(n) = name {
            p.name = n;
        }
        if let Some(d) = &edit.description {
            p.description = d.trim().to_string();
        }
        if let Some(w) = workdir {
            p.workdir = w;
        }
        if let Some(s) = sources {
            p.sources = s;
        }
        if let Some(v) = edit.pinned {
            p.pinned = v;
        }
        if let Some(v) = edit.archived {
            p.archived = v;
        }
        if let Some(s) = section {
            p.section = s;
        }
        p.updated = now();
        Ok(p.clone())
    }

    /// Take a project off the list. Its sessions stay, as sessions without a project.
    pub fn remove(&mut self, id: &str) -> anyhow::Result<Project> {
        let i = self.index(id)?;
        Ok(self.projects.remove(i))
    }

    // ---- sections ----------------------------------------------------------------------------------------------------

    /// A section by id, or by name (ignoring case).
    pub fn find_section(&self, id_or_name: &str) -> anyhow::Result<&Section> {
        let want = id_or_name.trim();
        self.sections
            .iter()
            .find(|s| s.id == want)
            .or_else(|| self.sections.iter().find(|s| s.name.eq_ignore_ascii_case(want)))
            .ok_or_else(|| anyhow::anyhow!("no section {want:?}"))
    }

    fn section_index(&self, id_or_name: &str) -> anyhow::Result<usize> {
        let id = self.find_section(id_or_name)?.id.clone();
        Ok(self.sections.iter().position(|s| s.id == id).expect("found"))
    }

    /// A trimmed section name no other section has.
    fn checked_section_name(&self, name: &str, except: Option<&str>) -> anyhow::Result<String> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            anyhow::bail!("give the section a name");
        }
        if name.chars().count() > 60 {
            anyhow::bail!("the name is longer than 60 characters");
        }
        if self.sections.iter().any(|s| Some(s.id.as_str()) != except && s.name.eq_ignore_ascii_case(&name)) {
            anyhow::bail!("there is already a section called {name:?}");
        }
        Ok(name)
    }

    /// Add a section at the end of the list.
    pub fn create_section(&mut self, name: &str) -> anyhow::Result<Section> {
        let name = self.checked_section_name(name, None)?;
        let s = Section { id: new_section_id(), name, created: now() };
        self.sections.push(s.clone());
        Ok(s)
    }

    pub fn rename_section(&mut self, id_or_name: &str, name: &str) -> anyhow::Result<Section> {
        let i = self.section_index(id_or_name)?;
        let id = self.sections[i].id.clone();
        let name = self.checked_section_name(name, Some(&id))?;
        self.sections[i].name = name;
        Ok(self.sections[i].clone())
    }

    /// Put a section at `to` in the list (0 is the top; past the end is the bottom).
    pub fn move_section(&mut self, id_or_name: &str, to: usize) -> anyhow::Result<()> {
        let i = self.section_index(id_or_name)?;
        let s = self.sections.remove(i);
        let to = to.min(self.sections.len());
        self.sections.insert(to, s);
        Ok(())
    }

    /// Take a section off the list. Its projects stay, without a section. Returns how many there were.
    pub fn remove_section(&mut self, id_or_name: &str) -> anyhow::Result<usize> {
        let i = self.section_index(id_or_name)?;
        let s = self.sections.remove(i);
        let mut n = 0;
        for p in self.projects.iter_mut().filter(|p| p.section.as_deref() == Some(s.id.as_str())) {
            p.section = None;
            n += 1;
        }
        Ok(n)
    }

    /// The section a project is in, if it is in one that still exists.
    pub fn section_of(&self, p: &Project) -> Option<&Section> {
        let id = p.section.as_deref()?;
        self.sections.iter().find(|s| s.id == id)
    }

    // ---- sessions ----------------------------------------------------------------------------------------------------

    /// Archive or bring back sessions. Returns how many changed.
    pub fn set_archived<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>, archived: bool) -> usize {
        let mut n = 0;
        for id in ids {
            let changed = if archived {
                self.archived_sessions.insert(id.to_string())
            } else {
                self.archived_sessions.remove(id)
            };
            n += changed as usize;
        }
        n
    }

    pub fn is_archived(&self, session_id: &str) -> bool {
        self.archived_sessions.contains(session_id)
    }

    /// Pin a session, or unpin it. Returns whether it changed.
    pub fn set_pinned(&mut self, session_id: &str, pinned: bool) -> bool {
        if pinned {
            self.pinned_sessions.insert(session_id.to_string())
        } else {
            self.pinned_sessions.remove(session_id)
        }
    }

    pub fn is_pinned(&self, session_id: &str) -> bool {
        self.pinned_sessions.contains(session_id)
    }

    /// Keep `view` (`focused`, `normal`, `thinking` or `verbose`) for a session; None goes back to the app's default.
    pub fn set_view(&mut self, session_id: &str, view: Option<&str>) -> anyhow::Result<()> {
        match view {
            None => {
                self.session_views.remove(session_id);
            }
            Some(v @ ("focused" | "normal" | "thinking" | "verbose")) => {
                self.session_views.insert(session_id.to_string(), v.to_string());
            }
            Some(v) => anyhow::bail!("unknown transcript view {v:?}; use focused, normal, thinking or verbose"),
        }
        Ok(())
    }

    pub fn view_of(&self, session_id: &str) -> Option<&str> {
        self.session_views.get(session_id).map(String::as_str)
    }

    /// Drop everything kept about a session (after it is deleted).
    pub fn forget_session(&mut self, session_id: &str) {
        self.archived_sessions.remove(session_id);
        self.pinned_sessions.remove(session_id);
        self.session_views.remove(session_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("work");
        let b = t.path().join("src");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let (a, b) = (a.canonicalize().unwrap(), b.canonicalize().unwrap());
        (t, a, b)
    }

    #[test]
    fn spaces_require_explicit_immutable_mode_and_read_legacy_projects() {
        let (tmp, work, src) = dirs();
        let mut ps = Projects::default();
        let draft = Draft { name: "Space".into(), workdir: Some(Folder::local(&work)), ..Draft::default() };
        assert!(ps.create_space(draft.clone()).unwrap_err().to_string().contains("Choose a space mode"));
        assert!(ps.create_space(Draft { space_mode: Some(SpaceMode::Managed), ..draft.clone() }).is_err());
        assert!(ps.projects.is_empty());
        let p = ps.create_space(Draft { space_mode: Some(SpaceMode::Collaborative), ..draft }).unwrap();
        assert_eq!(p.space_mode, Some(SpaceMode::Collaborative));
        let path = tmp.path().join("projects.json");
        ps.save(&path).unwrap();
        let mut saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["projects"][0]["space_mode"], "collaborative");
        let old = saved["projects"][0].as_object_mut().unwrap();
        old.remove("space_mode");
        std::fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
        let mut legacy = Projects::load(&path).unwrap();
        assert_eq!(legacy.get(&p.id).unwrap().space_mode, None);
        assert_eq!(legacy.get(&p.id).unwrap().effective_space_mode(), Some(SpaceMode::Collaborative));
        // A legacy record keeps its ID and omitted field; there is no eager migration.
        let before = legacy.get(&p.id).unwrap().clone();
        for edit in [
            serde_json::json!({"space_mode": "managed", "name": "No"}),
            serde_json::json!({"space_mode": null, "name": "No"}),
        ] {
            assert!(legacy.update(&p.id, serde_json::from_value(edit).unwrap()).is_err());
            assert_eq!(legacy.get(&p.id).unwrap(), &before);
        }
        let same = serde_json::from_value(serde_json::json!({"space_mode": "collaborative"})).unwrap();
        assert_eq!(legacy.update(&p.id, same).unwrap().space_mode, None);
        let bot = legacy
            .create(Draft {
                name: "Bot".into(),
                kind: Kind::Bot,
                workdir: Some(Folder::local(&src)),
                ..Draft::default()
            })
            .unwrap();
        assert_eq!(bot.space_mode, None);
        assert_eq!(bot.effective_space_mode(), None);
        assert!(legacy
            .update(&bot.id, serde_json::from_value(serde_json::json!({"space_mode":"collaborative"})).unwrap())
            .is_err());
    }

    #[test]
    fn create_checks_and_keeps_folders() {
        let (t, work, src) = dirs();
        let mut ps = Projects::default();
        let p = ps
            .create(Draft {
                name: "  Billing   api ".into(),
                workdir: Some(Folder::local(&work)),
                sources: vec![Folder::local(&src), Folder::local(""), Folder::local(&src), Folder::local(&work)],
                workbench: None,
                section: None,
                description: String::new(),
                kind: Kind::Project,
                space_mode: None,
            })
            .unwrap();
        assert_eq!(p.name, "Billing api");
        assert!(p.id.starts_with("p-"));
        assert_eq!(p.workdir, Folder::local(&work));
        assert_eq!(p.sources, vec![Folder::local(&src), Folder::local(&work)]);
        assert_eq!(p.source_dirs(), vec![src.clone(), work.clone()]);

        // Names are unique, ignoring case; folders must exist and be absolute.
        let again = Draft {
            name: "billing API".into(),
            workdir: Some(Folder::local(&work)),
            sources: vec![],
            ..Draft::default()
        };
        assert!(ps.create(again).unwrap_err().to_string().contains("already"));
        let missing = Draft {
            name: "x".into(),
            workdir: Some(Folder::local(t.path().join("nope"))),
            sources: vec![],
            ..Draft::default()
        };
        assert!(ps.create(missing).unwrap_err().to_string().contains("not a folder"));
        let relative =
            Draft { name: "x".into(), workdir: Some(Folder::local("rel")), sources: vec![], ..Draft::default() };
        assert!(ps.create(relative).unwrap_err().to_string().contains("absolute"));
        assert!(ps.create(Draft { name: "x".into(), ..Draft::default() }).is_err());
        assert!(ps
            .create(Draft {
                name: " ".into(),
                workdir: Some(Folder::local(&work)),
                sources: vec![],
                ..Draft::default()
            })
            .is_err());
        assert_eq!(ps.projects.len(), 1);
    }

    #[test]
    fn a_folder_has_one_project() {
        let (_t, work, src) = dirs();
        let mut ps = Projects::default();
        let a = ps.create(Draft { name: "A".into(), workdir: Some(Folder::local(&work)), ..Draft::default() }).unwrap();
        assert_eq!(ps.at_folder(&Folder::local(&work)).unwrap().id, a.id);
        assert!(ps.at_folder(&Folder::local(&src)).is_none());
        let err = ps
            .create(Draft { name: "B".into(), workdir: Some(Folder::local(work.join("."))), ..Draft::default() })
            .unwrap_err()
            .to_string();
        assert!(err.contains("already has a project, A"), "{err}");
        // A bot may share the folder, and an archived project leaves it free.
        ps.create(Draft {
            name: "Scout".into(),
            kind: Kind::Bot,
            workdir: Some(Folder::local(&work)),
            ..Draft::default()
        })
        .unwrap();
        ps.update(&a.id, Edit { archived: Some(true), ..Edit::default() }).unwrap();
        assert!(ps.at_folder(&Folder::local(&work)).is_none());
        ps.create(Draft { name: "B".into(), workdir: Some(Folder::local(&work)), ..Draft::default() }).unwrap();
    }

    #[test]
    fn a_description_is_kept_and_can_change() {
        let (_t, work, _) = dirs();
        let mut ps = Projects::default();
        let p = ps
            .create(Draft {
                name: "D".into(),
                description: "  billing  ".into(),
                workdir: Some(Folder::local(&work)),
                ..Draft::default()
            })
            .unwrap();
        assert_eq!(p.description, "billing");
        let p = ps.update(&p.id, Edit { description: Some("payments".into()), ..Edit::default() }).unwrap();
        assert_eq!(p.description, "payments");
        let p = ps.update(&p.id, Edit { name: Some("E".into()), ..Edit::default() }).unwrap();
        assert_eq!(p.description, "payments");
        let json =
            serde_json::to_value(ps.update(&p.id, Edit { description: Some(" ".into()), ..Edit::default() }).unwrap())
                .unwrap();
        assert!(json.get("description").is_none());
    }

    #[test]
    fn ssh_folders_are_kept_when_well_formed() {
        let (_t, work, _) = dirs();
        let raw = r#"{"kind": "ssh", "host": "me@box", "path": "/srv/app/"}"#;
        let f: Folder = serde_json::from_str(raw).unwrap();
        assert_eq!(f.label(), "me@box:/srv/app/");
        assert!(f.local_path().is_none() && !f.is_local());
        let mut ps = Projects::default();
        let p = ps
            .create(Draft { name: "remote".into(), workdir: Some(f.clone()), sources: vec![], ..Draft::default() })
            .unwrap();
        assert_eq!(p.workdir, Folder::Ssh { host: "me@box".into(), path: "/srv/app".into() });
        assert_eq!(p.workdir.place().label(), "me@box:/srv/app");
        assert!(p.source_dirs().is_empty());
        let mixed = Draft {
            name: "mixed".into(),
            workdir: Some(Folder::local(&work)),
            sources: vec![f.clone()],
            ..Draft::default()
        };
        assert!(ps.create(mixed).unwrap_err().to_string().contains("same computer"));
        let other = Folder::Ssh { host: "me@other".into(), path: "/srv/lib".into() };
        let elsewhere = ps.create(Draft {
            name: "elsewhere".into(),
            workdir: Some(f.clone()),
            sources: vec![other.clone()],
            ..Draft::default()
        });
        assert!(elsewhere.is_err());
        let lib = Folder::Ssh { host: "box".into(), path: "/srv/lib".into() };
        // The folder has a project: a second one there, by any name for the same computer, is refused.
        let again = Folder::Ssh { host: "box".into(), path: "/srv/app/".into() };
        let err = ps
            .create(Draft { name: "again".into(), workdir: Some(again), ..Draft::default() })
            .unwrap_err()
            .to_string();
        assert!(err.contains("already has a project, remote"), "{err}");
        let web = Folder::Ssh { host: "me@box".into(), path: "/srv/web".into() };
        let both = ps
            .create(Draft { name: "both".into(), workdir: Some(web), sources: vec![lib], ..Draft::default() })
            .unwrap();
        assert_eq!(both.sources.len(), 1);
        assert!(ps.update(&both.id, Edit { sources: Some(vec![other]), ..Edit::default() }).is_err());
        for (host, path) in [("-oProxyCommand=x", "/srv"), ("me@box", "srv"), ("me box", "/srv"), ("", "/srv")] {
            let bad = Folder::Ssh { host: host.into(), path: path.into() };
            assert!(
                ps.create(Draft { name: format!("bad {host}{path}"), workdir: Some(bad), ..Draft::default() }).is_err(),
                "{host} {path}"
            );
        }
    }

    #[test]
    fn one_workbench_kept_from_creation() {
        let (_t, work, _src) = dirs();
        let mut ps = Projects::default();
        let draft: Draft = serde_json::from_value(serde_json::json!({
            "name": "P", "workdir": {"kind": "local", "path": work}, "workbench": " dev "
        }))
        .unwrap();
        let p = ps.create(draft).unwrap();
        assert_eq!(p.workbench.as_deref(), Some("dev"));
        let edit = |v: serde_json::Value| -> Edit { serde_json::from_value(v).unwrap() };
        let p = ps.update(&p.id, edit(serde_json::json!({"pinned": true}))).unwrap();
        assert_eq!(p.workbench.as_deref(), Some("dev"));
        let p = ps.update(&p.id, edit(serde_json::json!({"workbench": "dev", "name": "P2"}))).unwrap();
        assert_eq!((p.name.as_str(), p.workbench.as_deref()), ("P2", Some("dev")));
        for change in [
            serde_json::json!({"workbench": "research"}),
            serde_json::json!({"workbench": null}),
            serde_json::json!({"workbench": " ", "name": "P3"}),
        ] {
            let err = ps.update(&p.id, edit(change)).unwrap_err().to_string();
            assert!(err.contains("can't be changed"), "{err}");
        }
        assert_eq!(ps.get(&p.id).unwrap().name, "P2");
        assert_eq!(ps.get(&p.id).unwrap().workbench.as_deref(), Some("dev"));
        let bare =
            ps.create(Draft { name: "Q".into(), workdir: Some(Folder::local(&_src)), ..Draft::default() }).unwrap();
        assert_eq!(bare.workbench, None);
        assert!(!serde_json::to_string(&bare).unwrap().contains("workbench"));
        assert!(ps.update(&bare.id, edit(serde_json::json!({"workbench": "dev"}))).is_err());
        assert!(ps.update(&bare.id, edit(serde_json::json!({"workbench": null}))).is_ok());
    }

    #[test]
    fn project_store_rejects_blank_or_broken_files_and_preserves_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.json");
        assert!(Projects::load(&path).unwrap().projects.is_empty());
        for raw in ["", " \n", "{broken"] {
            std::fs::write(&path, raw).unwrap();
            let err = Projects::load(&path).unwrap_err().to_string();
            assert!(err.contains("projects.json"), "{err}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
            Projects::default().save(&path).unwrap();
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // Failed replacement must not leave our temporary file behind.
        let blocked = dir.path().join("blocked.json");
        std::fs::create_dir(&blocked).unwrap();
        assert!(Projects::default().save(&blocked).is_err());
        assert!(blocked.is_dir());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn concurrent_project_snapshot_writes_never_expose_partial_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.json");
        let snapshot = |writer: &str| {
            let mut ps = Projects::default();
            ps.extra.insert("future".into(), Value::String(writer.repeat(4096)));
            ps
        };
        snapshot("A").save(&path).unwrap();
        std::thread::scope(|scope| {
            for writer in ["A", "B"] {
                let path = &path;
                let snapshot = snapshot(writer);
                scope.spawn(move || {
                    for _ in 0..16 {
                        snapshot.save(path).unwrap();
                    }
                });
            }
            for _ in 0..32 {
                let got = Projects::load(&path).unwrap();
                let text = got.extra["future"].as_str().unwrap();
                assert!(text == "A".repeat(4096) || text == "B".repeat(4096));
            }
        });
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn edit_pin_archive_remove_and_round_trip() {
        let (t, work, src) = dirs();
        let path = t.path().join("home").join("projects.json");
        let mut ps = Projects::load(&path).unwrap();
        let a = ps
            .create(Draft {
                name: "A".into(),
                workdir: Some(Folder::local(&work)),
                sources: vec![],
                ..Draft::default()
            })
            .unwrap();
        let b = ps
            .create(Draft { name: "B".into(), workdir: Some(Folder::local(&src)), sources: vec![], ..Draft::default() })
            .unwrap();
        let a2 = ps
            .update(&a.id, Edit { pinned: Some(true), sources: Some(vec![Folder::local(&src)]), ..Edit::default() })
            .unwrap();
        assert!(a2.pinned && !a2.archived);
        assert_eq!(a2.name, "A");
        assert_eq!(a2.sources, vec![Folder::local(&src)]);
        assert!(ps.update(&a.id, Edit { name: Some("b".into()), ..Edit::default() }).is_err());
        ps.update(&b.id, Edit { archived: Some(true), name: Some("Bee".into()), ..Edit::default() }).unwrap();
        assert_eq!(ps.set_archived(["s1", "s2", "s1"], true), 2);
        assert_eq!(ps.set_archived(["s2", "s3"], false), 1);
        ps.extra.insert("future".into(), Value::Bool(true));
        ps.save(&path).unwrap();

        let mut back = Projects::load(&path).unwrap();
        let shape = |ps: &Projects| -> Vec<(String, String, Folder, Vec<Folder>, bool, bool)> {
            ps.projects
                .iter()
                .map(|p| (p.id.clone(), p.name.clone(), p.workdir.clone(), p.sources.clone(), p.pinned, p.archived))
                .collect()
        };
        assert_eq!(shape(&back), shape(&ps));
        assert!(back.is_archived("s1") && !back.is_archived("s2"));
        assert!(back.set_pinned("s1", true) && !back.set_pinned("s1", true));
        back.set_view("s2", Some("focused")).unwrap();
        assert_eq!(back.view_of("s2"), Some("focused"));
        back.set_view("s2", None).unwrap();
        back.set_view("s1", Some("verbose")).unwrap();
        assert!(back.set_view("s1", Some("loud")).is_err());
        back.save(&path).unwrap();
        let mut again = Projects::load(&path).unwrap();
        assert!(again.is_pinned("s1") && !again.is_pinned("s2"));
        assert_eq!(again.view_of("s1"), Some("verbose"));
        again.forget_session("s1");
        assert!(!again.is_pinned("s1") && !again.is_archived("s1") && again.view_of("s1").is_none());
        assert_eq!(back.extra.get("future"), Some(&Value::Bool(true)));
        assert_eq!(back.find("bee").unwrap().id, b.id);
        assert_eq!(back.find(&a.id).unwrap().name, "A");
        assert!(back.find("nobody").is_err());

        assert_eq!(back.remove(&a.id).unwrap().id, a.id);
        assert!(back.remove(&a.id).is_err());
        assert_eq!(back.projects.len(), 1);
    }

    #[test]
    fn sections_file_projects() {
        let (t, work, src) = dirs();
        let path = t.path().join("projects.json");
        let mut ps = Projects::default();
        let work_s = ps.create_section("  Work ").unwrap();
        assert_eq!(work_s.name, "Work");
        assert!(work_s.id.starts_with("s-"));
        assert!(ps.create_section("work").unwrap_err().to_string().contains("already"));
        assert!(ps.create_section("   ").is_err());
        let side = ps.create_section("Side").unwrap();

        // Filed by name when made, moved by id, taken out with null.
        let draft = |name: &str, dir: &Path, section: Option<&str>| Draft {
            name: name.into(),
            workdir: Some(Folder::local(dir)),
            section: section.map(str::to_string),
            ..Draft::default()
        };
        let a = ps.create(draft("A", &work, Some("work"))).unwrap();
        assert_eq!(a.section.as_deref(), Some(work_s.id.as_str()));
        assert!(ps.create(draft("C", &src, Some("nowhere"))).unwrap_err().to_string().contains("no section"));
        let b = ps.create(draft("B", &src, None)).unwrap();
        assert_eq!(b.section, None);
        let edit = |v: serde_json::Value| -> Edit { serde_json::from_value(v).unwrap() };
        let b = ps.update(&b.id, edit(serde_json::json!({"section": side.id}))).unwrap();
        assert_eq!(ps.section_of(&b).unwrap().name, "Side");
        let b = ps.update(&b.id, edit(serde_json::json!({"pinned": true}))).unwrap();
        assert_eq!(b.section.as_deref(), Some(side.id.as_str()));
        let b = ps.update(&b.id, edit(serde_json::json!({"section": null}))).unwrap();
        assert_eq!(b.section, None);

        // Rename, reorder, remove (its projects stay, without a section).
        ps.rename_section(&side.id, "Later").unwrap();
        assert!(ps.rename_section("later", "WORK").is_err());
        ps.rename_section("later", "later").unwrap();
        ps.move_section("later", 0).unwrap();
        assert_eq!(ps.sections.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["later", "Work"]);
        ps.move_section("later", 99).unwrap();
        assert_eq!(ps.sections[1].name, "later");
        ps.save(&path).unwrap();
        let mut back = Projects::load(&path).unwrap();
        assert_eq!(back.sections, ps.sections);
        assert_eq!(back.remove_section("work").unwrap(), 1);
        assert_eq!(back.get(&a.id).unwrap().section, None);
        assert!(back.remove_section("work").is_err());
        assert_eq!(back.sections.len(), 1);

        // Times come back exactly as saved (this one lost its last digit before serde_json's float_roundtrip).
        let s = Section { id: "s".into(), name: "x".into(), created: 1796822234.2119203 };
        let back: Section = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);

        // A file from before sections reads and writes without them.
        let old = Projects::default();
        assert!(!serde_json::to_string(&old).unwrap().contains("sections"));
    }

    #[test]
    fn a_project_keeps_its_mcp_servers_and_plugins() {
        let (_t, work, _) = dirs();
        let mut ps = Projects::default();
        let p = ps.create(Draft { name: "M".into(), workdir: Some(Folder::local(&work)), ..Draft::default() }).unwrap();
        assert!(ps.set_mcp_server(&p.id, "bad name", serde_json::json!({"command": "x"})).is_err());
        assert!(ps.set_mcp_server(&p.id, "gh", serde_json::json!({"args": []})).is_err());
        ps.set_mcp_server(&p.id, "gh", serde_json::json!({"command": "npx", "args": ["-y", "gh"]})).unwrap();
        ps.set_plugin(&p.id, "b@m", true).unwrap();
        let p = ps.set_plugin(&p.id, "a@m", true).unwrap();
        assert_eq!(p.plugins, vec!["a@m".to_string(), "b@m".to_string()]);
        assert!(ps.plugin_used("a@m", None));
        assert!(!ps.plugin_used("a@m", Some(&p.id)));

        // A session's config gets them, and the project's servers win over config.json's of the same name.
        let mut config = crate::Config::default();
        config.mcp_servers.insert("gh".into(), serde_json::json!({"command": "old"}));
        config.mcp_servers.insert("other".into(), serde_json::json!({"command": "o"}));
        p.apply(&mut config);
        let all = config.session_mcp_servers();
        assert_eq!(all["gh"]["command"], "npx");
        assert!(all.contains_key("other"));
        assert_eq!(config.project_plugins, p.plugins);
        // Its chats keep memory in the project's own folder.
        assert_eq!(config.memory_folder(), Some(crate::config::home().join("projects").join(&p.id).join("memory")));
        // Never written into a session's own config.
        let saved = serde_json::to_value(&config).unwrap();
        assert!(saved.get("project_mcp_servers").is_none() && saved.get("project_plugins").is_none());

        let p = ps.remove_mcp_server(&p.id, "gh").unwrap();
        assert!(p.mcp_servers.is_empty());
        let p = ps.set_plugin(&p.id, "a@m", false).unwrap();
        assert_eq!(p.plugins, vec!["b@m".to_string()]);
    }
}
