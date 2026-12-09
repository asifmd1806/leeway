//! The workbenches that ship with Leeway, carried in the binary so Settings can install them with no download:
//! the folders under `workbenches/` in the repository. Installing one writes its files into
//! `~/.leeway/workbenches/NAME/` (see [`leeway_core::workbench`]).

use leeway_core::manifest::DirPlugin;
use leeway_core::workbench::{self, Info, Workbench};
use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;

/// A workbench carried in the binary.
pub struct Bundled {
    pub name: &'static str,
    /// `(path inside the folder, contents)`.
    pub files: &'static [(&'static str, &'static [u8])],
}

macro_rules! bundled {
    ($name:literal: $($file:literal),* $(,)?) => {
        Bundled {
            name: $name,
            files: &[$(($file, include_bytes!(concat!("../../../workbenches/", $name, "/", $file)) as &[u8])),*],
        }
    };
}

/// Every workbench that ships with Leeway. A test checks these lists against the folders.
pub const BUNDLED: &[Bundled] = &[
    bundled!("dev":
        "plugin.json",
        "INSTRUCTIONS.md",
        "tools/dev.py",
        "skills/review-changes/SKILL.md",
        "skills/fix-failing-tests/SKILL.md",
    ),
    bundled!("protein":
        "plugin.json",
        "INSTRUCTIONS.md",
        "tools/protein.py",
        "skills/assess-structure/SKILL.md",
    ),
];

pub fn bundled(name: &str) -> Option<&'static Bundled> {
    BUNDLED.iter().find(|b| b.name == name)
}

impl Bundled {
    /// What it offers, read from its `plugin.json` without installing it.
    pub fn info(&self) -> anyhow::Result<Info> {
        let raw = self.files.iter().find(|(f, _)| *f == "plugin.json").map(|(_, d)| *d).unwrap_or_default();
        let manifest: Value = serde_json::from_slice(raw)?;
        let plugin = DirPlugin {
            name: manifest.get("name").and_then(Value::as_str).unwrap_or(self.name).to_string(),
            description: manifest.get("description").and_then(Value::as_str).unwrap_or("").to_string(),
            dir: PathBuf::from(self.name),
            manifest,
        };
        let w = Workbench::from_plugin(plugin)?.ok_or_else(|| anyhow::anyhow!("{} is not a workbench", self.name))?;
        let mut info = w.info();
        info.dir = String::new();
        info.instructions = None;
        info.skills = self
            .files
            .iter()
            .filter_map(|(f, _)| f.strip_prefix("skills/")?.strip_suffix("/SKILL.md").map(str::to_string))
            .collect();
        Ok(info)
    }

    pub fn install(&self, replace: bool) -> anyhow::Result<Workbench> {
        workbench::install_files(self.name, self.files, replace)
    }
}

/// A workbench as Settings lists it.
#[derive(Clone, Debug, Serialize)]
pub struct Row {
    #[serde(flatten)]
    pub info: Info,
    pub installed: bool,
    /// It ships with Leeway (and can be installed again after it is removed).
    pub bundled: bool,
    /// The installed copy's version differs from the one that ships with this Leeway.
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

pub fn list() -> List {
    let mut rows = vec![];
    let mut errors = vec![];
    for w in workbench::installed() {
        match w {
            Ok(w) => {
                let shipped = bundled(w.name()).and_then(|b| b.info().ok());
                let update = shipped.as_ref().is_some_and(|s| s.version != w.version);
                rows.push(Row { info: w.info(), installed: true, bundled: shipped.is_some(), update });
            }
            Err(e) => errors.push(e),
        }
    }
    for b in BUNDLED {
        if rows.iter().any(|r| r.info.name == b.name) {
            continue;
        }
        match b.info() {
            Ok(info) => rows.push(Row { info, installed: false, bundled: true, update: false }),
            Err(e) => errors.push(format!("{}: {e}", b.name)),
        }
    }
    List { dir: workbench::root().display().to_string(), workbenches: rows, errors }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    fn files_in(dir: &Path, base: &Path, out: &mut BTreeSet<String>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            if name == "__pycache__" || name.starts_with('.') {
                continue;
            }
            if p.is_dir() {
                files_in(&p, base, out);
            } else {
                out.insert(p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }

    #[test]
    fn every_file_of_every_folder_ships() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../workbenches");
        let mut folders = BTreeSet::new();
        for e in std::fs::read_dir(&root).unwrap() {
            let p = e.unwrap().path();
            if p.join("plugin.json").is_file() {
                folders.insert(p.file_name().unwrap().to_string_lossy().to_string());
            }
        }
        let names: BTreeSet<String> = BUNDLED.iter().map(|b| b.name.to_string()).collect();
        assert_eq!(names, folders, "list every folder under workbenches/ in BUNDLED");
        for b in BUNDLED {
            let mut want = BTreeSet::new();
            files_in(&root.join(b.name), &root.join(b.name), &mut want);
            let have: BTreeSet<String> = b.files.iter().map(|(f, _)| f.to_string()).collect();
            assert_eq!(have, want, "the files of {} in BUNDLED", b.name);
            let info = b.info().unwrap();
            assert!(!info.panels.is_empty() && !info.starters.is_empty() && !info.tools.is_empty(), "{}", b.name);
            assert!(!info.skills.is_empty());
        }
    }
}
