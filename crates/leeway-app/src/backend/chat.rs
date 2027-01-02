//! The session open in the window: starting and resuming it, what the person sends it, its activity panel and spend,
//! and the commands that act on its turn (undo, edit, compact, interrupt, approvals).

use super::*;

impl Backend {
    /// Open a session in the window: `start` gets the registry its worker uses. The session open before keeps
    /// running in the background while its turn runs (see [`Pool::show`]).
    pub(super) fn install(&self, start: impl FnOnce(&RegistryFn) -> Res<(Start, Opened)>) -> Res<Opened> {
        let (id, shared) = self.pool.shared();
        let make = self.pool.registry_fn(shared.clone());
        let (st, mut opened) = start(&make)?;
        let config = Box::new(match &st {
            Start::New { config, .. } => (**config).clone(),
            Start::Resume(agent) => agent.config.clone(),
            Start::Open { config, .. } => (**config).clone(),
        });
        opened.worker = id;
        let session = match opened.session_id.as_deref() {
            Some(id) => Some(Session::find_exact(&Session::root(), id).ok_or("the conversation no longer exists")?),
            None => None,
        };
        shared.bind_permissions(config.project.as_deref(), session.as_ref(), None).map_err(err)?;
        *shared.session_id.lock().map_err(err)? = opened.session_id.clone();
        shared.starting.store(matches!(st, Start::Open { .. }), Ordering::SeqCst);
        let tx = worker::spawn(st, shared.clone(), make);
        self.shown_here();
        self.pool.show(Arc::new(Open {
            id,
            tx,
            shared: shared.clone(),
            dir: PathBuf::from(&opened.workdir),
            dirs: opened.source_dirs.iter().map(PathBuf::from).collect(),
            workbenches: opened.workbenches.clone(),
            project: opened.project.clone(),
            space: opened.space.clone(),
            config,
        }));
        shared.restore_permission_after_open();
        let (mode, own) = shared.permission_state();
        opened.permission = mode.as_str().to_string();
        opened.permission_own = own;
        Ok(opened)
    }

    /// Start a new session in `workdir`, or in a project's working folder with its source folders. Nothing is
    /// written until the first message is sent.
    pub fn new_session(&self, workdir: &str, project: Option<&str>, space: Option<&str>) -> Res<Opened> {
        use leeway_core::config::WorkspaceOwner;
        let (project, space) = match WorkspaceOwner::checked(project.filter(|p| !p.trim().is_empty()), space.filter(|s| !s.trim().is_empty())).map_err(err)? {
            WorkspaceOwner::Standalone => (None, None),
            WorkspaceOwner::Project(id) => {
                let store = Projects::load(&project::default_path()).map_err(err)?;
                let p = store.find(id).map_err(err)?;
                (Some(p.clone()), None)
            }
            WorkspaceOwner::Space(id) => {
                let all = leeway_core::space::Spaces::load(&leeway_core::space::default_path()).map_err(err)?;
                let space = all.get(id).ok_or("no such Space")?;
                (None, Some(space.clone()))
            }
        };
        if let Some(p) = project.as_ref().filter(|p| !p.workdir.is_local()) {
            return self.new_session_on_host(p);
        }
        let dir = if let Some(s) = &space {
            let path = s.workdir.local_path().ok_or("this Space is on another computer")?;
            check_dir(&path.display().to_string())?
        } else if let Some(p) = &project {
            let path = p.workdir.local_path().ok_or("the Bot's folder is on another computer")?;
            check_dir(&path.display().to_string()).map_err(|e| format!("{}: {e}", p.name))?
        } else {
            check_dir(workdir)?
        };
        let mut s = DesktopSettings::load(&home());
        s.last_workdir = Some(dir.clone());
        s.save(&home()).map_err(err)?;
        let config = match &space {
            Some(space) => self.new_space_config(&s, &dir, space),
            None => self.new_project_config(&s, &dir, project.as_ref()),
        }.map_err(err)?;
        let workbenches = config.workbenches.clone().unwrap_or_default();
        let project = project.map(|p| p.id);
        let space = space.map(|s| s.id);
        let mut preview = self.preview_activity(&config, &dir);
        if let Some(v) = preview.as_mut() {
            worker::add_session_info(v, None, None, None, project.as_deref(), space.as_deref(), None);
        }
        let opened = self.install(|_| {
            let opened = Opened {
                worker: 0,
                session_id: None,
                title: None,
                workdir: dir.display().to_string(),
                provider: config.provider.clone(),
                model: config.model.clone(),
                history: vec![],
                meter: String::new(),
                transcript: None,
                project: project.clone(),
                space: space.clone(),
                title_by: TitleSource::Task,
                pinned: false,
                archived: false,
                view: None,
                workbenches,
                models: self.model_choices_in(&config.provider, &config.model, &dir, config.space.as_deref()),
                source_dirs: config.source_dirs.iter().map(|d| d.display().to_string()).collect(),
                permission: String::new(),
                permission_own: false,
                forked_from: None,
                thread_of: None,
                busy: false,
                asking: None,
                doing: None,
                plan: None,
                branch: None,
            };
            Ok((Start::New { config: Box::new(config), workdir: dir, project }, opened))
        })?;
        if let Some(open) = self.pool.open().as_ref() {
            *open.shared.activity.lock().map_err(err)? = preview;
        }
        Ok(opened)
    }

    /// What a new session's first message would hold, before it is sent. MCP servers start with the first message,
    /// so their tools are not counted yet; the report says so.
    pub(super) fn preview_activity(&self, config: &Config, dir: &Path) -> Option<Value> {
        use leeway_core::activity::{self, Inputs};
        use leeway_core::system_prompt::{self, BotContext, WorktreeContext};
        let mut registry = (self.registry)(config, dir, Use::Probe).ok()?;
        let policy = system_prompt::worktree_policy(config, None, false);
        let git_repository = leeway_core::review::in_git_repo(dir);
        if policy.offers_tool() && git_repository && !registry.tools().iter().any(|t|
            t.spec().name == leeway_core::worktree::CREATE_TOOL && t.offered()
        ) {
            registry.add_tool(std::sync::Arc::new(leeway_core::worktree::CreateWorktree));
        }
        let tool_available = registry.tools().iter().any(|t|
            t.spec().name == leeway_core::worktree::CREATE_TOOL && t.offered()
        );
        let tools = activity::tools_of(&registry);
        let names: Vec<String> = registry.tools().iter().filter(|t| t.offered()).map(|t| t.spec().name).collect();
        let prompt = system_prompt::request(
            &system_prompt::source(true),
            &Session::root().join("<new session>").join("transcript.json"),
            &names,
            config.bot.as_ref().map(|b| BotContext::new(b, false)),
            None,
            WorktreeContext::new(git_repository, tool_available, policy, config.worktree.as_ref(), "", None),
        );
        let meter = leeway_core::meter::Meter::default();
        let mut a = activity::build(Inputs {
            session_id: None,
            config,
            workdir: dir,
            prompt: &prompt,
            tools,
            mcp_texts: activity::mcp_texts_of(&registry),
            context_block: leeway_core::agent::context_block(config, dir, &registry),
            items: &[],
            meter: &meter,
            memory: &[],
            cap: leeway_core::compaction::cap(config, SpendBook::default_book().limits().context_tokens),
        });
        let servers = mcp_servers(config, dir).len();
        if servers > 0 {
            a.note = Some(format!(
                "{servers} MCP server{} start{} with the first message, so {} tools are not counted yet.",
                if servers == 1 { "" } else { "s" },
                if servers == 1 { "s" } else { "" },
                if servers == 1 { "its" } else { "their" }
            ));
        }
        serde_json::to_value(a).ok()
    }

    /// The open session's activity report (see [`leeway_core::activity`]): its instruction files, memory, folders
    /// and context use. Updated after every turn; the window also hears each update as an `activity` event.
    pub fn session_activity(&self) -> Res<Value> {
        if let Some(r) = self.open_host_call("session_activity", json!({})) {
            return on_host::typed(r);
        }
        let shared = self.pool.open().as_ref().ok_or("no session is open")?.shared.clone();
        // A session just opened has its report once its agent has started.
        let until = std::time::Instant::now() + Duration::from_secs(60);
        while shared.starting.load(Ordering::SeqCst) && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        let a = shared.activity.lock().map_err(err)?;
        Ok(a.clone().unwrap_or(Value::Null))
    }

    /// What the open session has spent and where it stands against the spend limits in force now (see
    /// [`leeway_core::spend`]), for the header after the limits change. During a turn the window hears each update as
    /// a `spend` event; this reads the meter saved with the session, so it can lag a turn's last calls. Threads count, as they do against the limit.
    pub fn session_spend(&self) -> Res<leeway_core::spend::SpendReport> {
        if let Some(r) = self.open_host_call("session_spend", json!({})) {
            return on_host::typed(r);
        }
        let id = match self.pool.open().as_ref() {
            Some(open) => open.shared.session_id.lock().map_err(err)?.clone(),
            None => None,
        };
        let meter = id
            .and_then(|id| Session::find_exact(&Session::root(), &id))
            .and_then(|s| s.load_meta().ok().map(|m| leeway_core::agent::family_meter(&s.dir, &m)))
            .unwrap_or_default();
        Ok(SpendBook::default_book().report(&meter))
    }

    /// The whole text of one file in the open session's memory folder, by its path inside the folder, for the
    /// activity panel's file view (the report itself carries only short files' text).
    pub fn memory_file(&self, path: &str) -> Res<String> {
        if let Some(r) = self.open_host_call("memory_file", json!({"path": path})) {
            return on_host::typed(r);
        }
        let activity = self.session_activity()?;
        let dir = activity["memory"]["dir"]
            .as_str()
            .filter(|d| !d.is_empty())
            .ok_or_else(|| "memory is off for this session".to_string())?;
        leeway_core::activity::read_memory_file(Path::new(dir), path)
    }

    /// Save the user's edit of a file the activity panel shows: a file already in the open session's memory folder
    /// (`memory`, its path inside the folder) or one of the instruction files the session was sent (`path`, exactly
    /// as the report names it). Nothing else may be written, and no file is created. A memory file's new size goes
    /// into the report straight away; an instruction file's entry stays as the session was sent it, since the new
    /// text only reaches sessions that start after the edit.
    pub fn save_activity_file(&self, memory: Option<&str>, path: Option<&str>, text: &str) -> Res<()> {
        if let Some(r) =
            self.open_host_call("save_activity_file", json!({"memory": memory, "path": path, "text": text}))
        {
            return r.map(|_| ());
        }
        let activity = self.session_activity()?;
        if let Some(rel) = memory.filter(|m| !m.is_empty()) {
            let dir = activity["memory"]["dir"]
                .as_str()
                .filter(|d| !d.is_empty())
                .ok_or_else(|| "memory is off for this session".to_string())?;
            leeway_core::activity::write_memory_file(Path::new(dir), rel, text)?;
            let files = serde_json::to_value(leeway_core::activity::memory_files(Path::new(dir))).map_err(err)?;
            if let Some(open) = self.pool.open().as_ref() {
                if let Some(a) = open.shared.activity.lock().map_err(err)?.as_mut() {
                    a["memory"]["files"] = files;
                }
            }
            return Ok(());
        }
        let path = path.map(str::trim).filter(|p| !p.is_empty()).ok_or("no file given")?;
        let sent = activity["instructions"].as_array().into_iter().flatten().any(|f| f["path"].as_str() == Some(path));
        if !sent {
            return Err(format!("{path} is not one of this session's instruction files"));
        }
        let meta = std::fs::metadata(path).map_err(|_| format!("{path} is no longer there"))?;
        if !meta.is_file() {
            return Err(format!("{path} is not a file"));
        }
        if text.len() as u64 > leeway_core::activity::FULL_TEXT_BYTES {
            return Err(format!("the new text of {path} is too large to save here"));
        }
        std::fs::write(path, text).map_err(|e| format!("{path}: {e}"))
    }

    /// Resume a session by id (a unique prefix is enough).
    pub fn resume_session(&self, id: &str) -> Res<Opened> {
        if let Some(key) = self.find_on_host(id) {
            return self.resume_on_host(&key, id.trim()).map_err(|e| on_host::not_reached(&key, e));
        }
        let session = self.find_here(id)?;
        self.resume_local_session(session)
    }

    /// Open an already resolved local session without another host lookup.
    pub(super) fn resume_local_session(&self, session: Session) -> Res<Opened> {
        let meta = session.load_meta().map_err(err)?;
        worker::require_active_owner(&meta).map_err(err)?;
        if let Some(schedule) = session.load_meta().ok().and_then(|m| m.schedule) {
            let file = Schedules::load(&sched::default_path()).unwrap_or_default();
            let sid = session.load_meta().map(|m| m.session_id).unwrap_or_default();
            let running = file.get(&schedule).is_some_and(|s| {
                s.runs.iter().any(|r| r.status == "running" && r.session.as_deref() == Some(sid.as_str()))
            });
            if running {
                return Err(
                    "This scheduled run is still going. Open it once it finishes, or stop it from Scheduled.".into()
                );
            }
        }
        let store = Projects::load(&project::default_path()).unwrap_or_default();
        let spaces = leeway_core::space::Spaces::load(&leeway_core::space::default_path()).unwrap_or_default();
        // A session still at work (in the background, or open and asked for again) is shown as it runs.
        let sid = session.load_meta().map_err(err)?.session_id;
        // So is one another window shows: both show the same worker.
        if let Some(o) = self.pool.take_bg(&sid).or_else(|| self.pool.shown_elsewhere(&sid)) {
            let opened = self.live_opened(&session, &o, &store, &spaces)?;
            self.shown_here();
            self.pool.show(o);
            return Ok(opened);
        }
        {
            let open = self.pool.open();
            if let Some(o) = open.as_ref().filter(|o| o.session_id().as_deref() == Some(sid.as_str())) {
                // A repeated open of a reserved Primary is navigation, not a new worker.
                // Replacing an idle worker would discard its session-specific permission mode.
                if o.shared.busy.load(Ordering::SeqCst)
                    || (spaces.is_primary(&sid) && session.load_meta().map_err(err)?.is_space_primary())
                {
                    return self.live_opened(&session, o, &store, &spaces);
                }
            }
        }
        // The window shows the saved conversation at once; the agent (its tools, MCP servers and model) starts on the
        // session's own thread, and a message sent meanwhile waits for it there.
        self.install(|_| {
            let (config, workdir) = worker::resume_config(&session).map_err(|e| format!("{e:#}"))?;
            let meta = session.load_meta().map_err(err)?;
            let items = session.items().map_err(err)?;
            let (mut history, last) = crate::history::entries(&items);
            // What starting the agent adds, shown now so the window needn't be told again: a result for each call a
            // stopped program left without one, and the messages it never took in.
            let mut shown = items.len() + leeway_core::item::open_calls(&items).len();
            if !session.is_running() {
                let sent = session.sent();
                shown += sent.len();
                history.extend(sent.into_iter().map(|text| Entry::User { text }));
            }
            let window = config
                .context_window
                .or_else(|| catalog::lookup(&config, &config.provider, &config.model).context_window);
            let sid = &meta.session_id;
            let opened = Opened {
                worker: 0,
                session_id: Some(sid.clone()),
                title: meta.title.clone(),
                workdir: workdir.display().to_string(),
                provider: config.provider.clone(),
                model: config.model.clone(),
                history,
                meter: last.unwrap_or_else(|| meta.meter.status_line(window, meta.meter.elapsed_s)),
                transcript: Some(session.transcript_path().display().to_string()),
                project: meta.project.clone(),
                space: meta.space.clone(),
                title_by: meta.title_by,
                pinned: if meta.space.is_some() { spaces.is_pinned(sid) } else { store.is_pinned(sid) },
                archived: if meta.space.is_some() { spaces.is_archived(sid) } else { store.is_archived(sid) },
                view: if meta.space.is_some() { spaces.view_of(sid) } else { store.view_of(sid) }.map(str::to_string),
                workbenches: catalog().active(&config),
                models: self.model_choices_in(&config.provider, &config.model, &workdir, config.space.as_deref()),
                source_dirs: crate::worktrees::folders(&config).iter().map(|d| d.display().to_string()).collect(),
                permission: String::new(),
                permission_own: false,
                forked_from: ForkParent::of(meta.forked_from.as_deref()),
                thread_of: ForkParent::of(meta.thread_of.as_deref()),
                busy: false,
                asking: None,
                doing: None,
                plan: leeway_core::plan::Plan::load(&session.dir),
                branch: config.worktree.as_ref().map(|w| w.branch.clone()),
            };
            Ok((Start::Open { session, config: Box::new(config), shown }, opened))
        })
    }

    /// What the window shows for `session`, whose worker `o` is live: its transcript as saved so far (the rest
    /// arrives as the worker's events), and the approval prompt if one waits.
    pub(super) fn live_opened(&self, session: &Session, o: &Open, store: &Projects, spaces: &leeway_core::space::Spaces) -> Res<Opened> {
        let meta = session.load_meta().map_err(err)?;
        let items = session.items().map_err(err)?;
        let (mut history, last) = crate::history::entries(&items);
        // Messages sent while the turn runs show at the end until the agent takes them in.
        history.extend(session.sent().into_iter().map(|text| Entry::User { text }));
        let config = &o.config;
        let sid = &meta.session_id;
        Ok(Opened {
            worker: o.id,
            session_id: Some(sid.clone()),
            title: meta.title.clone(),
            workdir: o.workdir().display().to_string(),
            provider: config.provider.clone(),
            model: config.model.clone(),
            history,
            meter: last.unwrap_or_else(|| {
                meta.meter.status_line(
                    leeway_core::compaction::cap(config, SpendBook::default_book().limits().context_tokens)
                        .or(config.context_window),
                    meta.meter.elapsed_s,
                )
            }),
            transcript: Some(session.transcript_path().display().to_string()),
            project: meta.project.clone(),
            space: meta.space.clone(),
            title_by: meta.title_by,
            pinned: if meta.space.is_some() { spaces.is_pinned(sid) } else { store.is_pinned(sid) },
            archived: if meta.space.is_some() { spaces.is_archived(sid) } else { store.is_archived(sid) },
            view: if meta.space.is_some() { spaces.view_of(sid) } else { store.view_of(sid) }.map(str::to_string),
            workbenches: o.workbenches.clone(),
            models: self.model_choices_in(&config.provider, &config.model, &o.workdir(), config.space.as_deref()),
            source_dirs: o.sources().iter().map(|d| d.display().to_string()).collect(),
            permission: o.shared.mode().as_str().to_string(),
            permission_own: o.shared.permission_state().1,
            forked_from: ForkParent::of(meta.forked_from.as_deref()),
            thread_of: ForkParent::of(meta.thread_of.as_deref()),
            busy: o.shared.busy.load(Ordering::SeqCst),
            asking: o.shared.asking.lock().map_err(err)?.clone(),
            doing: session.doing(),
            plan: leeway_core::plan::Plan::load(&session.dir),
            branch: o.branch(),
        })
    }

    /// The switch to `value` ("provider/model"), with the person's settings for its provider.
    #[cfg(feature = "voice")]
    pub(super) fn switch_to(&self, value: &str) -> Res<worker::Switch> {
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.unwrap_or_else(|| PathBuf::from("."));
        self.switch_to_at(value, &cwd, false, None)
    }

    pub(super) fn switch_to_at(&self, value: &str, cwd: &Path, picker: bool, space: Option<&str>) -> Res<worker::Switch> {
        let (provider, model) = value
            .trim()
            .split_once('/')
            .map(|(p, m)| (p.trim().to_string(), m.trim().to_string()))
            .filter(|(p, m)| !p.is_empty() && !m.is_empty())
            .ok_or_else(|| format!("{value:?} is not provider/model"))?;
        let s = DesktopSettings::load(&home());
        let space = space.map(|id| self.load_space(id)).transpose()?;
        let cfg = session_config_scoped(&self.registry, &s, cwd, space.as_ref()).map_err(err)?;
        let probe = (self.registry)(&cfg, cwd, Use::Probe).map_err(err)?;
        let factory = probe.provider_factory(&provider).ok_or_else(|| format!("unknown provider {provider:?}"))?;
        // A worker may predate this provider or its edited endpoint settings. Carry just the selected
        // provider's fresh definition, not the probe's tools, hooks or session policy.
        let switch = worker::Switch::for_model(&cfg, &provider, &model);
        Ok(if picker {
            switch.with_provider(factory.clone(), cfg.providers.get(&provider).cloned())
        } else {
            switch
        })
    }

    /// Hand `cmd` to the open session, unless a turn is running.
    pub(super) fn command(&self, cmd: Cmd) -> Res<()> {
        let open = self.pool.open();
        let open = open.as_ref().ok_or("no session is open")?;
        let _claim = open.space.as_deref().map(|id| worker::space_claim(id, false)).transpose().map_err(err)?;
        if open.shared.busy.swap(true, Ordering::SeqCst) {
            return Err("a turn is still running; wait for it or press Stop".into());
        }
        open.tx.send(cmd).map_err(|_| {
            open.shared.busy.store(false, Ordering::SeqCst);
            "the session has stopped; open it again".to_string()
        })
    }

    /// Send the person's message in the open session. `spoken`: they said it out loud in talking mode, so the agent
    /// is told to answer in a sentence or two of plain speech (see [`leeway_core::spoken`]). While a turn runs
    /// the message joins it (steering): the model reads it before its next call.
    pub fn send_message(&self, text: &str, spoken: bool) -> Res<()> {
        if let Some(r) = self.open_host_call("send_message", json!({"text": text, "spoken": spoken})) {
            return on_host::typed(r);
        }
        let text = text.trim();
        if text.is_empty() {
            return Err("the message is empty".into());
        }
        {
            let open = self.pool.open();
            let open = open.as_ref().ok_or("no session is open")?;
            let _claim = open.space.as_deref().map(|id| worker::space_claim(id, false)).transpose().map_err(err)?;
            // Voice mode runs in this chat: the model answers out loud.
            if let Some(sid) = open.session_id() {
                if self.voice_typed(&sid, text, false) {
                    return Ok(());
                }
            }
            // Other windows showing this session show the message too; the one it was typed in has it already.
            let view = crate::pool::current_view();
            if !view.is_empty() {
                (open.shared.emit)(crate::worker::UiEvent::Sent { text: text.to_string(), from: Some(view) });
            }
            if open.shared.busy.load(Ordering::SeqCst) && open.shared.steer(text) {
                return Ok(());
            }
        }
        self.command(if spoken { Cmd::Say(text.to_string()) } else { Cmd::Send(text.to_string()) })
    }

    /// The message box's permission picker: `auto` (ask only before destructive steps), `bypass` (run
    /// every call without asking) or `ask` (ask before each one), for the open session only, from its next tool call
    /// on (a call already waiting still waits for an answer). New sessions follow Settings > Session > Permissions.
    /// Returns the session's mode now.
    pub fn set_permission(&self, mode: &str) -> Res<String> {
        if let Some(r) = self.open_host_call("set_permission", json!({"mode": mode})) {
            return on_host::typed(r);
        }
        let m = leeway_core::permission::Mode::parse(mode)
            .ok_or_else(|| format!("unknown permission mode {mode:?}; use auto, bypass or ask"))?;
        let open = self.pool.open();
        let open = open.as_ref().ok_or("no session is open")?;
        let _claim = open.space.as_deref().map(|id| worker::space_claim(id, false)).transpose().map_err(err)?;
        if let Some(session) = open.shared.session() {
            worker::require_active_owner(&session.load_meta().map_err(err)?).map_err(err)?;
        }
        open.shared.choose_permission(m).map_err(err)?;
        Ok(open.shared.mode().as_str().to_string())
    }

    /// The message box's slash menu for the open session: Leeway's own commands, then its skills and plugin
    /// commands (as `/name`, which [`leeway_core::skills::slash_prompt`] turns into an ask to follow the skill).
    pub fn slash_commands(&self) -> Res<Value> {
        if let Some(r) = self.open_host_call("slash_commands", json!({})) {
            return on_host::typed(r);
        }
        let (mut config, workdir) = {
            let open = self.pool.open();
            let open = open.as_ref().ok_or("no session is open")?;
            ((*open.config).clone(), open.workdir())
        };
        let owner = config.space.clone();
        let _claim = owner.as_deref().map(|id| worker::space_claim(id, false)).transpose().map_err(err)?;
        if let Some(id) = owner.as_deref() { self.load_space(id)?.apply(&mut config).map_err(err)?; }
        let mut out = vec![
            json!({"name": "undo", "description": "Take back the last message and the file changes after it", "kind": "command"}),
            json!({"name": "compact", "description": "Summarize the older part of the conversation now", "kind": "command"}),
            json!({"name": "fork", "description": "Go on in a copy of this session; the original stays as it is", "kind": "command"}),
        ];
        let probe = (self.registry)(&config, &workdir, Use::Probe).map_err(err)?;
        for k in probe.skills(&workdir) {
            if out.iter().any(|c| c["name"] == k.name.as_str()) {
                continue;
            }
            let (kind, from) = skill_origin(&k.path, &home(), &workdir);
            out.push(json!({"name": k.name, "description": k.description, "kind": kind, "from": from}));
        }
        Ok(Value::Array(out))
    }

    /// Take back the last message and what the agent did after it, files included.
    pub fn undo(&self) -> Res<()> {
        if let Some(r) = self.open_host_call("undo", json!({})) {
            return on_host::typed(r);
        }
        self.command(Cmd::Undo)
    }

    /// Send the person's message number `message` (from 0; `text` as the window shows it) again as `new_text` in the
    /// open session, in place: it and everything after it are dropped first, files included where the undo history
    /// has them. Refused while a turn runs.
    pub fn edit_message(&self, message: usize, text: &str, new_text: &str) -> Res<()> {
        if let Some(r) =
            self.open_host_call("edit_message", json!({"message": message, "text": text, "new_text": new_text}))
        {
            return on_host::typed(r);
        }
        let new_text = new_text.trim();
        if new_text.is_empty() {
            return Err("the message is empty".into());
        }
        self.command(Cmd::Edit { message, text: text.to_string(), new_text: new_text.to_string() })
    }

    /// Summarize the older part of the context now.
    pub fn compact(&self) -> Res<()> {
        if let Some(r) = self.open_host_call("compact", json!({})) {
            return on_host::typed(r);
        }
        self.command(Cmd::Compact)
    }

    /// Stop the current turn: a running command is killed and the turn ends after the current model call.
    pub fn interrupt(&self) -> Res<()> {
        if let Some(r) = self.open_host_call("interrupt", json!({})) {
            return on_host::typed(r);
        }
        if let Some(open) = self.pool.open().as_ref() {
            open.shared.interrupt();
        }
        Ok(())
    }

    /// Allow or decline the tool call waiting for approval.
    pub fn answer_approval(&self, worker: u64, allow: bool) -> Res<bool> {
        self.answer_approval_call(worker, allow, None)
    }

    pub fn answer_approval_call(&self, worker: u64, allow: bool, call_id: Option<&str>) -> Res<bool> {
        self.answer_approval_request(worker, allow, call_id, None)
    }

    pub fn answer_approval_request(
        &self,
        worker: u64,
        allow: bool,
        call_id: Option<&str>,
        approval_id: Option<&str>,
    ) -> Res<bool> {
        if let Some((key, w)) = self.on_host.from_window(worker) {
            let mut args = json!({"worker": w, "allow": allow});
            if let Some(id) = call_id {
                args["call_id"] = json!(id);
            }
            if let Some(id) = approval_id {
                args["approval_id"] = json!(id);
            }
            return on_host::typed(self.host_call(&key, "answer_approval", args));
        }
        let open = self.pool.open();
        match open.as_ref() {
            Some(o) if o.id == worker => Ok(o.shared.answer_request(allow, call_id, approval_id)),
            _ => Ok(false),
        }
    }
}
