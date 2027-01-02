//! A human-owned, machine-bound workspace. Spaces have their own identities, storage and
//! session ownership; they are not Projects or Bots and never import old project records.

use crate::project::{checked_network, checked_workbench, present, Folder, Projects};
use crate::util::now;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Space {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub workdir: Folder,
    #[serde(default)]
    pub sources: Vec<Folder>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    pub workbench: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub mcp_servers: Map<String, Value>,
    #[serde(default)]
    pub plugins: Vec<String>,
    #[serde(default)]
    pub skills: Vec<crate::skills::SpaceSkillRef>,
    #[serde(default)]
    pub resource_version: u64,
    pub network: Option<leeway_sandbox::Network>,
    #[serde(default)]
    pub media: Map<String, Value>,
    #[serde(default)]
    pub generation: bool,
    pub created: f64,
    pub updated: f64,
}

impl Space {
    /// Apply the live local Space context. Only an actual Space can grant this scoped identity.
    /// These runtime fields are shared with existing project/bot machinery, but ownership is distinct.
    pub fn apply(&self, config: &mut crate::Config) -> anyhow::Result<()> {
        let memory = self.memory_dir().ok_or_else(|| anyhow::anyhow!("invalid Space identity"))?;
        anyhow::ensure!(self.workdir.is_local(), "the Space is on another computer");
        // Do not inherit optional resources from home/session config. The user's
        // provider, sandbox, approvals and repository instructions remain intact.
        config.plugins.clear();
        config.mcp_servers.clear();
        config.hooks = None;
        config.workbenches = Some(self.workbench.iter().cloned().collect());
        config.space_skills = self.skills.clone();
        config.space_skill_root = self.workdir.local_path().map(Path::to_path_buf);
        config.space_resource_version = self.resource_version;
        config.project_mcp_servers = self.mcp_servers.clone();
        config.project_plugins = self.plugins.clone();
        config.project = None;
        config.space = Some(self.id.clone());
        config.project_network = self.network.clone();
        config.memory_dir = Some(memory);
        config.bot = None;
        Ok(())
    }

    pub fn valid_id(id: &str) -> bool {
        id.starts_with("space-")
            && id.len() > 6
            && id.len() <= 56
            && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    }

    pub fn data_dir_at(&self, home: &Path) -> Option<PathBuf> {
        if !Self::valid_id(&self.id) { return None; }
        let root = home.join("spaces");
        let path = root.join(&self.id);
        // Existing per-Space resources must be directories, not symlinks into a
        // Bot, another Space or another data root. Missing paths can be created later.
        for p in [&root, &path] {
            match std::fs::symlink_metadata(p) {
                Ok(m) if m.is_dir() => {},
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
                _ => return None,
            }
        }
        Some(path)
    }

    pub fn data_dir(&self) -> Option<PathBuf> {
        self.data_dir_at(&crate::config::home())
    }

    pub fn memory_dir(&self) -> Option<PathBuf> {
        let path = self.data_dir()?.join("memory");
        match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() => Some(path),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(path),
            _ => None,
        }
    }

    pub fn primary_session_id(&self) -> Option<String> {
        (self.workdir.is_local() && Self::valid_id(&self.id)).then(|| format!("primary-{}", self.id))
    }

    pub fn source_dirs(&self) -> Vec<PathBuf> {
        self.sources.iter().filter_map(|f| f.local_path().map(Path::to_path_buf)).collect()
    }

    pub fn makes_media(&self) -> bool {
        self.generation || self.workbench.as_deref() == Some("studio")
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub workdir: Option<Folder>,
    #[serde(default)]
    pub sources: Vec<Folder>,
    pub workbench: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub name: Option<String>,
    pub description: Option<String>,
    pub workdir: Option<Folder>,
    pub sources: Option<Vec<Folder>>,
    pub pinned: Option<bool>,
    pub archived: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    pub workbench: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub model: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub network: Option<Option<leeway_sandbox::Network>>,
}

/// No migration or fallback to projects.json. Bot and standalone session preferences are
/// still stored independently by their existing implementation.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spaces {
    #[serde(default)]
    pub spaces: Vec<Space>,
    #[serde(default)]
    archived_sessions: BTreeSet<String>,
    #[serde(default)]
    pinned_sessions: BTreeSet<String>,
    #[serde(default)]
    session_views: BTreeMap<String, String>,
}

pub fn default_path() -> PathBuf {
    crate::config::home().join("spaces.json")
}

/// Cross-process ownership/resource change claim. Shared by CLI, desktop workers and schedule execution.
pub fn claim(id: &str, exclusive: bool) -> anyhow::Result<std::fs::File> {
    claim_at(&crate::config::home(), id, exclusive)
}

pub fn claim_at(home: &std::path::Path, id: &str, removing: bool) -> anyhow::Result<std::fs::File> {
    anyhow::ensure!(Space::valid_id(id), "invalid Space owner");
    let exists = || -> anyhow::Result<()> {
        let store = Spaces::load(&home.join("spaces.json"))?;
        anyhow::ensure!(store.get(id).is_some_and(|s| s.workdir.is_local()), "the Space no longer exists or is on another computer");
        Ok(())
    };
    exists()?;
    let dir = home.join(".space-execution");
    std::fs::create_dir_all(&dir)?;
    anyhow::ensure!(std::fs::symlink_metadata(&dir)?.is_dir(), "invalid Space execution directory");
    let path = dir.join(format!("{id}.lock"));
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        anyhow::ensure!(meta.is_file(), "invalid Space execution lock");
    }
    let lock = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)?;
    if removing {
        lock.try_lock().map_err(|_| anyhow::anyhow!("Finish or stop this Space's active conversations before changing or removing it."))?;
    } else {
        lock.try_lock_shared().map_err(|_| anyhow::anyhow!("The Space is being changed or removed; try again."))?;
    }
    exists()?;
    Ok(lock)
}

impl Spaces {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        Self::check_store_path(path)?;
        let store: Self = crate::json_store::load(path, crate::json_store::EmptyFile::Reject)?;
        let mut ids = std::collections::BTreeSet::new();
        for s in &store.spaces {
            anyhow::ensure!(Space::valid_id(&s.id) && ids.insert(&s.id), "invalid or duplicate Space identity");
        }
        Ok(store)
    }

    fn check_store_path(path: &Path) -> anyhow::Result<()> {
        match std::fs::symlink_metadata(path) {
            Ok(m) => anyhow::ensure!(m.is_file(), "Space store is not an ordinary file"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        Self::check_store_path(path)?;
        crate::json_store::save(path, self)
    }

    pub fn get(&self, id: &str) -> Option<&Space> {
        self.spaces.iter().find(|s| s.id == id)
    }

    pub fn find(&self, id_or_name: &str) -> anyhow::Result<&Space> {
        self.get(id_or_name.trim())
            .or_else(|| self.spaces.iter().find(|s| s.name.eq_ignore_ascii_case(id_or_name.trim())))
            .ok_or_else(|| anyhow::anyhow!("no Space {id_or_name:?}"))
    }

    fn index(&self, id: &str) -> anyhow::Result<usize> {
        self.spaces.iter().position(|s| s.id == id).ok_or_else(|| anyhow::anyhow!("no Space {id:?}"))
    }

    fn checked_name(&self, name: &str, except: Option<&str>) -> anyhow::Result<String> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        anyhow::ensure!(
            !name.is_empty() && name.chars().count() <= 100,
            "give the Space a name of at most 100 characters"
        );
        anyhow::ensure!(
            !self.spaces.iter().any(|s| Some(s.id.as_str()) != except && s.name.eq_ignore_ascii_case(&name)),
            "there is already a Space called {name:?}"
        );
        Ok(name)
    }

    pub fn at_folder(&self, folder: &Folder) -> Option<&Space> {
        self.spaces.iter().find(|s| !s.archived && s.workdir.same_place(folder))
    }

    pub fn create(&mut self, draft: Draft) -> anyhow::Result<Space> {
        let name = self.checked_name(&draft.name, None)?;
        let workdir = draft.workdir.ok_or_else(|| anyhow::anyhow!("choose the working folder"))?.checked()?;
        anyhow::ensure!(self.at_folder(&workdir).is_none(), "the working folder already has a Space");
        let sources = Projects::checked_sources(&draft.sources)?;
        Projects::same_machine(&workdir, &sources)?;
        let t = now();
        let s = Space {
            id: format!("space-{}", crate::util::new_session_id()),
            name,
            description: draft.description.trim().to_string(),
            workdir,
            sources,
            pinned: false,
            archived: false,
            workbench: checked_workbench(draft.workbench),
            model: None,
            mcp_servers: Map::new(),
            plugins: Vec::new(),
            skills: Vec::new(),
            resource_version: 0,
            network: None,
            media: Map::new(),
            generation: false,
            created: t,
            updated: t,
        };
        self.spaces.push(s.clone());
        Ok(s)
    }

    pub fn update(&mut self, id: &str, edit: Edit) -> anyhow::Result<Space> {
        let i = self.index(id)?;
        let mut s = self.spaces[i].clone();
        if let Some(n) = edit.name {
            s.name = self.checked_name(&n, Some(id))?;
        }
        if let Some(d) = edit.description {
            s.description = d.trim().into();
        }
        if let Some(w) = edit.workdir {
            let w = w.checked()?;
            anyhow::ensure!(w.machine() == s.workdir.machine(), "a Space's machine cannot be changed");
            anyhow::ensure!(
                !self.spaces.iter().any(|x| x.id != id && !x.archived && x.workdir.same_place(&w)),
                "the working folder already has a Space"
            );
            anyhow::ensure!(s.workdir.same_place(&w), "a Space's working folder cannot be changed");
            s.workdir = w;
        }
        if let Some(src) = edit.sources {
            s.sources = Projects::checked_sources(&src)?;
        }
        Projects::same_machine(&s.workdir, &s.sources)?;
        if let Some(w) = edit.workbench {
            anyhow::ensure!(checked_workbench(w) == s.workbench, "a Space's workbench cannot be changed");
        }
        if let Some(model) = edit.model {
            s.model = model.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
            if let Some(m) = &s.model {
                anyhow::ensure!(
                    m.split_once('/').is_some_and(|(p, n)| !p.trim().is_empty() && !n.trim().is_empty()),
                    "{m:?} is not provider/model"
                );
            }
        }
        if let Some(network) = edit.network {
            s.network = network.map(checked_network).transpose()?;
        }
        if let Some(v) = edit.pinned {
            s.pinned = v;
        }
        if let Some(v) = edit.archived {
            s.archived = v;
        }
        s.updated = now();
        self.spaces[i] = s.clone();
        Ok(s)
    }

    pub fn remove(&mut self, id: &str) -> anyhow::Result<Space> {
        let i = self.index(id)?;
        Ok(self.spaces.remove(i))
    }

    pub fn is_primary(&self, session: &str) -> bool {
        self.spaces.iter().any(|s| s.primary_session_id().as_deref() == Some(session))
    }

    pub fn is_archived(&self, id: &str) -> bool {
        self.archived_sessions.contains(id)
    }

    pub fn set_archived<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>, archived: bool) -> usize {
        let mut n = 0;
        for id in ids {
            if archived && self.is_primary(id) {
                continue;
            }
            let changed =
                if archived { self.archived_sessions.insert(id.into()) } else { self.archived_sessions.remove(id) };
            n += usize::from(changed);
        }
        n
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        self.pinned_sessions.contains(id)
    }

    pub fn set_pinned(&mut self, id: &str, pinned: bool) -> bool {
        if pinned {
            self.pinned_sessions.insert(id.into())
        } else {
            self.pinned_sessions.remove(id)
        }
    }

    pub fn view_of(&self, id: &str) -> Option<&str> {
        self.session_views.get(id).map(String::as_str)
    }

    pub fn set_view(&mut self, id: &str, view: Option<&str>) -> anyhow::Result<()> {
        match view {
            None => {
                self.session_views.remove(id);
            }
            Some(v @ ("focused" | "normal" | "thinking" | "verbose")) => {
                self.session_views.insert(id.into(), v.into());
            }
            Some(v) => anyhow::bail!("unknown transcript view {v:?}"),
        }
        Ok(())
    }

    pub fn forget_session(&mut self, id: &str) {
        self.archived_sessions.remove(id);
        self.pinned_sessions.remove(id);
        self.session_views.remove(id);
    }

    pub fn set_mcp_server(&mut self, id: &str, name: &str, entry: Value) -> anyhow::Result<Space> {
        let name = name.trim();
        anyhow::ensure!(
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')),
            "invalid MCP server name"
        );
        let has = |k: &str| entry.get(k).and_then(Value::as_str).is_some_and(|v| !v.trim().is_empty());
        anyhow::ensure!(entry.is_object() && (has("command") || has("url")), "an MCP server needs a command or a url");
        let i = self.index(id)?;
        self.spaces[i].mcp_servers.insert(name.into(), entry);
        self.spaces[i].resource_version = self.spaces[i].resource_version.saturating_add(1);
        self.spaces[i].updated = now();
        Ok(self.spaces[i].clone())
    }

    pub fn remove_mcp_server(&mut self, id: &str, name: &str) -> anyhow::Result<Space> {
        let i = self.index(id)?;
        anyhow::ensure!(self.spaces[i].mcp_servers.remove(name.trim()).is_some(), "no such MCP server");
        self.spaces[i].resource_version = self.spaces[i].resource_version.saturating_add(1);
        self.spaces[i].updated = now();
        Ok(self.spaces[i].clone())
    }

    pub fn set_plugin(&mut self, id: &str, plugin: &str, on: bool) -> anyhow::Result<Space> {
        let i = self.index(id)?;
        let plugin = plugin.trim().to_string();
        self.spaces[i].plugins.retain(|p| p != &plugin);
        self.spaces[i].resource_version = self.spaces[i].resource_version.saturating_add(1);
        if on {
            self.spaces[i].plugins.push(plugin);
            self.spaces[i].plugins.sort();
        }
        self.spaces[i].updated = now();
        Ok(self.spaces[i].clone())
    }

    pub fn set_resources(&mut self, id: &str, mut skills: Vec<crate::skills::SpaceSkillRef>, mut plugins: Vec<String>) -> anyhow::Result<Space> {
        let i = self.index(id)?;
        skills.sort();
        skills.dedup();
        anyhow::ensure!(skills.iter().map(|s| &s.name).collect::<BTreeSet<_>>().len() == skills.len(),
            "choose only one source for a skill name");
        plugins.sort();
        plugins.dedup();
        let s = &mut self.spaces[i];
        if s.skills != skills || s.plugins != plugins {
            s.skills = skills;
            s.plugins = plugins;
            s.resource_version = s.resource_version.saturating_add(1);
            s.updated = now();
        }
        Ok(s.clone())
    }

    pub fn plugin_used(&self, plugin: &str, except: Option<&str>) -> bool {
        self.spaces.iter().any(|s| Some(s.id.as_str()) != except && s.plugins.iter().any(|p| p == plugin))
    }

    pub fn set_media(&mut self, id: &str, what: &str, provider: &str, model: &str) -> anyhow::Result<Space> {
        let what = what.trim();
        anyhow::ensure!(
            !what.is_empty() && what.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
            "unsupported media kind"
        );
        let i = self.index(id)?;
        if provider.trim().is_empty() {
            self.spaces[i].media.remove(what);
        } else {
            self.spaces[i].media.insert(what.into(), json!({"provider": provider.trim(), "model": model.trim()}));
        }
        self.spaces[i].updated = now();
        Ok(self.spaces[i].clone())
    }

    pub fn set_generation(&mut self, id: &str, on: bool) -> anyhow::Result<Space> {
        let i = self.index(id)?;
        self.spaces[i].generation = on;
        self.spaces[i].resource_version = self.spaces[i].resource_version.saturating_add(1);
        self.spaces[i].updated = now();
        Ok(self.spaces[i].clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_space_store_does_not_import_or_write_legacy_projects() {
        let tmp = tempfile::tempdir().unwrap();
        let legacy = tmp.path().join("projects.json");
        std::fs::write(&legacy, br#"{"projects":[{"id":"legacy"}]}"#).unwrap();
        let path = tmp.path().join("spaces.json");
        let mut spaces = Spaces::load(&path).unwrap();
        assert!(spaces.spaces.is_empty());
        let work = tmp.path().join("work");
        std::fs::create_dir(&work).unwrap();
        let draft = Draft { name: "Build".into(), workdir: Some(Folder::local(&work)), ..Draft::default() };
        let space = spaces.create(draft.clone()).unwrap();
        assert!(space.id.starts_with("space-"));
        assert_eq!(space.data_dir_at(tmp.path()), Some(tmp.path().join("spaces").join(&space.id)));
        assert_eq!(space.primary_session_id(), Some(format!("primary-{}", space.id)));
        assert!(spaces.create(draft).is_err());
        let primary = space.primary_session_id().unwrap();
        assert_eq!(spaces.set_archived([primary.as_str(), "ordinary"], true), 1);
        assert!(!spaces.is_archived(&primary));
        assert!(spaces.is_archived("ordinary"));
        assert!(spaces.set_pinned("ordinary", true));
        spaces.set_view("ordinary", Some("verbose")).unwrap();
        spaces.save(&path).unwrap();
        let loaded = Spaces::load(&path).unwrap();
        assert_eq!(loaded.get(&space.id), Some(&space));
        assert!(loaded.is_archived("ordinary") && loaded.is_pinned("ordinary"));
        assert_eq!(loaded.view_of("ordinary"), Some("verbose"));
        assert_eq!(std::fs::read(&legacy).unwrap(), br#"{"projects":[{"id":"legacy"}]}"#);
        assert!(spaces.get("legacy").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn space_data_dir_never_adopts_symlinked_legacy_scope() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Spaces::default();
        let s = store.create(Draft { name: "Work".into(), workdir: Some(Folder::local(tmp.path())), ..Draft::default() }).unwrap();
        let old = tmp.path().join("projects/legacy");
        std::fs::create_dir_all(&old).unwrap();
        let root = tmp.path().join("spaces");
        std::fs::create_dir(&root).unwrap();
        symlink(&old, root.join(&s.id)).unwrap();
        assert!(s.data_dir_at(tmp.path()).is_none());
        assert!(std::fs::read_dir(&old).unwrap().next().is_none());
        let old_store = tmp.path().join("projects.json");
        std::fs::write(&old_store, "{}").unwrap();
        let new_store = tmp.path().join("spaces.json");
        symlink(&old_store, &new_store).unwrap();
        assert!(Spaces::load(&new_store).is_err());
        assert!(store.save(&new_store).is_err());
        assert_eq!(std::fs::read(&old_store).unwrap(), b"{}");
    }

    #[test]
    fn invalid_space_identity_cannot_use_bot_or_parent_path() {
        for id in ["p-bot", "../spaces/a", "space-", "space-../../bad"] {
            assert!(!Space::valid_id(id));
        }
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Spaces::default();
        let s = store
            .create(Draft { name: "Read".into(), workdir: Some(Folder::local(tmp.path())), ..Draft::default() })
            .unwrap();
        let changed = store.update(&s.id, Edit { name: Some("New name".into()), ..Edit::default() }).unwrap();
        assert_eq!(changed.primary_session_id(), s.primary_session_id());
        let result = store.update(&s.id, Edit { workbench: Some(Some("other".into())), ..Edit::default() });
        assert!(result.is_err());
        assert_eq!(store.get(&s.id), Some(&changed));
    }
}
