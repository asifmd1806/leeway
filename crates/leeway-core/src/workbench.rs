//! Workbenches: a plugin folder made for one kind of work (coding, protein design, security, ...) that also brings
//! instructions, starter prompts and views for the panel beside the chat. A workbench is installed into
//! `~/.leeway/workbenches/NAME/` and is on in every new session unless the session's project picks a narrower set;
//! the session keeps its list (`workbenches` in its config.json), so a resumed session gets the same ones.
//!
//! Its `plugin.json` is a plugin's (tools, skills, hooks, MCP servers; see [`crate::manifest`]) plus a `workbench`
//! object:
//!
//! ```json
//! {
//!   "name": "protein",
//!   "description": "Fold sequences, fetch structures and look at them",
//!   "tools": [{"name": "protein_fold", "command": ["python3", "./tools/protein.py", "fold"], "...": "..."}],
//!   "skills": "skills",
//!   "workbench": {
//!     "title": "Protein",
//!     "summary": "Fold sequences with ESMFold and see structures beside the chat.",
//!     "version": "0.1.0",
//!     "requires": ["python3"],
//!     "network": ["api.esmatlas.com"],
//!     "instructions": "INSTRUCTIONS.md",
//!     "starters": ["Fetch PDB 1UBQ and describe its structure."],
//!     "layout": "tabs",
//!     "panels": [
//!       {"id": "structure", "title": "Structure", "view": "structure", "command": ["python3", "./tools/protein.py", "panel-structures"]},
//!       {"id": "jobs", "title": "Jobs", "view": "list", "command": ["python3", "./tools/protein.py", "panel-jobs"], "poll_s": 3}
//!     ]
//!   }
//! }
//! ```
//!
//! A panel's command runs in the session's working folder with `LEEWAY_SESSION` (the session's folder, when it has
//! one), `LEEWAY_WORKDIR` and `LEEWAY_PLUGIN_DIR` set, and prints one JSON object that the app draws with the named
//! view (see [`VIEWS`]). Panels never get to run code in the window: they hand data to views the app already has.

use crate::manifest::DirPlugin;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The views a panel can ask for. `list`: rows with a title, detail, status, badge and an expandable body.
/// `markdown`: a document. `structure`: molecular structures (alpha-carbon traces) drawn in 3D. `files`: the
/// session's folders as a tree, with a file view to read and edit them. `review`: the app's own review of a
/// repository's changes.
pub const VIEWS: &[&str] = &["list", "markdown", "structure", "files", "review"];

/// Views the app fills itself, from its own commands: their panels take no `command`. `review` picks two sides of
/// the session's repository (branches, commits, the working tree) and shows the diff.
pub const APP_VIEWS: &[&str] = &["files", "review"];

/// How a workbench's panels sit in the side panel. `tabs` (the default): one panel at a time, a tab for each.
/// `stack`: every panel at once, one under another, each under its title.
pub const LAYOUTS: &[&str] = &["tabs", "stack"];

/// Seconds a panel command may run before it is stopped.
pub const PANEL_TIMEOUT_S: u64 = 30;

/// Where workbenches are installed: `~/.leeway/workbenches`.
pub fn root() -> PathBuf {
    crate::config::home().join("workbenches")
}

/// One view of a workbench's panel.
#[derive(Clone, Debug, Serialize)]
pub struct Panel {
    pub id: String,
    pub title: String,
    pub view: String,
    /// Refresh this often (seconds) while a turn runs; otherwise panels refresh when a turn ends.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poll_s: Option<f64>,
    #[serde(skip)]
    command: Value,
}

/// A workbench as installed.
#[derive(Clone, Debug)]
pub struct Workbench {
    pub plugin: DirPlugin,
    pub title: String,
    pub summary: String,
    pub version: Option<String>,
    /// Programs it needs on the PATH, such as `python3`.
    pub requires: Vec<String>,
    /// Hosts its tools reach over the network, said before it is installed.
    pub network: Vec<String>,
    pub instructions: Option<PathBuf>,
    pub starters: Vec<String>,
    pub panels: Vec<Panel>,
    /// How the side panel lays its panels out (see [`LAYOUTS`]).
    pub layout: String,
}

/// What a person sees of a workbench: in Settings, and beside a session.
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
    pub instructions: Option<String>,
    pub starters: Vec<String>,
    pub panels: Vec<Panel>,
    pub layout: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Requirement {
    pub program: String,
    pub found: bool,
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

impl Workbench {
    /// The workbench in a plugin folder, or None when its `plugin.json` has no `workbench` object.
    pub fn from_plugin(plugin: DirPlugin) -> anyhow::Result<Option<Workbench>> {
        let Some(w) = plugin.manifest.get("workbench").cloned() else { return Ok(None) };
        let at = format!("workbench {}", plugin.name);
        if !w.is_object() {
            anyhow::bail!("{at}: \"workbench\" must be an object");
        }
        let mut panels = vec![];
        let mut ids = BTreeSet::new();
        for (i, p) in w.get("panels").and_then(Value::as_array).into_iter().flatten().enumerate() {
            let id = p.get("id").and_then(Value::as_str).unwrap_or("");
            if !valid_id(id) || !ids.insert(id.to_string()) {
                anyhow::bail!("{at}: panels[{i}] needs an \"id\" of letters, digits, _ or -, used once");
            }
            let view = p.get("view").and_then(Value::as_str).unwrap_or("list");
            if !VIEWS.contains(&view) {
                anyhow::bail!("{at}: panel {id}: view {view:?} is not one of {}", VIEWS.join(", "));
            }
            let command = p.get("command").cloned().unwrap_or(Value::Null);
            let ok = APP_VIEWS.contains(&view) || match &command {
                Value::String(s) => !s.trim().is_empty(),
                Value::Array(a) => !a.is_empty() && a.iter().all(Value::is_string),
                _ => false,
            };
            if !ok {
                anyhow::bail!("{at}: panel {id} needs a \"command\" (a list, or a shell string)");
            }
            panels.push(Panel {
                id: id.to_string(),
                title: p.get("title").and_then(Value::as_str).unwrap_or(id).to_string(),
                view: view.to_string(),
                poll_s: p.get("poll_s").and_then(Value::as_f64).map(|s| s.clamp(1.0, 3600.0)),
                command,
            });
        }
        let layout = w.get("layout").and_then(Value::as_str).unwrap_or("tabs");
        if !LAYOUTS.contains(&layout) {
            anyhow::bail!("{at}: layout {layout:?} is not one of {}", LAYOUTS.join(", "));
        }
        let instructions = plugin.instructions_file();
        Ok(Some(Workbench {
            layout: layout.to_string(),
            title: w.get("title").and_then(Value::as_str).unwrap_or(&plugin.name).to_string(),
            summary: w.get("summary").and_then(Value::as_str).unwrap_or(&plugin.description).to_string(),
            version: w.get("version").and_then(Value::as_str).map(str::to_string),
            requires: strings(w.get("requires")),
            network: strings(w.get("network")),
            instructions,
            starters: strings(w.get("starters")),
            panels,
            plugin,
        }))
    }

    /// Read the workbench in `dir`. A folder without a `workbench` object is an error.
    pub fn load(dir: &Path) -> anyhow::Result<Workbench> {
        let p = DirPlugin::load(dir)?;
        let name = p.name.clone();
        let w = Workbench::from_plugin(p)?
            .ok_or_else(|| anyhow::anyhow!("{}: plugin {name} has no \"workbench\" object, so it is not a workbench", dir.display()))?;
        w.plugin.tools()?;
        Ok(w)
    }

    pub fn name(&self) -> &str {
        &self.plugin.name
    }

    pub fn info(&self) -> Info {
        let skills = self
            .plugin
            .skills_dir()
            .map(|d| {
                use crate::skills::SkillSource;
                crate::skills::DirSkillSource { dirs: vec![d] }.skills(Path::new(".")).into_iter().map(|s| s.name).collect()
            })
            .unwrap_or_default();
        Info {
            name: self.plugin.name.clone(),
            title: self.title.clone(),
            description: self.plugin.description.clone(),
            summary: self.summary.clone(),
            version: self.version.clone(),
            dir: self.plugin.dir.display().to_string(),
            requires: self.requires.iter().map(|p| Requirement { program: p.clone(), found: on_path(p).is_some() }).collect(),
            network: self.network.clone(),
            tools: self.plugin.tools().map(|t| t.iter().map(|t| crate::tool::Tool::spec(t).name).collect()).unwrap_or_default(),
            skills,
            mcp_servers: self.plugin.mcp_servers().keys().cloned().collect(),
            instructions: self.instructions.as_ref().map(|p| p.display().to_string()),
            starters: self.starters.clone(),
            panels: self.panels.clone(),
            layout: self.layout.clone(),
        }
    }

    /// Run panel `id` and return the JSON it printed.
    pub fn run_panel(&self, id: &str, workdir: &Path, session_dir: Option<&Path>) -> Result<Value, String> {
        let panel = self.panels.iter().find(|p| p.id == id).ok_or_else(|| format!("{} has no panel {id:?}", self.title))?;
        let mut cmd = match &panel.command {
            Value::Array(a) => {
                let parts: Vec<String> = a.iter().filter_map(Value::as_str).map(|s| self.plugin.local(s)).collect();
                let mut c = Command::new(program(&parts[0]));
                c.args(&parts[1..]);
                c
            }
            Value::String(s) if cfg!(windows) => {
                let mut c = Command::new("cmd");
                c.arg("/C").arg(self.plugin.local_shell(s));
                c
            }
            Value::String(s) => {
                let mut c = Command::new("sh");
                c.arg("-c").arg(self.plugin.local_shell(s));
                c
            }
            _ => return Err(format!("panel {id} has no command")),
        };
        cmd.current_dir(workdir)
            .env("LEEWAY_PLUGIN_DIR", &self.plugin.dir)
            .env("LEEWAY_WORKDIR", workdir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match session_dir {
            Some(d) => cmd.env("LEEWAY_SESSION", d),
            None => cmd.env_remove("LEEWAY_SESSION"),
        };
        let (code, out, err) = run_with_timeout(cmd, Duration::from_secs(PANEL_TIMEOUT_S))
            .map_err(|e| format!("{} {}: could not start its command: {e}", self.title, panel.title))?;
        let Some(code) = code else {
            return Err(format!("{} {}: stopped after {PANEL_TIMEOUT_S}s", self.title, panel.title));
        };
        if code != 0 {
            let why = String::from_utf8_lossy(&err);
            let why = why.trim();
            let why: String = why.chars().rev().take(600).collect::<Vec<_>>().into_iter().rev().collect();
            return Err(format!("{} {}: its command exited with {code}{}", self.title, panel.title, if why.is_empty() { String::new() } else { format!(": {why}") }));
        }
        serde_json::from_slice(&out).map_err(|e| format!("{} {}: its command did not print JSON: {e}", self.title, panel.title))
    }
}

/// Run `cmd`, reading its output as it comes, and kill it after `limit`. `Ok((None, ..))` when it was killed.
fn run_with_timeout(mut cmd: Command, limit: Duration) -> std::io::Result<(Option<i32>, Vec<u8>, Vec<u8>)> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn()?;
    let mut so = child.stdout.take();
    let mut se = child.stderr.take();
    let out = std::thread::spawn(move || {
        let mut v = vec![];
        if let Some(s) = so.as_mut() {
            let _ = s.take(16 << 20).read_to_end(&mut v);
        }
        v
    });
    let err = std::thread::spawn(move || {
        let mut v = vec![];
        if let Some(s) = se.as_mut() {
            let _ = s.take(1 << 20).read_to_end(&mut v);
        }
        v
    });
    let deadline = Instant::now() + limit;
    let code = loop {
        if let Some(s) = child.try_wait()? {
            break Some(s.code().unwrap_or(-1));
        }
        if Instant::now() >= deadline {
            crate::bash::kill_group(child.id() as i32);
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    Ok((code, out.join().unwrap_or_default(), err.join().unwrap_or_default()))
}

/// `name` found on the PATH (with the PATHEXT endings on Windows), or a path that exists.
pub fn on_path(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if p.components().count() > 1 {
        return p.is_file().then(|| p.to_path_buf());
    }
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into()).split(';').map(str::to_string).collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&std::env::var_os("PATH")?) {
        for e in &exts {
            let f = dir.join(format!("{name}{e}"));
            if f.is_file() {
                return Some(f);
            }
        }
    }
    None
}

/// The program to start for `name`: `python3` falls back to `python` (and `py` on Windows), where Python is usually
/// installed under another name.
pub fn program(name: &str) -> String {
    if name == "python3" && on_path(name).is_none() {
        for alt in ["python", "py"] {
            if on_path(alt).is_some() {
                return alt.to_string();
            }
        }
    }
    name.to_string()
}

/// Every installed workbench, by folder name. Unreadable ones come back as errors.
pub fn installed() -> Vec<Result<Workbench, String>> {
    let Ok(rd) = std::fs::read_dir(root()) else { return vec![] };
    let mut dirs: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.join("plugin.json").is_file()).collect();
    dirs.sort();
    dirs.iter().map(|d| Workbench::load(d).map_err(|e| e.to_string())).collect()
}

/// The installed workbench called `name`.
pub fn find(name: &str) -> Option<anyhow::Result<Workbench>> {
    if !valid_id(name) {
        return None;
    }
    let d = root().join(name);
    if d.join("plugin.json").is_file() {
        return Some(Workbench::load(&d));
    }
    installed().into_iter().filter_map(Result::ok).find(|w| w.name() == name).map(Ok)
}

/// The workbenches a session with `config` uses: its own list, or every installed one.
pub fn active(config: &crate::Config) -> Vec<String> {
    match &config.workbenches {
        Some(list) => list.clone(),
        None => installed().into_iter().filter_map(Result::ok).map(|w| w.name().to_string()).collect(),
    }
}

/// Settle a new session's workbenches before it is created: the project's list when it has one, else the config's
/// own list or every installed workbench, keeping only installed ones. The session's config then names them, so a
/// resumed session gets the same set even after more are installed.
pub fn settle(config: &mut crate::Config, project: Option<&[String]>) {
    if let Some(p) = project {
        config.workbenches = Some(p.to_vec());
    }
    let installed: Vec<String> = installed().into_iter().filter_map(Result::ok).map(|w| w.name().to_string()).collect();
    config.workbenches = Some(active(config).into_iter().filter(|n| installed.contains(n)).collect());
}

/// Install the workbench in folder `src` (copied into [`root`] under its name). An installed one of the same name is
/// replaced only when `replace` is set.
pub fn install(src: &Path, replace: bool) -> anyhow::Result<Workbench> {
    let w = Workbench::load(src)?;
    let dest = root().join(w.name());
    let src_real = src.canonicalize()?;
    if dest.exists() {
        if dest.canonicalize()? == src_real {
            return Ok(w);
        }
        if !replace {
            anyhow::bail!("a workbench called {} is already installed", w.name());
        }
    }
    std::fs::create_dir_all(root())?;
    let tmp = root().join(format!(".{}.{}.tmp", w.name(), std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    copy_dir(&src_real, &tmp)?;
    if dest.exists() {
        std::fs::remove_dir_all(&dest)?;
    }
    std::fs::rename(&tmp, &dest)?;
    Workbench::load(&dest)
}

/// Install a workbench from its files, given as `(path inside the folder, contents)`. Used for the ones that ship
/// with Leeway.
pub fn install_files(name: &str, files: &[(&str, &[u8])], replace: bool) -> anyhow::Result<Workbench> {
    if !valid_id(name) {
        anyhow::bail!("{name:?} is not a workbench name");
    }
    let staging = std::env::temp_dir().join(format!("leeway-workbench-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    let dir = staging.join(name);
    for (rel, data) in files {
        let rel = Path::new(rel);
        if rel.is_absolute() || rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            anyhow::bail!("{}: not a path inside the workbench", rel.display());
        }
        let f = dir.join(rel);
        std::fs::create_dir_all(f.parent().unwrap_or(&dir))?;
        std::fs::write(&f, data)?;
        #[cfg(unix)]
        if data.starts_with(b"#!") {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755))?;
        }
    }
    let out = install(&dir, replace);
    let _ = std::fs::remove_dir_all(&staging);
    out
}

/// Remove the installed workbench `name`: its folder in [`root`]. Sessions that used it keep working without it.
pub fn uninstall(name: &str) -> anyhow::Result<()> {
    if !valid_id(name) {
        anyhow::bail!("{name:?} is not a workbench name");
    }
    let base = root().canonicalize().map_err(|_| anyhow::anyhow!("no workbench called {name} is installed"))?;
    let mut dir = base.join(name);
    if !dir.join("plugin.json").is_file() {
        // A folder whose plugin.json gives another name.
        dir = installed()
            .into_iter()
            .filter_map(Result::ok)
            .find(|w| w.name() == name)
            .map(|w| w.plugin.dir.clone())
            .ok_or_else(|| anyhow::anyhow!("no workbench called {name} is installed"))?;
    }
    let real = dir.canonicalize()?;
    if real.parent() != Some(base.as_path()) {
        anyhow::bail!("{} is not inside {}", real.display(), base.display());
    }
    std::fs::remove_dir_all(&real)?;
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let name = e.file_name();
        if name == ".git" || name == "__pycache__" {
            continue;
        }
        let ty = e.file_type()?;
        let dest = to.join(&name);
        if ty.is_dir() {
            copy_dir(&e.path(), &dest)?;
        } else if ty.is_file() {
            std::fs::copy(e.path(), &dest)?;
        }
        // Links are left out: a workbench is copied whole, not pointed at.
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write(dir: &Path, manifest: Value) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    }

    #[test]
    fn reads_the_workbench_object() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("chem");
        write(
            &d,
            json!({
                "description": "chemistry",
                "tools": [{"name": "t", "command": "true"}],
                "workbench": {
                    "title": "Chem", "requires": ["sh", "no-such-program-here"], "instructions": "I.md",
                    "starters": ["Hi"],
                    "panels": [
                        {"id": "a", "view": "markdown", "command": "echo '{\"markdown\": \"# hi\"}'", "poll_s": 0.1},
                        {"id": "r", "title": "Review", "view": "review"}
                    ]
                }
            }),
        );
        std::fs::write(d.join("I.md"), "Be careful.").unwrap();
        let w = Workbench::load(&d).unwrap();
        assert_eq!((w.name(), w.title.as_str(), w.summary.as_str()), ("chem", "Chem", "chemistry"));
        assert_eq!(w.instructions, Some(d.join("I.md")));
        let info = w.info();
        assert_eq!(info.tools, ["t"]);
        assert_eq!(info.panels[0].poll_s, Some(1.0));
        assert_eq!(info.layout, "tabs");
        #[cfg(unix)]
        assert!(info.requires[0].found);
        assert!(!info.requires[1].found);
        #[cfg(unix)]
        assert_eq!(w.run_panel("a", tmp.path(), None).unwrap(), json!({"markdown": "# hi"}));
        assert!(w.run_panel("b", tmp.path(), None).unwrap_err().contains("no panel"));
        // The review view is the app's own: it needs no command, and there is none to run.
        assert_eq!((info.panels[1].id.as_str(), info.panels[1].view.as_str()), ("r", "review"));
        assert!(w.run_panel("r", tmp.path(), None).unwrap_err().contains("no command"));
    }

    #[test]
    fn bad_workbenches_are_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let cases = [
            (json!({"name": "x"}), "not a workbench"),
            (json!({"workbench": {"panels": [{"id": "a", "view": "html", "command": "x"}]}}), "not one of"),
            (json!({"workbench": {"panels": [{"id": "a"}]}}), "needs a \"command\""),
            (json!({"workbench": {"panels": [{"id": "f", "view": "files"}, {"id": "a", "view": "list"}]}}), "panel a needs a \"command\""),
            (json!({"workbench": {"panels": [{"id": "a", "command": "x"}, {"id": "a", "command": "y"}]}}), "used once"),
            (json!({"workbench": {"panels": [{"id": "../a", "command": "x"}]}}), "needs an \"id\""),
            (json!({"workbench": [], "tools": []}), "must be an object"),
            (json!({"workbench": {"layout": "grid"}}), "layout"),
        ];
        for (i, (m, want)) in cases.into_iter().enumerate() {
            let d = tmp.path().join(format!("w{i}"));
            write(&d, m);
            let e = Workbench::load(&d).unwrap_err().to_string();
            assert!(e.contains(want), "{e} should say {want}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn panels_get_the_session_and_fail_clearly() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("p");
        write(
            &d,
            json!({"workbench": {"panels": [
                {"id": "env", "command": ["sh", "-c", "printf '{\"s\":\"%s\",\"w\":\"%s\",\"here\":\"%s\"}' \"$LEEWAY_SESSION\" \"$LEEWAY_WORKDIR\" \"$(pwd)\""]},
                {"id": "local", "command": ["./show.sh"]},
                {"id": "bad", "command": "echo nope; echo broke >&2; exit 3"},
                {"id": "text", "command": "echo not json"}
            ]}}),
        );
        std::fs::write(d.join("show.sh"), "#!/bin/sh\necho '{\"dir\": \"'\"$LEEWAY_PLUGIN_DIR\"'\"}'\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(d.join("show.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let w = Workbench::load(&d).unwrap();
        let work = tmp.path().canonicalize().unwrap();
        let v = w.run_panel("env", &work, Some(Path::new("/s/1"))).unwrap();
        assert_eq!(v, json!({"s": "/s/1", "w": work.display().to_string(), "here": work.display().to_string()}));
        assert_eq!(w.run_panel("local", &work, None).unwrap()["dir"], json!(d.display().to_string()));
        let e = w.run_panel("bad", &work, None).unwrap_err();
        assert!(e.contains("exited with 3: broke"), "{e}");
        assert!(w.run_panel("text", &work, None).unwrap_err().contains("did not print JSON"));
    }
}
