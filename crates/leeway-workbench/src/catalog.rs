//! Installing workbenches, and which ones a session uses.
//!
//! Installed workbenches are folders in `~/.leeway/workbenches/` (under `LEEWAY_HOME` when that is set):
//!
//! * a built-in one (it ships with Leeway, compiled in) is `NAME/` with a `workbench.json` that names it and the
//!   version whose [`Workbench::files`] are there. When Leeway brings a newer version, its files are written again.
//!   A folder named after a built-in workbench is always that workbench, so an older install of it moves over too.
//! * a folder workbench is a copy of its folder, with its `plugin.json` (see [`crate::folder`]).
//!
//! Nothing is installed by default. A session uses its project's workbench (a project picks one or none); a session
//! without a project uses none. It keeps what it got (`workbenches` in its config.json), so a resumed session gets the
//! same one.

use crate::folder::FolderWorkbench;
use crate::{info_of, valid_name, Info, Installed, Workbench};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The file that marks a built-in workbench's folder.
pub const MARKER: &str = "workbench.json";

/// Where workbenches are installed: `~/.leeway/workbenches`.
pub fn root() -> PathBuf {
    leeway_core::config::home().join("workbenches")
}

/// The workbenches Leeway knows: the built-in ones, and through [`root`] whatever is installed.
#[derive(Clone, Default)]
pub struct Catalog {
    builtins: Vec<Arc<dyn Workbench>>,
    /// Workbenches that no longer ship: not offered, the name can't be reused, and an installed copy is left alone
    /// and unused.
    retired: Vec<String>,
}

/// A workbench as Settings lists it.
#[derive(Clone, Debug, Serialize)]
pub struct Row {
    #[serde(flatten)]
    pub info: Info,
    pub installed: bool,
    /// It ships with Leeway (and can be installed again after it is removed).
    pub bundled: bool,
    /// An update is waiting. Built-in workbenches update themselves, so this is false for now.
    pub update: bool,
}

/// Settings' list: what is installed, then what ships with Leeway and is not installed.
#[derive(Clone, Debug, Serialize)]
pub struct List {
    /// Where workbenches are installed.
    pub dir: String,
    pub workbenches: Vec<Row>,
    /// Installed folders that could not be read.
    pub errors: Vec<String>,
}

impl Catalog {
    pub fn new(builtins: Vec<Arc<dyn Workbench>>) -> Catalog {
        Catalog { builtins, retired: vec![] }
    }

    /// The workbenches `names` were removed from Leeway: Settings doesn't list them, projects can't pick them, and an
    /// installed copy's folder is kept but not used (its sessions go on without a workbench).
    pub fn retired(mut self, names: &[&str]) -> Catalog {
        self.retired = names.iter().map(|n| n.to_string()).collect();
        self
    }

    pub fn is_retired(&self, name: &str) -> bool {
        self.retired.iter().any(|p| p == name)
    }

    pub fn builtins(&self) -> &[Arc<dyn Workbench>] {
        &self.builtins
    }

    pub fn builtin(&self, name: &str) -> Option<&Arc<dyn Workbench>> {
        self.builtins.iter().find(|w| w.about().name == name)
    }

    /// Every installed workbench, by folder name. Unreadable ones come back as errors.
    pub fn installed(&self) -> Vec<Result<Installed, String>> {
        let Ok(rd) = std::fs::read_dir(root()) else { return vec![] };
        let mut dirs: Vec<PathBuf> = rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
            .collect();
        dirs.sort();
        dirs.iter().filter_map(|d| self.load(d).map(|r| r.map_err(|e| format!("{e:#}")))).collect()
    }

    /// The workbench installed in folder `dir`, or None when the folder holds none.
    fn load(&self, dir: &Path) -> Option<anyhow::Result<Installed>> {
        let folder = dir.file_name()?.to_string_lossy().to_string();
        if self.is_retired(&folder) {
            return None;
        }
        if let Some(w) = self.builtin(&folder) {
            return Some(sync(w, dir).map(|()| Installed::new(w.clone(), dir.to_path_buf(), true)));
        }
        if dir.join(MARKER).is_file() {
            return Some(Err(anyhow::anyhow!(
                "{}: the {folder} workbench doesn't ship with this Leeway",
                dir.display()
            )));
        }
        if !dir.join("plugin.json").is_file() {
            return None;
        }
        Some(FolderWorkbench::load(dir).map(|w| Installed::new(Arc::new(w), dir.to_path_buf(), false)))
    }

    /// The installed workbench called `name`.
    pub fn find(&self, name: &str) -> Option<anyhow::Result<Installed>> {
        if !valid_name(name) {
            return None;
        }
        let d = root().join(name);
        if d.is_dir() {
            if let Some(w) = self.load(&d) {
                return Some(w);
            }
        }
        // A folder whose plugin.json gives another name.
        self.installed().into_iter().filter_map(Result::ok).find(|w| w.name() == name).map(Ok)
    }

    fn installed_names(&self) -> Vec<String> {
        self.installed().into_iter().filter_map(Result::ok).map(|w| w.name().to_string()).collect()
    }

    /// The workbenches a session with `config` uses, by name: the one [`Catalog::settle`] gave it, or none.
    pub fn active(&self, config: &leeway_core::Config) -> Vec<String> {
        config.workbenches.clone().unwrap_or_default()
    }

    /// The installed workbenches a session with `config` uses. One that was removed, or no longer reads, is left
    /// out (with a line on stderr), so the session still opens.
    pub fn session(&self, config: &leeway_core::Config) -> Vec<Installed> {
        let mut out = vec![];
        for name in self.active(config) {
            match self.find(&name) {
                Some(Ok(w)) => out.push(w),
                Some(Err(e)) => tracing::warn!(target: "workbench", workbench = %name, "workbench {name}: {e:#}"),
                None => {
                    tracing::warn!(target: "workbench", workbench = %name, "workbench {name} is not installed; the session goes on without it")
                }
            }
        }
        out
    }

    /// Settle a new session's workbench before it is created: `workbench` is its project's (None for a session
    /// without a project, or a project that picks none), kept only when it is installed. The session's config then
    /// names it, so a resumed session gets the same one even after the project picks another.
    pub fn settle(&self, config: &mut leeway_core::Config, workbench: Option<&str>) {
        let installed = self.installed_names();
        config.workbenches = Some(
            workbench
                .map(str::trim)
                .filter(|n| installed.iter().any(|i| i == n))
                .map(str::to_string)
                .into_iter()
                .collect(),
        );
    }

    /// Install the built-in workbench `name`. An installed one is replaced only when `replace` is set.
    pub fn install(&self, name: &str, replace: bool) -> anyhow::Result<Installed> {
        let w = self.builtin(name).ok_or_else(|| anyhow::anyhow!("no workbench named {name} ships with Leeway"))?;
        let dir = root().join(name);
        if dir.exists() && !replace {
            anyhow::bail!("a workbench called {name} is already installed");
        }
        write_builtin(w.as_ref(), &dir)?;
        Ok(Installed::new(w.clone(), dir, true))
    }

    /// Install the folder workbench in `src` (copied into [`root`] under its name). An installed one of the same
    /// name is replaced only when `replace` is set.
    pub fn install_folder(&self, src: &Path, replace: bool) -> anyhow::Result<Installed> {
        let w = FolderWorkbench::load(src)?;
        let name = w.plugin.name.clone();
        if !valid_name(&name) {
            anyhow::bail!("{name:?} is not a workbench name (letters, digits, _ or -)");
        }
        if self.builtin(&name).is_some() || self.is_retired(&name) {
            anyhow::bail!("{name} is the name of a workbench that ships with Leeway; give yours another name");
        }
        let dest = root().join(&name);
        let src_real = src.canonicalize()?;
        if dest.exists() {
            if dest.canonicalize()? == src_real {
                return Ok(Installed::new(Arc::new(w), dest, false));
            }
            if !replace {
                anyhow::bail!("a workbench called {name} is already installed");
            }
        }
        let tmp = staging(&name)?;
        copy_dir(&src_real, &tmp)?;
        swap_in(&tmp, &dest)?;
        Ok(Installed::new(Arc::new(FolderWorkbench::load(&dest)?), dest, false))
    }

    /// Remove the installed workbench `name`: its folder in [`root`]. Sessions that used it keep working without it.
    pub fn uninstall(&self, name: &str) -> anyhow::Result<()> {
        if !valid_name(name) {
            anyhow::bail!("{name:?} is not a workbench name");
        }
        let missing = || anyhow::anyhow!("no workbench called {name} is installed");
        let base = root().canonicalize().map_err(|_| missing())?;
        let mut dir = base.join(name);
        if !dir.is_dir() || self.load(&dir).is_none() {
            // A folder whose plugin.json gives another name.
            dir = self
                .installed()
                .into_iter()
                .filter_map(Result::ok)
                .find(|w| w.name() == name)
                .map(|w| w.dir.clone())
                .ok_or_else(missing)?;
        }
        let real = dir.canonicalize()?;
        if real.parent() != Some(base.as_path()) {
            anyhow::bail!("{} is not inside {}", real.display(), base.display());
        }
        std::fs::remove_dir_all(&real)?;
        Ok(())
    }

    /// Settings' list: what is installed, then the built-in ones that are not.
    pub fn list(&self) -> List {
        let mut rows = vec![];
        let mut errors = vec![];
        for w in self.installed() {
            match w {
                Ok(w) => rows.push(Row { info: w.info(), installed: true, bundled: w.builtin, update: false }),
                Err(e) => errors.push(e),
            }
        }
        for b in &self.builtins {
            let info = info_of(b.as_ref());
            if !rows.iter().any(|r| r.info.name == info.name) {
                rows.push(Row { info, installed: false, bundled: true, update: false });
            }
        }
        List { dir: root().display().to_string(), workbenches: rows, errors }
    }
}

/// Bring a built-in workbench's folder up to date: write its files again when its marker names another version
/// (or is missing, as in a folder from before workbenches were built in).
fn sync(w: &Arc<dyn Workbench>, dir: &Path) -> anyhow::Result<()> {
    let version = w.about().version.unwrap_or_default();
    let marker: Value =
        std::fs::read(dir.join(MARKER)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    if marker.get("version").and_then(Value::as_str) == Some(version.as_str()) {
        return Ok(());
    }
    write_builtin(w.as_ref(), dir)
}

/// Write a built-in workbench's folder: its files and the marker, in place of whatever was there.
fn write_builtin(w: &dyn Workbench, dir: &Path) -> anyhow::Result<()> {
    let a = w.about();
    let tmp = staging(&a.name)?;
    for (rel, data) in w.files() {
        let rel_path = Path::new(rel);
        if rel_path.is_absolute()
            || rel_path.components().any(|c| !matches!(c, std::path::Component::Normal(_)))
            || rel == MARKER
        {
            anyhow::bail!("{rel}: not a file the {} workbench may write", a.name);
        }
        let f = tmp.join(rel_path);
        std::fs::create_dir_all(f.parent().unwrap_or(&tmp))?;
        std::fs::write(&f, data)?;
    }
    let marker = json!({"name": a.name, "version": a.version, "note": "Leeway writes this folder; it is written again when the workbench updates."});
    std::fs::write(tmp.join(MARKER), serde_json::to_string_pretty(&marker)? + "\n")?;
    swap_in(&tmp, dir)
}

/// A new, empty folder in [`root`] to build an install in before it is moved into place.
fn staging(name: &str) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(root())?;
    let tmp = root().join(format!(".{name}.{}.tmp", std::process::id()));
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp)?;
    }
    std::fs::create_dir_all(&tmp)?;
    Ok(tmp)
}

/// Put the folder `tmp` where `dest` is, removing what was there.
fn swap_in(tmp: &Path, dest: &Path) -> anyhow::Result<()> {
    if dest.exists() {
        std::fs::remove_dir_all(dest)?;
    }
    std::fs::rename(tmp, dest)?;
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
