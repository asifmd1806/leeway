//! Projects and the sidebar's sections: `projects.json` and the rows the window shows for it.

use super::*;

impl Backend {
    /// Read `projects.json`, let `f` change it, and write it back if `f` succeeded.
    pub(super) fn with_projects<T>(&self, f: impl FnOnce(&mut Projects) -> anyhow::Result<T>) -> Res<T> {
        let _held = self.projects.lock().map_err(err)?;
        let path = project::default_path();
        let mut store = Projects::load(&path).map_err(err)?;
        let out = f(&mut store).map_err(err)?;
        store.save(&path).map_err(err)?;
        Ok(out)
    }

    pub(super) fn rows(&self, store: &Projects, projects: Vec<Project>) -> Vec<ProjectRow> {
        let sessions = Session::list(&Session::root());
        // The sessions of projects on connected hosts are the hosts' own; asked for once, all hosts at once.
        let on_hosts = if projects.iter().any(|p| !p.workdir.is_local()) {
            self.host_sessions(&SessionQuery {
                workdir: None,
                project: None,
                include_archived: true,
                include_threads: false,
                limit: Some(5000),
            })
        } else {
            Vec::new()
        };
        projects
            .into_iter()
            .map(|p| {
                if let Some(key) = p.workdir.machine() {
                    let offline = self.hosts.relay(&key).is_none();
                    let mine: Vec<_> = on_hosts.iter().filter(|r| r.project.as_ref() == Some(&p.id)).collect();
                    let archived = mine.iter().filter(|r| r.archived).count();
                    let newest = mine.iter().map(|r| r.updated).fold(p.updated, f64::max);
                    return ProjectRow {
                        primary_session_id: None,
                        chats: mine.len() - archived,
                        archived_chats: archived,
                        last_active: newest,
                        offline,
                        project: p,
                    };
                }
                let mine: Vec<_> = sessions
                    .iter()
                    .filter(|(_, m)| {
                        m.project.as_ref() == Some(&p.id) && m.thread_of.is_none() && !m.channel_interaction
                    })
                    .collect();
                let archived = mine.iter().filter(|(_, m)| store.is_archived(&m.session_id)).count();
                let newest = mine.iter().map(|(_, m)| m.updated).fold(p.updated, f64::max);
                ProjectRow {
                    primary_session_id: p.primary_session_id(),
                    chats: mine.len() - archived,
                    archived_chats: archived,
                    last_active: newest,
                    offline: false,
                    project: p,
                }
            })
            .collect()
    }

    /// Every project, archived ones included: pinned first, then the most recently active.
    pub fn list_projects(&self) -> Res<Vec<ProjectRow>> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let mut rows = self.rows(&store, store.projects.clone());
        rows.sort_by(|a, b| {
            b.project
                .pinned
                .cmp(&a.project.pinned)
                .then(b.last_active.partial_cmp(&a.last_active).unwrap_or(std::cmp::Ordering::Equal))
        });
        Ok(rows)
    }

    pub(super) fn row(&self, p: Project) -> Res<ProjectRow> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        self.rows(&store, vec![p]).pop().ok_or_else(|| "no project".to_string())
    }

    /// Add a project: a name, its working folder and its source folders.
    pub fn create_project(&self, draft: Draft) -> Res<ProjectRow> {
        let p = self.with_projects(|s| s.create(draft))?;
        self.hosts.sync(&self.host_targets());
        self.row(p)
    }

    /// Inspect the Space's primary reservation without creating a session or invoking a model.
    pub fn space_primary(&self, id: &str) -> Res<Value> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = store.find(id).map_err(err)?;
        if p.is_bot() {
            return Err("bots have their own independent conversations".into());
        }
        Ok(match p.primary_session_id() {
            Some(id) => json!({"id": id, "available": true}),
            None => json!({"id": null, "available": false, "reason": if p.workdir.is_local() {
                "The Space's project id cannot safely identify a primary conversation."
            } else {
                "The primary conversation must run on the Space's selected machine; remote Coordinator support is not available yet."
            }}),
        })
    }

    /// Open the same local Primary conversation every time; nothing is delegated or sent by opening it.
    /// Ordinary Project sessions still use new_session and coexist with this reservation.
    pub fn open_space_primary(&self, id: &str) -> Res<Opened> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = store.find(id).map_err(err)?;
        if p.is_bot() {
            return Err("bots have their own independent conversations".into());
        }
        if !p.workdir.is_local() {
            return Err("The primary conversation must run on the Space's selected machine; remote Coordinator support is not available yet.".into());
        }
        if p.primary_session_id().is_none() {
            return Err("The Space's project id cannot safely identify a primary conversation.".into());
        }
        let root = Session::root();
        if let Some(session) = Session::find_space_primary(&root, p).map_err(err)? {
            return self.resume_local_session(session);
        }
        let path = p.workdir.local_path().ok_or("the Space is on another computer")?;
        let dir = check_dir(&path.display().to_string())?;
        let settings = DesktopSettings::load(&home());
        let mut config = self.new_config(&settings, &dir).map_err(err)?;
        apply_new_project_context(&mut config, Some(p));
        // This Space's explicit model must never fall back to another provider/model.
        // With no override, the selected machine's settings are the intended defaults.
        if let Some(value) = p.model.as_deref() {
            let (provider, model) = value
                .split_once('/')
                .map(|(p, m)| (p.trim(), m.trim()))
                .filter(|(p, m)| !p.is_empty() && !m.is_empty())
                .ok_or_else(|| "Invalid Space model override. Choose a provider/model in Space Settings.".to_string())?;
            let probe = (self.registry)(&config, &dir, Use::Probe).map_err(err)?;
            let hidden = config.providers.get(provider).and_then(|v| v.get("hidden")).and_then(Value::as_bool)
                == Some(true);
            if hidden
                || probe.provider_meta(provider).is_none_or(|m| m.media_only)
                || leeway_voice::is_speech_model(model)
            {
                return Err(format!(
                    "Space model {value:?} is not available for chat on the selected machine. Choose another model in Space Settings."
                ));
            }
            config.select_provider(provider);
            config.model = model.to_string();
        }
        let session = Session::create_space_primary(&root, p, &dir, &config).map_err(err)?;
        self.resume_local_session(session)
    }

    /// The project already in folder `folder`, which a new project there would clash with: this computer's own
    /// (`{"here": row}`), or, for a folder on a connected host, the host's own project there that none of this
    /// computer's projects is (`{"there": {name, description, workbench}}`). Null: none, or the folder isn't one yet.
    pub fn project_at(&self, folder: Folder) -> Res<Value> {
        let Ok(folder) = folder.checked() else {
            return Ok(Value::Null);
        };
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let Folder::Ssh { path, .. } = &folder else {
            return match store.at_folder(&folder) {
                Some(p) => Ok(json!({"here": self.row(p.clone())?})),
                None => Ok(Value::Null),
            };
        };
        let key = folder.machine().unwrap_or_default();
        let relay = self.hosts.relay(&key);
        // `~/app` and `/home/me/app` are one folder when the host says where home is.
        let full = |p: &str| relay.as_deref().map_or_else(|| p.to_string(), |r| Backend::host_path(r, p));
        let want = full(path);
        let mine = store.projects.iter().find(|p| {
            p.kind.is_project()
                && !p.archived
                && p.workdir.machine().as_deref() == Some(key.as_str())
                && matches!(&p.workdir, Folder::Ssh { path, .. } if full(path) == want)
        });
        if let Some(p) = mine {
            return Ok(json!({"here": self.row(p.clone())?}));
        }
        let Some(relay) = relay else {
            return Ok(Value::Null);
        };
        let rows = relay.call("list_projects", json!({}), Duration::from_secs(10))?;
        let theirs = rows.as_array().into_iter().flatten().find(|r| {
            r["workdir"]["kind"] == "local"
                && r["workdir"]["path"].as_str() == Some(want.as_str())
                && r["archived"] != true
                && r["kind"].as_str().unwrap_or("project") == "project"
        });
        Ok(match theirs {
            Some(r) => {
                json!({"there": {"name": r["name"], "description": r.get("description").cloned().unwrap_or(json!("")), "workbench": r["workbench"]}})
            }
            None => Value::Null,
        })
    }

    /// Rename, move, pin or archive a project; fields left out stay as they are.
    pub fn update_project(&self, id: &str, edit: Edit) -> Res<ProjectRow> {
        let p = self.with_projects(|s| s.update(id, edit))?;
        self.hosts.sync(&self.host_targets());
        self.row(p)
    }

    /// The network a project's commands get when the sandbox is on, for the project page: whether the sandbox is
    /// on, Settings' network, the project's own (None: Settings'), the sites its workbench keeps them to (or why they
    /// can't be read), and what that comes to.
    pub fn project_network(&self, id: &str) -> Res<Value> {
        use leeway_core::sandbox;
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = store.find(id).map_err(err)?.clone();
        let mut config = Config::default();
        p.apply(&mut config);
        let app = sandbox::policy(&config).effective();
        let limits: Vec<Arc<dyn sandbox::NetLimit>> = p
            .workbench
            .as_deref()
            .and_then(|w| catalog().find(w))
            .and_then(Result::ok)
            .and_then(|i| i.workbench.net_limit())
            .into_iter()
            .collect();
        let limit = limits.first().map(|l| match l.sites(&p.id) {
            Ok(sites) => json!({"sites": sites}),
            Err(e) => json!({"error": e}),
        });
        let effective = sandbox::effective(&config, &limits);
        Ok(json!({
            "sandbox": app.enabled,
            "app": app.network,
            "project": p.network,
            "limit": limit,
            "effective": effective.network,
        }))
    }

    /// Take a project off the list. Its sessions stay, without a project. A bot's `bot.json` goes with it.
    pub fn remove_project(&self, id: &str) -> Res<()> {
        let p = self.with_projects(|s| s.remove(id))?;
        if p.is_bot() {
            bot::forget(&p);
            // When it was the primary bot, the first of the others made becomes it.
            if let Ok(store) = Projects::load(&project::default_path()) {
                if let Err(e) = bot::settle_primary(&store) {
                    tracing::warn!("settling the primary bot: {e:#}");
                }
            }
            // Its routines go with it.
            if Schedules::update(&sched::default_path(), |all| Ok(all.remove_bot(&p.id))).unwrap_or(0) > 0 {
                (self.sink)(json!({"kind": "schedules"}));
            }
        }
        leeway_browser::launch::forget_project(id);
        Ok(())
    }

    /// Archive every session in a project. Returns how many were archived.
    pub fn archive_project_chats(&self, id: &str) -> Res<usize> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let ids: Vec<String> = Session::list(&Session::root())
            .into_iter()
            .filter(|(_, m)| m.project.as_deref() == Some(id) && !store.is_space_primary_id(&m.session_id))
            .map(|(_, m)| m.session_id)
            .collect();
        let n = self.with_projects(|s| {
            s.get(id).ok_or_else(|| anyhow::anyhow!("no project {id:?}"))?;
            Ok(s.set_archived(ids.iter().map(String::as_str), true))
        })?;
        let root = Session::root();
        crate::worktrees::tidy(ids.iter().filter_map(|id| Session::find_exact(&root, id)).collect());
        Ok(n)
    }

    /// The sidebar's sections, in the order they are shown.
    pub fn list_sections(&self) -> Res<Vec<Section>> {
        Ok(Projects::load(&project::default_path()).map_err(err)?.sections)
    }

    /// Add a section at the bottom.
    pub fn create_section(&self, name: &str) -> Res<Section> {
        self.with_projects(|s| s.create_section(name))
    }

    pub fn rename_section(&self, id: &str, name: &str) -> Res<Section> {
        self.with_projects(|s| s.rename_section(id, name))
    }

    /// Put a section at `to` in the list (0 is the top).
    pub fn move_section(&self, id: &str, to: usize) -> Res<()> {
        self.with_projects(|s| s.move_section(id, to))
    }

    /// Take a section off the list; its projects stay, without a section. Returns how many it held.
    pub fn remove_section(&self, id: &str) -> Res<usize> {
        self.with_projects(|s| s.remove_section(id))
    }

    /// Open one of a project's own folders (its working folder or a source folder) in the file manager, from the
    /// project's page. Only those exact folders may be opened, as `open_folder` allows only the open session's.
    pub fn open_project_folder(&self, id: &str, path: &str) -> Res<()> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = store.get(id).ok_or_else(|| format!("no project {id:?}"))?;
        let want = std::fs::canonicalize(path.trim()).map_err(|_| format!("{path} doesn't exist"))?;
        let mine = std::iter::once(&p.workdir)
            .chain(&p.sources)
            .filter_map(|f| f.local_path())
            .filter_map(|f| std::fs::canonicalize(f).ok())
            .any(|f| f == want);
        if !mine || !want.is_dir() {
            return Err(format!("{path} is not one of {}'s folders", p.name));
        }
        crate::reveal::open(&want)
    }
}
