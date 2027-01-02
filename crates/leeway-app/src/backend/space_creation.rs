//! Explicit resource inventory and attachment for the Space's chosen local folder.
use super::*;
use leeway_core::skills::{space_catalog, SpaceSkillRef};
use leeway_market::Store;
use std::collections::BTreeSet;

fn inventory(dir: &Path) -> Res<Value> {
    let skills: Vec<_> = space_catalog(&home(), dir)
        .into_iter()
        .map(|(reference, k)| {
            json!({
                "name": k.name, "description": k.description, "kind": reference.origin,
                "from": "", "model_invocation": k.model_invocation, "selection": reference,
            })
        })
        .collect();
    let plugins: Vec<_> = Store::default()
        .installed()
        .map_err(err)?
        .into_iter()
        .map(|r| {
            json!({
                "id": r.id, "name": r.name, "marketplace": r.marketplace,
                "enabled": r.enabled, "project_only": r.project_only,
                "has_hooks": r.has_hooks, "hooks_allowed": r.hooks_allowed, "error": r.error,
            })
        })
        .collect();
    Ok(json!({"skills": skills, "plugins": plugins, "configured_plugins": []}))
}

/// New attachments must resolve to the selected host and folder's actual catalog. Previously attached
/// but now unavailable entries may be retained or removed; never replace them with another source.
fn validate(
    dir: &Path,
    skills: &[SpaceSkillRef],
    plugins: &[String],
    previous: Option<&leeway_core::space::Space>,
) -> Res<()> {
    let discovered: BTreeSet<_> = space_catalog(&home(), dir).into_iter().map(|(reference, _)| reference).collect();
    for reference in skills {
        if !discovered.contains(reference) && !previous.is_some_and(|s| s.skills.contains(reference)) {
            return Err(format!("Skill {:?} is not available in the selected folder or machine", reference.name));
        }
    }
    if !plugins.is_empty() {
        let installed = Store::default().installed().map_err(err)?;
        for id in plugins {
            if !installed.iter().any(|r| r.id == *id && r.enabled && r.error.is_none())
                && !previous.is_some_and(|s| s.plugins.contains(id))
            {
                return Err(format!("Plugin {id:?} is not an enabled, installed resource"));
            }
        }
    }
    Ok(())
}

impl Backend {
    pub fn space_creation_resources(&self, workdir: Folder) -> Res<Value> {
        let workdir = workdir.checked().map_err(err)?;
        let dir = workdir.local_path().ok_or("Resource inventory is not available on that computer yet")?;
        inventory(dir)
    }

    pub fn space_resource_inventory(&self, id: &str) -> Res<Value> {
        let space = self.load_space(id)?;
        let dir = space.workdir.local_path().ok_or("Resource inventory is not available on that computer yet")?;
        let mut result = inventory(dir)?;
        result["selected_skills"] = json!(space.skills);
        result["selected_plugins"] = json!(space.plugins);
        // Do not expose MCP credentials or environment secrets in a selection inventory.
        result["selected_mcp_servers"] =
            json!(space.mcp_servers.keys().map(|name| (name.clone(), Value::Null)).collect::<serde_json::Map<_, _>>());
        Ok(result)
    }

    pub fn create_space_with_resources(
        &self,
        draft: leeway_core::space::Draft,
        plugins: Vec<String>,
        skills: Vec<SpaceSkillRef>,
    ) -> Res<SpaceRow> {
        let folder = draft.workdir.as_ref().ok_or("choose the working folder")?.clone().checked().map_err(err)?;
        let dir = folder.local_path().ok_or("Resource selection is not available on that computer yet")?;
        validate(dir, &skills, &plugins, None)?;
        if let Some(name) = draft.workbench.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            catalog().find(name).ok_or_else(|| format!("Workbench {name:?} is not installed"))?.map_err(err)?;
        }
        let p = self.with_spaces(|store| {
            let p = store.create(draft)?;
            store.set_resources(&p.id, skills, plugins)
        })?;
        self.space_row(p)
    }

    pub fn update_space_resources(&self, id: &str, skills: Vec<SpaceSkillRef>, plugins: Vec<String>) -> Res<SpaceRow> {
        let _claim = self.space_resource_change(id)?;
        let space = self.load_space(id)?;
        let dir = space.workdir.local_path().ok_or("Resource selection is not available on that computer yet")?;
        validate(dir, &skills, &plugins, Some(&space))?;
        let updated = self.with_spaces(|store| store.set_resources(id, skills, plugins))?;
        self.space_row(updated)
    }

    /// A policy update cannot race a live turn, approval, voice conversation or schedule run.
    pub(super) fn space_resource_change(&self, id: &str) -> Res<std::fs::File> {
        let claim = worker::space_claim(id, true).map_err(err)?;
        if self.pool.space_has_voice(id) {
            return Err("End the Space's active voice conversation before changing its resources.".into());
        }
        if Session::list(&Session::root()).into_iter().any(|(session, meta)| {
            meta.space.as_deref() == Some(id) && (session.is_running() || session.waiting().is_some())
        }) {
            return Err(
                "Finish or stop this Space's active conversations and approvals before changing its resources.".into(),
            );
        }
        Ok(claim)
    }
}
