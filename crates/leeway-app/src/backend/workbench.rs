//! Workbenches: installing and removing them, the plugin market, and a session's workbenches and their panels.

use super::*;

impl Backend {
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
    /// folder). `action` is one of `list` (every marketplace, with every plugin each offers), `add_marketplace
    /// {source}`, `remove_marketplace {name}`, `update_marketplace {name}`, `browse {name}`, `preview {name,
    /// marketplace}`, `install {spec, project?}`, `remove_from_project {id, project}`, `uninstall {id}`, `update
    /// {id}`, `set_enabled {id, enabled}` and `allow_hooks {id, allowed}`. With `project`, an install is for that
    /// project only. A plugin's hooks run from the start; `allow_hooks` with `allowed: false` (Stop hooks in Settings)
    /// turns them off. New sessions get the changes; open ones keep what they started with.
    pub fn plugin_market(&self, action: &str, args: Value) -> Res<Value> {
        let store = leeway_market::Store::default();
        let s = |k: &str| -> Res<String> {
            args.get(k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
                .ok_or_else(|| format!("{action} needs {k}"))
        };
        let b = |k: &str| args.get(k).and_then(Value::as_bool);
        let cwd = dirs_home();
        let e = |e: anyhow::Error| format!("{e:#}");
        let to = |v: Result<Value, serde_json::Error>| v.map_err(err);
        let project =
            args.get("project").and_then(Value::as_str).map(str::trim).filter(|p| !p.is_empty()).map(str::to_string);
        let space =
            args.get("space").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        if project.is_some() && space.is_some() {
            return Err("choose exactly one plugin scope".into());
        }
        if let Some(id) = &space {
            let owner = self.load_space(id)?;
            if !owner.workdir.is_local() {
                return Err("Space resources are on another computer".into());
            }
        }
        match action {
            "list" => {
                let mut marketplaces = store.marketplaces().map_err(e)?;
                // Every plugin of every marketplace, for one list to search. One that can't be read says why.
                let mut available = vec![];
                for m in marketplaces.iter_mut().filter(|m| m.error.is_none()) {
                    match store.browse(&m.name) {
                        Ok(rows) => available.extend(rows),
                        Err(err) => m.error = Some(format!("{err:#}")),
                    }
                }
                to(Ok(json!({
                    "marketplaces": marketplaces,
                    "installed": store.installed().map_err(e)?,
                    "available": available,
                })))
            }
            "preview" => to(serde_json::to_value(store.preview(&s("name")?, &s("marketplace")?).map_err(e)?)),
            "add_marketplace" => to(serde_json::to_value(store.add_marketplace(&s("source")?, &cwd).map_err(e)?)),
            "remove_marketplace" => to(Ok(json!({"kept": store.remove_marketplace(&s("name")?).map_err(e)?}))),
            "update_marketplace" => to(serde_json::to_value(store.update_marketplace(&s("name")?).map_err(e)?)),
            "browse" => to(serde_json::to_value(store.browse(&s("name")?).map_err(e)?)),
            "install" if space.is_some() => {
                let sid = space.as_deref().unwrap_or_default();
                let _claim = self.space_resource_change(sid)?;
                let r = store.install_scoped(&s("spec")?, &cwd, true).map_err(e)?;
                self.with_spaces(|all| all.set_plugin(sid, &r.id, true))?;
                to(serde_json::to_value(r))
            }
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
                let space_used = leeway_core::space::Spaces::load(&leeway_core::space::default_path())
                    .map_err(err)?
                    .plugin_used(&id, None);
                let removed = rec.is_some_and(|r| r.project_only) && !used && !space_used;
                if removed {
                    store.uninstall(&id).map_err(e)?;
                }
                to(Ok(json!({"id": id, "uninstalled": removed})))
            }
            "remove_from_space" => {
                let sid = space.ok_or("remove_from_space needs space")?;
                let id = s("id")?;
                let _claim = self.space_resource_change(&sid)?;
                self.with_spaces(|all| all.set_plugin(&sid, &id, false).map(|_| ()))?;
                // Detach only: the installed plugin may be selected elsewhere, or selected later.
                to(Ok(json!({"id": id, "uninstalled": false})))
            }
            "uninstall" => {
                let requested = s("id")?;
                let _claims = self.claim_plugin_spaces(&requested)?;
                let id = store.uninstall(&requested).map_err(e)?;
                // Projects that listed it go on without it.
                let _ = self.with_projects(|p| {
                    let ids: Vec<String> =
                        p.projects.iter().filter(|x| x.plugins.contains(&id)).map(|x| x.id.clone()).collect();
                    for pid in ids {
                        p.set_plugin(&pid, &id, false)?;
                    }
                    Ok(())
                });
                self.with_spaces(|all| {
                    let ids: Vec<_> =
                        all.spaces.iter().filter(|x| x.plugins.contains(&id)).map(|s| s.id.clone()).collect();
                    for sid in ids {
                        all.set_plugin(&sid, &id, false)?;
                    }
                    Ok(())
                })?;
                to(Ok(json!({"removed": id})))
            }
            "update" => {
                let id = s("id")?;
                let _claims = self.claim_plugin_spaces(&id)?;
                let changed = store.update(&id, &cwd).map_err(e)?;
                self.bump_plugin_spaces(&id)?;
                to(serde_json::to_value(changed))
            },
            "set_enabled" => {
                let on = b("enabled").ok_or("set_enabled needs enabled")?;
                let id = s("id")?;
                let _claims = self.claim_plugin_spaces(&id)?;
                let changed = store.set_enabled(&id, on).map_err(e)?;
                self.bump_plugin_spaces(&id)?;
                to(Ok(json!({"id": changed.id()})))
            }
            "allow_hooks" => {
                let on = b("allowed").ok_or("allow_hooks needs allowed")?;
                let id = s("id")?;
                let _claims = self.claim_plugin_spaces(&id)?;
                let changed = store.allow_hooks(&id, on).map_err(e)?;
                self.bump_plugin_spaces(&id)?;
                to(Ok(json!({"id": changed.id()})))
            }
            other => Err(format!("unknown plugin action {other}")),
        }
    }

    fn claim_plugin_spaces(&self, plugin: &str) -> Res<Vec<std::fs::File>> {
        let spaces = leeway_core::space::Spaces::load(&leeway_core::space::default_path()).map_err(err)?;
        spaces.spaces.iter().filter(|s| s.workdir.is_local() && s.plugins.iter().any(|p| p == plugin))
            .map(|s| self.space_resource_change(&s.id)).collect()
    }

    fn bump_plugin_spaces(&self, plugin: &str) -> Res<()> {
        self.with_spaces(|all| {
            for space in &mut all.spaces {
                if space.plugins.iter().any(|p| p == plugin) {
                    space.resource_version = space.resource_version.saturating_add(1);
                }
            }
            Ok(())
        })
    }

    /// Remove an installed workbench. Sessions that used it carry on without it.
    pub fn uninstall_workbench(&self, name: &str) -> Res<()> {
        catalog().uninstall(name.trim()).map_err(|e| format!("{e:#}"))
    }

    /// The open session's workbenches, with their panels and starters, for the right side of the window.
    pub fn session_workbench_list(&self) -> Res<Vec<WorkbenchInfo>> {
        let open = self.pool.open();
        let open = open.as_ref().ok_or("no session is open")?;
        Ok(open.workbenches.iter().filter_map(|n| catalog().find(n)?.ok()).map(|w| w.info()).collect())
    }

    /// Run one of an open session's workbench panels and return what it prints (JSON for one of the built-in views).
    pub fn workbench_panel(&self, name: &str, panel: &str) -> Res<Value> {
        let (workdir, session) = {
            let open = self.pool.open();
            let open = open.as_ref().ok_or("no session is open")?;
            if !open.workbenches.iter().any(|n| n == name) {
                return Err(format!("this session does not use the {name} workbench"));
            }
            let id = open.shared.session_id.lock().map_err(err)?.clone();
            (open.workdir(), id.map(|id| Session::root().join(id)))
        };
        let w = catalog()
            .find(name)
            .ok_or_else(|| format!("the {name} workbench is not installed"))?
            .map_err(|e| format!("{e:#}"))?;
        w.run_panel(panel, &workdir, session.as_deref())
    }
}
