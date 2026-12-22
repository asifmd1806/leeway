//! Bots: the Bots page's rows, making and changing a bot, its chat, and its notifications.

use super::*;

impl Backend {
    pub(super) fn bot_rows(&self, store: &Projects, projects: Vec<Project>) -> Vec<BotRow> {
        self.rows(store, projects)
            .into_iter()
            .map(|row| {
                let b = bot::Bot::load(&row.project).unwrap_or_default();
                // A chat deleted here, or with its folder gone, is no chat: the window would keep asking for it.
                // (One on an SSH host is the host's to know.)
                let local = row.project.workdir.is_local();
                let chat = b.chat.filter(|sid| !local || Session::find_exact(&Session::root(), sid).is_some());
                BotRow {
                    row,
                    picture: b.picture,
                    purpose: b.purpose,
                    chat,
                    dismissed: b.dismissed,
                    permissions: b.permissions,
                    paused: b.paused,
                    primary: b.primary,
                    voice_model: b.voice_model,
                }
            })
            .collect()
    }

    /// Every bot, in the order they were made. Once there is a bot, one is the primary bot.
    pub fn list_bots(&self) -> Res<Vec<BotRow>> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        bot::settle_primary(&store).map_err(err)?;
        let bots = store.projects.iter().filter(|p| p.is_bot()).cloned().collect();
        Ok(self.bot_rows(&store, bots))
    }

    /// One bot, by id or name.
    pub fn get_bot(&self, id: &str) -> Res<BotRow> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = bot::find(&store, id).map_err(err)?.clone();
        self.bot_rows(&store, vec![p]).pop().ok_or_else(|| "no bot".to_string())
    }

    /// Add a bot: its name, purpose and picture, its home folder (made if missing), workbench and model.
    /// The bot starts at once: its chat is made and it greets the person (see [`Backend::bot_chat`]).
    pub fn create_bot(&self, draft: BotDraft) -> Res<BotRow> {
        if matches!(draft.workdir, Some(Folder::Ssh { .. })) {
            return self.create_bot_on_host(draft);
        }
        let (p, _) = self.with_projects(|s| bot::create(s, draft))?;
        if let Err(e) = self.bot_chat(&p.id) {
            tracing::warn!(bot = %p.id, "could not start the bot's chat: {e}");
        }
        self.sync_host_bots();
        self.get_bot(&p.id)
    }

    /// The bot's Settings: its name, purpose, picture, permission setting, model, or pausing it. A new permission
    /// setting reaches its sessions that are running from their next tool call; a new model, its new sessions.
    pub fn update_bot(&self, id: &str, e: bot::BotEdit) -> Res<BotRow> {
        let perm = e.permissions;
        let (p, _) = self.with_projects(|s| bot::edit(s, id, e))?;
        if let Some(perm) = perm {
            self.pool.set_project_mode(&p.id, perm.mode());
        }
        // The hosts' copies, this one's or others' (their list of the other bots), follow.
        self.sync_host_bots();
        (self.sink)(json!({"kind": "schedules"}));
        self.get_bot(&p.id)
    }

    /// The id of a bot's one chat. A bot without one (or whose chat was deleted) gets a new one, which starts in the
    /// background with the bot's greeting, so the chat has the bot's first message when the person opens it.
    pub fn bot_chat(&self, id: &str) -> Res<String> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = bot::find(&store, id).map_err(err)?.clone();
        let mut b = bot::Bot::load(&p).map_err(err)?;
        if !p.workdir.is_local() {
            return self.bot_chat_on_host(&p, b);
        }
        if let Some(sid) = b.chat.as_deref().filter(|sid| Session::find_exact(&Session::root(), sid).is_some()) {
            return Ok(sid.to_string());
        }
        let path = p.workdir.local_path().ok_or("the bot is on another computer")?;
        let dir = check_dir(&path.display().to_string()).map_err(|e| format!("{}: {e}", p.name))?;
        let mut config = self.new_config(&DesktopSettings::load(&home()), &dir).map_err(err)?;
        config.source_dirs = p.source_dirs();
        p.apply(&mut config);
        catalog().settle(&mut config, p.workbench.as_deref());
        if let Some(m) = p.model.as_deref() {
            self.use_project_model(&mut config, &dir, m);
        }
        // The bot's chat works in a worktree of its own when the bot's folder is in a git repository.
        let session = crate::worktrees::create(&Session::root(), None, &dir, &mut config).map_err(err)?;
        let meta = session.load_meta().map_err(err)?;
        let sid = meta.session_id.clone();
        session
            .save_meta(&leeway_core::session::Meta {
                project: Some(p.id.clone()),
                title: Some(p.name.clone()),
                title_by: TitleSource::Person,
                ..meta
            })
            .map_err(err)?;
        b.chat = Some(sid.clone());
        b.save(&p).map_err(err)?;
        if let Err(e) = self.pool.deliver(&sid, Cmd::Introduce) {
            tracing::warn!(bot = %p.id, "could not start the bot's greeting: {e:#}");
        }
        Ok(sid)
    }

    /// Take a bot off the list. Its home folder, memory and chats stay.
    /// The person dismissed a routine the bot suggested in its chat: remember it by `key`, so the suggestion stays
    /// dismissed.
    pub fn dismiss_suggestion(&self, id: &str, key: &str) -> Res<BotRow> {
        let key: String = key.trim().chars().take(80).collect();
        if key.is_empty() {
            return Err("dismiss needs the suggestion's key".into());
        }
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = bot::find(&store, id).map_err(err)?.clone();
        let mut b = bot::Bot::load(&p).map_err(err)?;
        if !b.dismissed.contains(&key) {
            b.dismissed.push(key);
            let cut = b.dismissed.len().saturating_sub(100);
            b.dismissed.drain(..cut);
            b.save(&p).map_err(err)?;
        }
        self.get_bot(&p.id)
    }

    pub fn remove_bot(&self, id: &str) -> Res<()> {
        let p = {
            let store = Projects::load(&project::default_path()).map_err(err)?;
            bot::find(&store, id).map_err(err)?.clone()
        };
        self.remove_bot_on_host(&p);
        self.remove_project(&p.id)?;
        self.sync_host_bots();
        Ok(())
    }

    /// Bots' notifications for the rail's bell: every item kept, newest first, and how many are unread.
    pub fn notifications(&self) -> Res<Value> {
        let store = crate::notifications::Store::load(&crate::notifications::default_path()).map_err(err)?;
        let unread = store.unread();
        let items: Vec<&crate::notifications::Item> = store.items.iter().rev().collect();
        Ok(json!({"items": items, "unread": unread}))
    }

    /// Mark notifications read: `ids`, or every one when `ids` is empty.
    pub fn notifications_read(&self, ids: &[String]) -> Res<()> {
        crate::notifications::Store::update(&crate::notifications::default_path(), |s| {
            s.mark_read(ids);
            Ok(())
        })
        .map_err(err)
    }

    /// The system notifications due now, marked shown, for the window to show. `looking` is the session the person
    /// has on screen in a focused window: its items are marked read and not shown.
    pub fn notifications_due(&self, looking: Option<&str>) -> Res<Vec<crate::notifications::Out>> {
        self.pull_host_notifications();
        let path = crate::notifications::default_path();
        let prefs = DesktopSettings::load(&leeway_core::config::home()).notifications.normalized();
        let now = leeway_core::util::now();
        crate::notifications::Store::update(&path, |s| {
            s.window = now;
            Ok(s.take_due(&prefs, now, |id| looking == Some(id)))
        })
        .map_err(err)
    }

    /// On an SSH host: the notifications its bots sent that the person's computer hasn't had yet, marked had.
    pub fn notifications_take(&self) -> Res<Vec<crate::notifications::Item>> {
        let path = crate::notifications::default_path();
        if !path.exists() {
            return Ok(vec![]);
        }
        crate::notifications::Store::update(&path, |s| Ok(s.take_unrelayed())).map_err(err)
    }
}
