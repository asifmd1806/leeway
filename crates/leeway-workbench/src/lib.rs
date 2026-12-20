//! Workbenches: everything Leeway needs for one kind of work (coding, research, security, ...): tools, skills,
//! instructions for the model, and panels beside the chat that show the workbench's own data.
//!
//! A workbench is a type that implements [`Workbench`]. The ones that ship with Leeway are crates of their own
//! (`workbenches/dev`, `workbenches/research`) that the app lists in its catalog; a folder with a `plugin.json` that
//! has a `workbench` object is one too, through [`folder::FolderWorkbench`].
//!
//! ```ignore
//! struct Notes;
//!
//! impl Workbench for Notes {
//!     fn about(&self) -> About {
//!         About::new("notes", "Notes").summary("Keep notes beside the chat.").version("0.1.0")
//!     }
//!     fn panels(&self) -> Vec<Panel> {
//!         vec![Panel::new("today", "Today", ViewKind::Markdown)]
//!     }
//!     fn tools(&self) -> Vec<Arc<dyn Tool>> {
//!         vec![Arc::new(AddNote)]
//!     }
//!     fn files(&self) -> Vec<(&'static str, &'static str)> {
//!         vec![("INSTRUCTIONS.md", include_str!("../INSTRUCTIONS.md"))]
//!     }
//!     fn panel(&self, id: &str, ctx: &PanelContext) -> Result<View, String> {
//!         match id {
//!             "today" => Ok(Markdown { markdown: read_today(ctx.workdir), empty: None }.into()),
//!             _ => Err(format!("no panel {id}")),
//!         }
//!     }
//! }
//! ```
//!
//! Nothing is on until the person installs it (Settings > Workbenches, or `leeway workbench install`). Installing
//! makes the folder `~/.leeway/workbenches/NAME/`, where the workbench's [`Workbench::files`] go: `INSTRUCTIONS.md`
//! is added to the system prompt of sessions that use it and `skills/NAME/SKILL.md` are its skills. See
//! [`catalog::Catalog`].

pub mod catalog;
pub mod folder;
pub mod view;

pub use catalog::{Catalog, List as CatalogList, Row};
pub use view::{
    Action, Item, ItemReview, Markdown, ReviewTarget, Status, Structure, StructureSummary, Structures, View, ViewKind,
};

use leeway_core::plugin::{Plugin, Registry};
use leeway_core::skills::DirSkillSource;
use leeway_core::tool::Tool;
use leeway_core::Config;
use serde::Serialize;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A workbench. Only [`Workbench::about`] is required; the rest default to nothing.
pub trait Workbench: Send + Sync {
    /// Its name (letters, digits, `_` and `-`; the folder it is installed in) and what Settings shows of it.
    fn about(&self) -> About;

    /// Its panels, in the order the workbench panel shows them.
    fn panels(&self) -> Vec<Panel> {
        vec![]
    }

    /// Tools the model gets in sessions that use the workbench.
    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        vec![]
    }

    /// Files written into its folder when it is installed, as `(path inside the folder, contents)`:
    /// `INSTRUCTIONS.md` for the system prompt and `skills/NAME/SKILL.md` for its skills. They are kept on disk so the
    /// person can read and change them, and are written again when the workbench's version changes.
    fn files(&self) -> Vec<(&'static str, &'static str)> {
        vec![]
    }

    /// The data for panel `id`. Called when the panel shows, after each tool call, when a turn ends and every
    /// `poll_s` while a turn runs. Panels with an app-drawn view ([`ViewKind::app_drawn`]) are never asked.
    fn panel(&self, id: &str, _ctx: &PanelContext) -> Result<View, String> {
        Err(format!("{} has no panel {id:?}", self.about().title))
    }

    /// Add what a session gets from the workbench, installed in `dir`: by default its tools, the skills in
    /// `dir/skills` and the instructions in `dir/INSTRUCTIONS.md`.
    fn register(&self, registry: &mut Registry, _config: &Config, dir: &Path) -> anyhow::Result<()> {
        for t in self.tools() {
            registry.add_tool(t);
        }
        if let Some(l) = self.net_limit() {
            registry.add_net_limit(l);
        }
        add_files(registry, &self.about().name, dir);
        Ok(())
    }

    /// What narrows the network of its projects' commands when the sandbox is on, if anything. The project page
    /// shows the sites it allows.
    fn net_limit(&self) -> Option<Arc<dyn leeway_core::sandbox::NetLimit>> {
        None
    }

    /// MCP servers to start for sessions that use it, as in config.json's `mcp_servers`.
    fn mcp_servers(&self, _dir: &Path) -> Map<String, Value> {
        Map::new()
    }

    /// Settings of its own, each a pick of one of a few words, shown in its section of Settings. Read them with
    /// [`chosen`].
    fn choices(&self) -> Vec<Choice> {
        vec![]
    }
}

/// A workbench setting that is one of a few words ("Render on": Automatic, GPU or CPU).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub key: String,
    pub label: String,
    pub options: Vec<String>,
    pub default: String,
}

impl Choice {
    pub fn new(key: &str, label: &str, options: &[&str]) -> Choice {
        Choice {
            key: key.into(),
            label: label.into(),
            options: options.iter().map(|o| o.to_string()).collect(),
            default: options.first().map(|o| o.to_string()).unwrap_or_default(),
        }
    }
}

/// Where workbench `name`'s settings are kept: outside its install folder, which an update writes again.
pub fn settings_path(name: &str) -> PathBuf {
    leeway_core::config::home().join("workbench-settings").join(format!("{name}.json"))
}

/// Workbench settings handed over by the app a host works for (see [`hold_settings`]), which stand in for the
/// host's own files while it holds them.
static HELD: std::sync::RwLock<Option<Map<String, Value>>> = std::sync::RwLock::new(None);

/// Use `settings` (each workbench's name to its settings, as [`all_settings`] gives them) in place of the files under
/// `workbench-settings/`, in memory only; None goes back to the files. An SSH host runs its chats with the settings
/// of the app connected to it, as it does with the app's other settings.
pub fn hold_settings(settings: Option<Map<String, Value>>) {
    if let Ok(mut held) = HELD.write() {
        *held = settings;
    }
}

/// Every workbench's kept settings, by name, for handing to a host.
pub fn all_settings() -> Map<String, Value> {
    let mut all = Map::new();
    let dir = leeway_core::config::home().join("workbench-settings");
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let (Some(name), Some("json")) =
            (path.file_stem().and_then(|n| n.to_str()), path.extension().and_then(|e| e.to_str()))
        else {
            continue;
        };
        if let Some(v) =
            std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).filter(Value::is_object)
        {
            all.insert(name.to_string(), v);
        }
    }
    all
}

/// Workbench `name`'s kept settings: the ones held for the app a host works for, else its file's.
pub fn kept_settings(name: &str) -> Map<String, Value> {
    if let Some(held) = HELD.read().ok().and_then(|h| h.clone()) {
        return held.get(name).and_then(Value::as_object).cloned().unwrap_or_default();
    }
    std::fs::read(settings_path(name))
        .ok()
        .and_then(|b| serde_json::from_slice::<Map<String, Value>>(&b).ok())
        .unwrap_or_default()
}

/// The person's pick for `choice` of workbench `name`, or its default when none (or no longer one of its words) is
/// kept.
pub fn chosen(name: &str, choice: &Choice) -> String {
    let kept = kept_settings(name);
    kept.get(&choice.key)
        .and_then(Value::as_str)
        .filter(|v| choice.options.iter().any(|o| o == v))
        .map(str::to_string)
        .unwrap_or_else(|| choice.default.clone())
}

/// Keep `value` as the pick for setting `key` of workbench `w`.
pub fn choose(w: &dyn Workbench, key: &str, value: &str) -> anyhow::Result<()> {
    let name = w.about().name;
    let choice =
        w.choices().into_iter().find(|c| c.key == key).ok_or_else(|| anyhow::anyhow!("{name} has no setting {key}"))?;
    if !choice.options.iter().any(|o| o == value) {
        anyhow::bail!("{} is one of {}", choice.label, choice.options.join(", "));
    }
    let path = settings_path(&name);
    let mut kept = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Map<String, Value>>(&b).ok())
        .unwrap_or_default();
    kept.insert(key.into(), Value::String(value.into()));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, serde_json::to_string_pretty(&kept)? + "\n")?;
    Ok(())
}

/// Add the skills in `dir/skills` and the instructions in `dir/INSTRUCTIONS.md`, when they are there.
pub fn add_files(registry: &mut Registry, name: &str, dir: &Path) {
    let skills = dir.join("skills");
    if skills.is_dir() {
        registry.add_skill_source(Arc::new(DirSkillSource { dirs: vec![skills] }));
    }
    let instructions = dir.join("INSTRUCTIONS.md");
    if instructions.is_file() {
        registry.add_instructions(name, instructions);
    }
}

/// What a workbench is, for Settings and the workbench panel.
#[derive(Clone, Debug, Default)]
pub struct About {
    pub name: String,
    pub title: String,
    /// One line.
    pub description: String,
    /// One or two sentences for Settings. Empty: the description.
    pub summary: String,
    pub version: Option<String>,
    /// Programs it needs on the PATH, such as `git`; Settings shows the missing ones.
    pub requires: Vec<String>,
    /// Hosts its tools reach, shown before it is installed.
    pub network: Vec<String>,
    /// Starter prompts. The app no longer shows them; kept for the list it sends.
    pub starters: Vec<String>,
    pub layout: Layout,
}

impl About {
    pub fn new(name: &str, title: &str) -> About {
        About { name: name.into(), title: title.into(), ..About::default() }
    }

    pub fn description(mut self, s: &str) -> About {
        self.description = s.into();
        self
    }

    pub fn summary(mut self, s: &str) -> About {
        self.summary = s.into();
        self
    }

    pub fn version(mut self, s: &str) -> About {
        self.version = Some(s.into());
        self
    }

    pub fn requires(mut self, programs: &[&str]) -> About {
        self.requires = programs.iter().map(|s| s.to_string()).collect();
        self
    }

    pub fn network(mut self, hosts: &[&str]) -> About {
        self.network = hosts.iter().map(|s| s.to_string()).collect();
        self
    }

    pub fn starters(mut self, prompts: &[&str]) -> About {
        self.starters = prompts.iter().map(|s| s.to_string()).collect();
        self
    }

    pub fn layout(mut self, layout: Layout) -> About {
        self.layout = layout;
        self
    }
}

/// How the workbench panel lays a workbench's panels out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    /// One panel at a time, a tab for each.
    #[default]
    Tabs,
    /// Every panel at once, one under another, each under its title.
    Stack,
}

/// One panel of a workbench.
#[derive(Clone, Debug, Serialize)]
pub struct Panel {
    pub id: String,
    pub title: String,
    pub view: ViewKind,
    /// Ask for the data this often (seconds) while a turn runs; otherwise only at the moments
    /// [`Workbench::panel`] names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poll_s: Option<f64>,
}

impl Panel {
    pub fn new(id: &str, title: &str, view: ViewKind) -> Panel {
        Panel { id: id.into(), title: title.into(), view, poll_s: None }
    }

    /// Refresh every `seconds` (1 to 3600) while a turn runs.
    pub fn poll(mut self, seconds: f64) -> Panel {
        self.poll_s = Some(seconds.clamp(1.0, 3600.0));
        self
    }
}

/// Where a panel is asked for its data.
pub struct PanelContext<'a> {
    /// The session's working folder.
    pub workdir: &'a Path,
    /// The session's folder, once the session is saved (after its first message). Keep what tools did here, such
    /// as test runs or jobs, so the panel can show this session's work.
    pub session_dir: Option<&'a Path>,
    /// The workbench's installed folder.
    pub dir: &'a Path,
}

/// The folder a tool keeps this workbench's state in for a session: `SESSION/workbench/NAME`.
pub fn state_dir(session_dir: &Path, name: &str) -> PathBuf {
    session_dir.join("workbench").join(name)
}

/// What a person sees of a workbench: in Settings, and beside a session. The app reads this JSON.
#[derive(Clone, Debug, Serialize)]
pub struct Info {
    pub name: String,
    pub title: String,
    pub description: String,
    pub summary: String,
    pub version: Option<String>,
    pub dir: String,
    /// Each program it needs, and whether it was found.
    pub requires: Vec<Requirement>,
    pub network: Vec<String>,
    pub tools: Vec<String>,
    pub skills: Vec<String>,
    pub mcp_servers: Vec<String>,
    /// Its settings of its own ([`Workbench::choices`]).
    pub choices: Vec<Choice>,
    pub instructions: Option<String>,
    pub starters: Vec<String>,
    pub panels: Vec<Panel>,
    pub layout: Layout,
}

#[derive(Clone, Debug, Serialize)]
pub struct Requirement {
    pub program: String,
    pub found: bool,
}

/// A workbench's info before it is installed: tools from [`Workbench::tools`], skills from [`Workbench::files`], MCP
/// servers from [`Workbench::mcp_servers`].
pub fn info_of(w: &dyn Workbench) -> Info {
    let skills = w
        .files()
        .iter()
        .filter_map(|(f, _)| f.strip_prefix("skills/")?.strip_suffix("/SKILL.md").map(str::to_string))
        .collect();
    let tools = w.tools().iter().map(|t| t.spec().name).collect();
    let mcp = w.mcp_servers(Path::new("")).keys().cloned().collect();
    info(w, String::new(), tools, skills, mcp, None)
}

fn info(
    w: &dyn Workbench,
    dir: String,
    tools: Vec<String>,
    skills: Vec<String>,
    mcp: Vec<String>,
    instructions: Option<String>,
) -> Info {
    let a = w.about();
    Info {
        summary: if a.summary.is_empty() { a.description.clone() } else { a.summary },
        name: a.name,
        title: a.title,
        description: a.description,
        version: a.version,
        dir,
        requires: a
            .requires
            .into_iter()
            .map(|p| Requirement { found: leeway_core::util::on_path(&p).is_some(), program: p })
            .collect(),
        network: a.network,
        tools,
        skills,
        mcp_servers: mcp,
        choices: w.choices(),
        instructions,
        starters: a.starters,
        panels: w.panels(),
        layout: a.layout,
    }
}

/// An installed workbench: the workbench and its folder. It is a [`Plugin`], so a session's registry installs it
/// like one (its tools are marked as the workbench's).
#[derive(Clone)]
pub struct Installed {
    pub workbench: Arc<dyn Workbench>,
    pub dir: PathBuf,
    /// It ships with Leeway (as opposed to a folder workbench).
    pub builtin: bool,
    name: String,
    description: String,
}

impl std::fmt::Debug for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Installed")
            .field("name", &self.name)
            .field("dir", &self.dir)
            .field("builtin", &self.builtin)
            .finish()
    }
}

impl Installed {
    pub fn new(workbench: Arc<dyn Workbench>, dir: PathBuf, builtin: bool) -> Installed {
        let a = workbench.about();
        Installed { workbench, dir, builtin, name: a.name, description: a.description }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn about(&self) -> About {
        self.workbench.about()
    }

    /// What it offers, read from what it registers.
    pub fn info(&self) -> Info {
        let mut r = Registry::new();
        if let Err(e) = self.workbench.register(&mut r, &Config::default(), &self.dir) {
            tracing::warn!(target: "workbench", workbench = %self.name, "workbench {}: {e:#}", self.name);
        }
        let tools = r.tools().iter().map(|t| t.spec().name).collect();
        let skills = r.skills(Path::new(".")).into_iter().map(|s| s.name).collect();
        let instructions = r.instructions().first().map(|(_, p)| p.display().to_string());
        let mcp = self.workbench.mcp_servers(&self.dir).keys().cloned().collect();
        info(self.workbench.as_ref(), self.dir.display().to_string(), tools, skills, mcp, instructions)
    }

    pub fn mcp_servers(&self) -> Map<String, Value> {
        self.workbench.mcp_servers(&self.dir)
    }

    /// Panel `id`'s data, as the JSON its view reads.
    pub fn run_panel(&self, id: &str, workdir: &Path, session_dir: Option<&Path>) -> Result<Value, String> {
        let title = self.about().title;
        let panel = self
            .workbench
            .panels()
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| format!("{title} has no panel {id:?}"))?;
        if panel.view.app_drawn() {
            return Err(format!(
                "{title} {}: the app fills the {} view itself; there is no command to run",
                panel.title,
                panel.view.as_str()
            ));
        }
        let ctx = PanelContext { workdir, session_dir, dir: &self.dir };
        let view = self.workbench.panel(id, &ctx)?;
        serde_json::to_value(view).map_err(|e| format!("{title} {}: {e}", panel.title))
    }
}

impl Plugin for Installed {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn register(&self, registry: &mut Registry, config: &Config) -> anyhow::Result<()> {
        self.workbench.register(registry, config, &self.dir)
    }
}

/// A name a workbench may have: 1 to 64 letters, digits, `_` or `-`.
pub fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// "just now", "5 min ago", "3 h ago", or the day, for times in panels.
pub fn ago(t: f64) -> String {
    let d = (leeway_core::util::now() - t).max(0.0);
    if d < 60.0 {
        "just now".into()
    } else if d < 3600.0 {
        format!("{} min ago", (d / 60.0) as u64)
    } else if d < 86400.0 {
        format!("{} h ago", (d / 3600.0) as u64)
    } else {
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let (_, m, day, ..) = leeway_core::util::civil(t.max(0.0) as u64);
        format!("{} {day:02}", MONTHS[(m as usize).clamp(1, 12) - 1])
    }
}
