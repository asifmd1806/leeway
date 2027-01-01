//! Creation-time inventory scoped to the chosen local working folder, not whichever session happens to be open.
use super::*;
use leeway_core::skills::{DirSkillSource, SkillSource};
use leeway_market::Store;
use std::collections::BTreeSet;

impl Backend {
    /// Read directory skills and installed marketplace plugins on the chosen machine. Never probes a
    /// provider or opens tools; never returns this machine's data in place of a remote inventory.
    pub fn space_creation_resources(&self, workdir: Folder) -> Res<Value> {
        let workdir = workdir.checked().map_err(err)?;
        let dir = workdir.local_path().ok_or("Resource inventory is not available on that computer yet")?;
        let settings = DesktopSettings::load(&home());
        let home_layer = Config::read_layer(&home().join("config.json")).map_err(err)?;
        let config = Config::layered(&[home_layer, settings.layer()]).map_err(err)?;
        let skills: Vec<_> = DirSkillSource::standard(dir, config.load_project_files)
            .skills(dir)
            .into_iter()
            .map(|k| {
                let (kind, from) = skill_origin(&k.path, &home(), dir);
                json!({
                    "name": k.name, "description": k.description, "kind": kind,
                    "from": from, "model_invocation": k.model_invocation,
                })
            })
            .collect();
        let mut defaults = config.plugins;
        defaults.extend(settings.plugins);
        defaults.sort();
        defaults.dedup();
        let plugins: Vec<_> = Store::default()
            .installed()
            .map_err(err)?
            .into_iter()
            .map(|r| {
                json!({
                    "id": r.id, "name": r.name, "marketplace": r.marketplace,
                    "enabled": r.enabled, "project_only": r.project_only,
                    "has_hooks": r.has_hooks, "hooks_allowed": r.hooks_allowed,
                    "error": r.error,
                })
            })
            .collect();
        Ok(json!({"skills": skills, "plugins": plugins, "configured_plugins": defaults}))
    }

    /// Select only an already installed, enabled, valid project-scoped plugin explicitly for this local
    /// Space. Global defaults are not modified, disabled plugins stay disabled, nothing is installed.
    /// The project and its selections are persisted as one update, using the usual Project ID.
    pub fn create_space_with_resources(&self, draft: Draft, plugins: Vec<String>) -> Res<ProjectRow> {
        if !draft.kind.is_project() {
            return Err("Spaces must be human-owned projects".into());
        }
        if draft.workdir.as_ref().is_none_or(|w| !w.is_local()) {
            return Err("Resource selection is not available on that computer yet".into());
        }
        let selected: BTreeSet<_> = plugins.into_iter().collect();
        if !selected.is_empty() {
            let installed = Store::default().installed().map_err(err)?;
            for id in &selected {
                if !installed.iter().any(|r| r.id == *id && r.enabled && r.project_only && r.error.is_none()) {
                    return Err(format!("Plugin {id:?} is not an enabled, installed Space-scoped resource"));
                }
            }
        }
        if let Some(name) = draft.workbench.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            catalog().find(name).ok_or_else(|| format!("Workbench {name:?} is not installed"))?.map_err(err)?;
        }
        let p = self.with_projects(|store| {
            let mut p = store.create(draft)?;
            for id in selected {
                p = store.set_plugin(&p.id, &id, true)?;
            }
            Ok(p)
        })?;
        self.hosts.sync(&self.host_targets());
        self.row(p)
    }
}
