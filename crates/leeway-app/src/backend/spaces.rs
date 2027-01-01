//! Human-owned workspaces, persisted separately from autonomous Bot projects.
use super::*;
use leeway_core::space::{self, Space, Spaces};

impl Backend {
    pub(super) fn with_spaces<T>(&self, f: impl FnOnce(&mut Spaces) -> anyhow::Result<T>) -> Res<T> {
        let _lock = self.spaces.lock().map_err(err)?;
        let path = space::default_path();
        let mut store = Spaces::load(&path).map_err(err)?;
        let result = f(&mut store).map_err(err)?;
        store.save(&path).map_err(err)?;
        Ok(result)
    }

    pub(super) fn load_space(&self, id: &str) -> Res<Space> {
        let store = Spaces::load(&space::default_path()).map_err(err)?;
        store.get(id).cloned().ok_or_else(|| format!("no Space {id:?}"))
    }

    fn make_space_row(store: &Spaces, space: Space, sessions: &[(Session, leeway_core::session::Meta)]) -> SpaceRow {
        let mine: Vec<_> = sessions
            .iter()
            .filter(|(_, m)| m.space.as_ref() == Some(&space.id) && m.project.is_none() && m.thread_of.is_none())
            .collect();
        let archived = mine.iter().filter(|(_, m)| store.is_archived(&m.session_id)).count();
        let last = mine.iter().map(|(_, m)| m.updated).fold(space.updated, f64::max);
        SpaceRow {
            primary_session_id: space.primary_session_id(),
            chats: mine.len() - archived,
            archived_chats: archived,
            last_active: last,
            // Remote Spaces cannot be opened by a local substitute.
            offline: !space.workdir.is_local(),
            space,
        }
    }

    pub(super) fn space_row(&self, space: Space) -> Res<SpaceRow> {
        let store = Spaces::load(&space::default_path()).map_err(err)?;
        Ok(Self::make_space_row(&store, space, &Session::list(&Session::root())))
    }

    pub fn list_spaces(&self) -> Res<Vec<SpaceRow>> {
        let store = Spaces::load(&space::default_path()).map_err(err)?;
        let sessions = Session::list(&Session::root());
        let mut rows: Vec<_> =
            store.spaces.iter().cloned().map(|s| Self::make_space_row(&store, s, &sessions)).collect();
        rows.sort_by(|a, b| b.space.pinned.cmp(&a.space.pinned).then(b.last_active.total_cmp(&a.last_active)));
        Ok(rows)
    }

    /// A stable Primary reservation, not a task or a model invocation.
    pub fn space_primary(&self, id: &str) -> Res<Value> {
        let s = self.load_space(id)?;
        Ok(match s.primary_session_id() {
            Some(id) => json!({"id":id,"available":true}),
            None => {
                json!({"id":null,"available":false,"reason":"The primary conversation is not available on the selected machine."})
            }
        })
    }

    pub fn open_space_primary(&self, id: &str) -> Res<Opened> {
        let s = self.load_space(id)?;
        let path =
            s.workdir.local_path().ok_or("The primary conversation must run on the Space's selected machine.")?;
        let root = Session::root();
        if let Some(session) = Session::find_space_primary(&root, &s).map_err(err)? {
            return self.resume_local_session(session);
        }
        let dir = check_dir(&path.display().to_string())?;
        let settings = DesktopSettings::load(&home());
        let config = self.new_space_config(&settings, &dir, &s).map_err(err)?;
        let session = Session::create_space_primary(&root, &s, &dir, &config).map_err(err)?;
        self.resume_local_session(session)
    }

    pub fn space_at(&self, folder: Folder) -> Res<Value> {
        let folder = folder.checked().map_err(err)?;
        if !folder.is_local() {
            return Err("Space creation is not available on that computer yet".into());
        }
        let store = Spaces::load(&space::default_path()).map_err(err)?;
        match store.at_folder(&folder) {
            Some(s) => Ok(json!({"here": self.space_row(s.clone())?})),
            None => Ok(Value::Null),
        }
    }

    pub fn update_space(&self, id: &str, edit: space::Edit) -> Res<SpaceRow> {
        let s = self.with_spaces(|store| store.update(id, edit))?;
        self.space_row(s)
    }

    pub fn space_network(&self, id: &str) -> Res<Value> {
        use leeway_core::sandbox;
        let s = self.load_space(id)?;
        let mut config = Config::default();
        s.apply(&mut config).map_err(err)?;
        let app = sandbox::policy(&config).effective();
        let limits: Vec<Arc<dyn sandbox::NetLimit>> = s
            .workbench
            .as_deref()
            .and_then(|w| catalog().find(w))
            .and_then(Result::ok)
            .and_then(|i| i.workbench.net_limit())
            .into_iter()
            .collect();
        let limit = limits.first().map(|l| match l.sites(&s.id) {
            Ok(sites) => json!({"sites": sites}),
            Err(e) => json!({"error":e}),
        });
        let effective = sandbox::effective(&config, &limits);
        Ok(
            json!({"sandbox": app.enabled, "app": app.network, "project": s.network, "limit":limit, "effective":effective.network}),
        )
    }

    pub fn open_space_folder(&self, id: &str, path: &str) -> Res<()> {
        let s = self.load_space(id)?;
        let want = std::fs::canonicalize(path.trim()).map_err(|_| format!("{path} doesn't exist"))?;
        let mine = std::iter::once(&s.workdir)
            .chain(&s.sources)
            .filter_map(|f| f.local_path())
            .filter_map(|f| std::fs::canonicalize(f).ok())
            .any(|f| f == want);
        if !mine || !want.is_dir() {
            return Err(format!("{path} is not one of {}'s folders", s.name));
        }
        crate::reveal::open(&want)
    }

    pub fn remove_space(&self, id: &str) -> Res<()> {
        // Do not silently detach an active execution from its owner or grant it
        // standalone permissions. A user can finish or stop work before removing.
        let _claim = worker::space_claim(id, true).map_err(err)?;
        if Session::list(&Session::root()).into_iter().any(|(session, meta)| {
            meta.space.as_deref() == Some(id) && (session.is_running() || session.waiting().is_some())
        }) {
            return Err("Finish or stop this Space's active conversations and approvals before removing it.".into());
        }
        let schedules = Schedules::load(&sched::default_path()).map_err(err)?;
        if schedules.schedules.iter().any(|s| s.space.as_deref() == Some(id)
            && s.runs.iter().any(|r| r.status == "running")) {
            return Err("Finish or stop this Space's active schedule runs before removing it.".into());
        }
        // No file deletion or conversion to a standalone conversation.
        self.with_spaces(|store| store.remove(id).map(|_| ()))?;
        Ok(())
    }

    pub fn archive_space_chats(&self, id: &str) -> Res<usize> {
        self.load_space(id)?;
        let ids: Vec<_> = Session::list(&Session::root())
            .into_iter()
            .filter(|(_, m)| m.space.as_deref() == Some(id) && m.project.is_none())
            .map(|(_, m)| m.session_id)
            .collect();
        self.with_spaces(|store| Ok(store.set_archived(ids.iter().map(String::as_str), true)))
    }
}
