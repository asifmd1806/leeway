//! The person's chats by id: the sidebar's list, archiving, renaming, pinning and deleting them, what the window has
//! seen, and a chat open in the side panel beside the main one (reading it, sending to it, stopping its turn).

use super::*;
use leeway_core::util::flatten_whitespace;

/// How often [`Backend::record_turns`] looks at the turns running.
const TURNS_LOOK: Duration = Duration::from_secs(3);

/// Write the record of `turns`, or remove it when there are none.
fn write_turns(file: &Path, turns: &[Value]) -> std::io::Result<()> {
    if turns.is_empty() {
        return match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let partial = file.with_extension("json.new");
    std::fs::write(&partial, json!({ "turns": turns }).to_string())?;
    std::fs::rename(&partial, file)
}

fn session_archived(projects: &Projects, spaces: &leeway_core::space::Spaces, m: &leeway_core::session::Meta) -> bool {
    if m.space.is_some() { spaces.is_archived(&m.session_id) } else { projects.is_archived(&m.session_id) }
}

fn session_pinned(projects: &Projects, spaces: &leeway_core::space::Spaces, m: &leeway_core::session::Meta) -> bool {
    if m.space.is_some() { spaces.is_pinned(&m.session_id) } else { projects.is_pinned(&m.session_id) }
}

impl Backend {
    /// Sessions, newest first: those started in `workdir`, or all of them.
    pub fn list_sessions(&self, workdir: Option<String>, limit: Option<usize>) -> Vec<SessionRow> {
        self.query_sessions(SessionQuery { workdir, limit, ..SessionQuery::default() })
    }

    /// Sessions as `q` asks, pinned ones first, then newest first: archived ones are left out unless asked for.
    pub fn query_sessions(&self, q: SessionQuery) -> Vec<SessionRow> {
        if q.project.is_some() && q.space.is_some() {
            return vec![];
        }
        let on_hosts = if q.space.is_some() { vec![] } else { self.host_sessions(&q) };
        let want = q.workdir.filter(|w| !w.trim().is_empty()).map(PathBuf::from).map(|p| p.canonicalize().unwrap_or(p));
        let store = Projects::load(&project::default_path()).unwrap_or_default();
        let spaces = leeway_core::space::Spaces::load(&leeway_core::space::default_path()).unwrap_or_default();
        let mut found: Vec<_> = Session::list(&Session::root())
            .into_iter()
            .filter(|(_, m)| want.as_ref().is_none_or(|w| &m.cwd == w || m.worktree_of.as_ref() == Some(w)))
            .filter(|(_, m)| q.project.as_ref().is_none_or(|p| m.project.as_ref() == Some(p) && m.space.is_none()))
            .filter(|(_, m)| q.space.as_ref().is_none_or(|s| m.space.as_ref() == Some(s) && m.project.is_none()))
            .filter(|(_, m)| {
                if let Some(id) = q.project.as_deref() {
                    // Explicit legacy API may still address its own project. Global UI listing never adopts it.
                    store.get(id).is_some()
                } else {
                    worker::active_owner(m, &store, &spaces)
                }
            })
            .filter(|(_, m)| q.include_archived || !session_archived(&store, &spaces, m))
            .filter(|(_, m)| q.include_threads || m.thread_of.is_none())
            .collect();
        // Pinned sessions first; each part stays newest first (the sort is stable).
        found.sort_by_key(|(_, m)| !session_pinned(&store, &spaces, m));
        let here: Vec<SessionRow> = found
            .into_iter()
            .take(q.limit.unwrap_or(200))
            .map(|(s, m)| SessionRow {
                threads: leeway_core::thread::Links::load(&s.dir).threads.len(),
                waiting: s.waiting().is_some() || leeway_core::thread::list(&s.dir).iter().any(|t| t.waiting.is_some()),
                running: s.is_running(),
                unseen: s.unseen(&m),
                archived: session_archived(&store, &spaces, &m),
                pinned: session_pinned(&store, &spaces, &m),
                view: if m.space.is_some() { spaces.view_of(&m.session_id) } else { store.view_of(&m.session_id) }.map(str::to_string),
                id: m.session_id,
                title: m.title,
                status: m.status,
                turns: m.meter.turn,
                cost: m.meter.cost_known.then_some(m.meter.cost_usd),
                cwd: m.cwd.display().to_string(),
                updated: m.updated,
                project: m.project,
                space: m.space,
                schedule: m.schedule,
                forked_from: m.forked_from,
            })
            .collect();
        if on_hosts.is_empty() {
            return here;
        }
        // The hosts' sessions go among this computer's: pinned first, then newest first.
        let mut all: Vec<SessionRow> = here.into_iter().chain(on_hosts.into_iter().filter(|row| {
            row.space.is_none() && match row.project.as_deref() {
                Some(id) if q.project.as_deref() == Some(id) => store.get(id).is_some(),
                Some(id) => q.project.is_none() && store.get(id).is_some_and(|p| p.is_bot()),
                None => q.project.is_none(),
            }
        })).collect();
        all.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.updated.total_cmp(&a.updated)));
        all.truncate(q.limit.unwrap_or(200));
        all
    }

    /// Archive or bring back several sessions. Returns how many changed; ids that match no session are skipped.
    pub fn archive_sessions(&self, ids: &[String], archived: bool) -> Res<usize> {
        let root = Session::root();
        let spaces = leeway_core::space::Spaces::load(&leeway_core::space::default_path()).map_err(err)?;
        let metas: Vec<_> = ids.iter()
            .filter_map(|id| Session::find(&root, id.trim()).ok())
            .filter_map(|s| s.load_meta().ok())
            .filter(|m| worker::require_active_owner(m).is_ok() && (!archived || m.space.is_none() || !spaces.is_primary(&m.session_id)))
            .collect();
        let (space, other): (Vec<_>, Vec<_>) = metas.iter().partition(|m| m.space.is_some());
        let n = if space.is_empty() { 0 } else {
            self.with_spaces(|s| Ok(s.set_archived(space.iter().map(|m| m.session_id.as_str()), archived)))?
        } + if other.is_empty() { 0 } else {
            self.with_projects(|s| Ok(s.set_archived(other.iter().map(|m| m.session_id.as_str()), archived)))?
        };
        if archived {
            tidy(&metas.into_iter().map(|m| m.session_id).collect::<Vec<_>>());
        }
        Ok(n)
    }

    /// Delete several sessions for good, one by one as `delete_session` does; a session that can't be deleted (a
    /// turn still running in it, say) is listed with why, and the rest are still deleted.
    pub fn delete_sessions(&self, ids: &[String]) -> Res<Deleted> {
        let mut out = Deleted::default();
        for id in ids {
            match self.delete_session(id) {
                Ok(()) => out.deleted.push(id.clone()),
                Err(e) => out.failed.push((id.clone(), e)),
            }
        }
        Ok(out)
    }

    pub(super) fn open_session_id(&self) -> Option<String> {
        let open = self.pool.open();
        let id = open.as_ref()?.shared.session_id.lock().ok()?.clone();
        id
    }

    /// Archive sessions with no activity for `days` days, other than the open one. 0 archives nothing. Returns how
    /// many were archived. A session brought back from the archive is archived again only after another quiet spell,
    /// because opening it counts as activity.
    pub fn archive_inactive(&self, days: u32) -> Res<usize> {
        if days == 0 {
            return Ok(0);
        }
        let cutoff = leeway_core::util::now() - f64::from(days) * 86_400.0;
        let open = self.open_session_id();
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let spaces = leeway_core::space::Spaces::load(&leeway_core::space::default_path()).map_err(err)?;
        let ids: Vec<String> = Session::list(&Session::root()).into_iter()
            .filter(|(_, m)| worker::active_owner(m, &store, &spaces) &&
                m.updated < cutoff && Some(&m.session_id) != open.as_ref() && !spaces.is_primary(&m.session_id))
            .map(|(_, m)| m.session_id)
            .collect();
        self.archive_sessions(&ids, true)
    }

    /// Archive a session, or bring it back.
    pub fn archive_session(&self, id: &str, archived: bool) -> Res<bool> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "archive_session", json!({"id": id, "archived": archived})));
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let m = session.load_meta().map_err(err)?;
        worker::require_active_owner(&m).map_err(err)?;
        let sid = &m.session_id;
        let changed = if m.space.is_some() {
            self.with_spaces(|s| {
                anyhow::ensure!(!archived || !s.is_primary(sid), "the Space's Primary conversation cannot be archived");
                Ok(s.set_archived([sid.as_str()], archived) > 0)
            })?
        } else {
            self.with_projects(|s| Ok(s.set_archived([sid.as_str()], archived) > 0))?
        };
        if archived {
            crate::worktrees::tidy(vec![session]);
        }
        Ok(changed)
    }

    /// What deleting session `id` would lose with its worktree: its branch, the files changed and not committed
    /// there, and the commits not merged. None: it has no worktree of its own, or nothing would be lost.
    pub fn worktree_unsaved(&self, id: &str) -> Res<Value> {
        if let Some(key) = self.session_on_host(id) {
            return self.host_call(&key, "worktree_unsaved", json!({"id": id}));
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let Some(w) = crate::worktrees::of(&session) else { return Ok(Value::Null) };
        let u = w.unsaved().map_err(err)?;
        Ok(if u.is_empty() {
            Value::Null
        } else {
            json!({"branch": w.branch, "changes": u.changes, "commits": u.commits})
        })
    }

    /// Give a session a title of the person's own. It replaces the stand-in or the model's title and is never
    /// replaced by a generated one; an open session keeps it too, also when renamed mid-turn. Returns the title as
    /// kept (spaces tidied).
    pub fn rename_session(&self, id: &str, title: &str) -> Res<String> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "rename_session", json!({"id": id, "title": title})));
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let meta = session.rename(title).map_err(err)?;
        Ok(meta.title.unwrap_or_default())
    }

    /// Pin a session to the top of the lists, or unpin it.
    pub fn pin_session(&self, id: &str, pinned: bool) -> Res<bool> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "pin_session", json!({"id": id, "pinned": pinned})));
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let m = session.load_meta().map_err(err)?;
        worker::require_active_owner(&m).map_err(err)?;
        if m.space.is_some() {
            self.with_spaces(|s| Ok(s.set_pinned(&m.session_id, pinned)))
        } else {
            self.with_projects(|s| Ok(s.set_pinned(&m.session_id, pinned)))
        }
    }

    /// Keep a transcript view (`normal`, `thinking` or `verbose`) for one session; None or `default` goes back to
    /// the default in Settings > Session.
    pub fn set_session_view(&self, id: &str, view: Option<&str>) -> Res<()> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "set_session_view", json!({"id": id, "view": view})));
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let m = session.load_meta().map_err(err)?;
        worker::require_active_owner(&m).map_err(err)?;
        let view = view.filter(|v| !v.is_empty() && *v != "default");
        if m.space.is_some() { self.with_spaces(|s| s.set_view(&m.session_id, view)) }
        else { self.with_projects(|s| s.set_view(&m.session_id, view)) }
    }

    /// The ids of the sessions with a turn running now, whoever runs them: the window polls this to notice runs it
    /// didn't start (and their ends) without reading every session's details.
    pub fn running_sessions(&self) -> Vec<String> {
        let mut ids = Session::running(&Session::root());
        ids.extend(self.host_running());
        ids
    }

    /// Window `view` closed (see [`crate::pool::with_view`]): what it had open runs on in the background while a turn
    /// runs there, and the SSH hosts let go of what it had open on them.
    pub fn forget_view(&self, view: &str) {
        self.pool.forget_view(view);
        self.on_host.forget_view(view);
        for (_, relay) in self.hosts.relays() {
            let view = crate::remote::host_view(view);
            std::thread::spawn(move || {
                let _ = relay.call("view_closed", json!({ "view": view }), Duration::from_secs(10));
            });
        }
    }

    /// Keep the sessions with a turn running here in `file`, looking every few seconds, so that the program that
    /// runs this backend next can carry them on if this one ends before they finish (see [`Backend::carry_on_from`]).
    /// Turns handed over ([`Backend::hand_over`]) stay in it.
    pub fn record_turns(self: &Arc<Self>, file: PathBuf) {
        *self.turns_file.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
        let me = Arc::downgrade(self);
        let _ = std::thread::Builder::new().name("leeway-turns".into()).spawn(move || {
            let mut last = None;
            while let Some(b) = me.upgrade() {
                let turns = b.turns_now();
                let Some(file) = b.turns_file.lock().unwrap_or_else(|e| e.into_inner()).clone() else { break };
                if last.as_ref() != Some(&turns) && write_turns(&file, &turns).is_ok() {
                    last = Some(turns);
                }
                drop(b);
                std::thread::sleep(TURNS_LOOK);
            }
        });
    }

    /// The turns the record holds now: those running, and those handed over.
    fn turns_now(&self) -> Vec<Value> {
        let mut turns = self.pool.running_turns();
        for (s, m) in self.handed.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            if !turns.iter().any(|(t, _)| t == s) {
                turns.push((s.clone(), *m));
            }
        }
        turns.sort_by(|a, b| a.0.cmp(&b.0));
        turns.into_iter().map(|(s, m)| json!({"session": s, "mode": m.as_str()})).collect()
    }

    /// Stop keeping the record, and write it as it stands: the program is about to end, and the next one takes it.
    pub fn last_record(&self) {
        let file = self.turns_file.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(file) = file {
            let _ = write_turns(&file, &self.turns_now());
        }
    }

    /// Hand every turn running here to the program that takes over: each ends before its next model call (or once
    /// the person's yes it waits for is given up), and the record keeps it for that program to carry on. Returns how
    /// many turns were handed that weren't before.
    pub fn hand_over(&self) -> usize {
        let turns = self.pool.hand_over();
        let mut handed = self.handed.lock().unwrap_or_else(|e| e.into_inner());
        let mut new = 0;
        for t in turns {
            if !handed.iter().any(|(s, _)| *s == t.0) {
                handed.push(t);
                new += 1;
            }
        }
        new
    }

    /// Carry on the turns of every record that `kind`'s daemons that no longer run left (see [`crate::turns`]), now
    /// or, with `after_settings`, once the app's settings and keys have come. `running(name)` says whether the daemon
    /// named `name` still runs.
    pub fn carry_on_left_over(&self, kind: &str, running: impl Fn(&str) -> bool, after_settings: bool) {
        let files = crate::turns::left_over(kind, running);
        if files.is_empty() {
            return;
        }
        if after_settings {
            self.carry_on_after_settings(files);
            return;
        }
        for file in files {
            self.carry_on_from(&file);
            crate::turns::done(&file);
        }
    }

    /// Carry on each turn that `file` says was running when the program before this one ended (see
    /// [`Backend::record_turns`]), in the background, with the permission mode it had. Returns how many.
    pub fn carry_on_from(&self, file: &Path) -> usize {
        let Ok(text) = std::fs::read_to_string(file) else { return 0 };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { return 0 };
        let mut n = 0;
        for t in v["turns"].as_array().into_iter().flatten() {
            let Some(session) = t["session"].as_str() else { continue };
            // Missing or retired sessions cannot be resumed, even if a stale turn record exists.
            if Session::find_exact(&Session::root(), session).is_none() {
                continue;
            }
            if let Some(mode) = t["mode"].as_str().and_then(leeway_core::permission::Mode::parse) {
                self.pool.carry_mode(session, mode);
            }
            match self.pool.deliver(session, Cmd::CarryOn) {
                Ok(true) => {
                    tracing::info!(target: "daemon", session, "carrying on a turn that stopped when Leeway ended or was updated");
                    n += 1;
                }
                Ok(false) => {}
                Err(e) => tracing::warn!(target: "daemon", session, "couldn't carry on its turn: {e:#}"),
            }
        }
        n
    }

    /// Carry on the turns `files` recorded once this program has the person's settings and keys (a host daemon gets
    /// them from the app that connects; see [`crate::hostd`]).
    pub fn carry_on_after_settings(&self, files: Vec<PathBuf>) {
        self.carry_on.lock().unwrap_or_else(|e| e.into_inner()).extend(files);
        if self.settings_seen.load(std::sync::atomic::Ordering::SeqCst) {
            self.settings_came();
        }
    }

    /// The app sent its settings and keys: carry on the turns waiting for them, once.
    pub(crate) fn settings_came(&self) {
        self.settings_seen.store(true, std::sync::atomic::Ordering::SeqCst);
        let files = std::mem::take(&mut *self.carry_on.lock().unwrap_or_else(|e| e.into_inner()));
        for file in files {
            self.carry_on_from(&file);
            crate::turns::done(&file);
        }
    }

    /// A connection started using window `view`.
    pub fn use_view(&self, view: &str) {
        self.pool.use_view(view);
    }

    /// A connection stopped using window `view`; how many still use it.
    pub fn leave_view(&self, view: &str) -> usize {
        self.pool.leave_view(view)
    }

    /// How many connections use window `view`.
    pub fn view_users(&self, view: &str) -> usize {
        self.pool.view_users(view)
    }

    /// How many sessions have a turn running in this program (not other programs): a relay whose app has gone
    /// waits for these before it ends (see [`crate::relay::drain`]).
    pub fn turns_running_here(&self) -> usize {
        self.pool.turns_running()
    }

    /// Stop the turns of this program that wait for the person's yes, answering no; returns how many. A relay whose
    /// app has gone does this, since nobody can answer them.
    pub fn stop_waiting_turns(&self) -> usize {
        self.pool.stop_waiting()
    }

    /// The person is looking at the session: a turn that ended before now is no longer news. Kept in the session's
    /// folder (`.state/seen`), so it lasts across restarts and is the same in the desktop app and `leeway serve`.
    pub fn mark_seen(&self, id: &str) -> Res<()> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "mark_seen", json!({"id": id})));
        }
        Session::find(&Session::root(), id.trim()).map_err(err)?.mark_seen().map_err(err)?;
        // What a bot sent from this chat or task is read too.
        let path = crate::notifications::default_path();
        if path.exists() {
            let id = id.trim().to_string();
            let _ = crate::notifications::Store::update(&path, |s| {
                s.mark_session_read(&id);
                Ok(())
            });
        }
        Ok(())
    }

    /// Delete a session for good: its folder (transcript, logs, undo history) and what the app kept about it. The
    /// files the agent changed in the working folder stay as they are. The open session can be deleted when no turn
    /// is running; it is closed first. The window asks before calling this.
    pub fn delete_session(&self, id: &str) -> Res<()> {
        self.delete_session_and(id, false)
    }

    /// Delete a session for good. Its worktree goes with it when nothing would be lost, or when `worktree` says
    /// so (the person chose to remove it); otherwise it is kept, with its branch.
    pub fn delete_session_and(&self, id: &str, worktree: bool) -> Res<()> {
        if let Some(key) = self.session_on_host(id) {
            self.host_call(&key, "delete_session", json!({"id": id, "remove_worktree": worktree}))?;
            self.forget_bot_chat(id.trim());
            self.forget_notifications(id.trim());
            return Ok(());
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let meta = session.load_meta().map_err(err)?;
        worker::require_active_owner(&meta).map_err(err)?;
        let sid = meta.session_id.clone();
        let spaces = leeway_core::space::Spaces::load(&leeway_core::space::default_path()).map_err(err)?;
        if meta.space.is_some() && spaces.is_primary(&sid) {
            return Err("the Space's Primary conversation cannot be deleted while the Space exists".into());
        }
        // Every worker of the session is let go first: the one shown, one in the background (a bot's chat after a
        // routine's report woke it, say) and those let go a moment ago whose threads are still ending. A session
        // just opened may still be starting its agent, which writes into the folder; only once each thread has
        // ended is the folder removed.
        let workers = self.pool.let_go(&sid)?;
        let until = std::time::Instant::now() + Duration::from_secs(60);
        for shared in &workers {
            while !shared.ended.load(Ordering::SeqCst) && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let made = crate::worktrees::of(&session);
        std::fs::remove_dir_all(&session.dir)
            .map_err(|e| format!("could not delete {}: {e}", session.dir.display()))?;
        if let Some(w) = made {
            if worktree || w.unsaved().is_ok_and(|u| u.is_empty()) {
                if let Err(e) = leeway_core::worktree::discard(&w) {
                    tracing::warn!("could not remove the worktree {}: {e:#}", w.checkout.display());
                }
            }
        }
        if meta.space.is_some() {
            self.with_spaces(|s| { s.forget_session(&sid); Ok(()) })?;
        } else {
            self.with_projects(|s| { s.forget_session(&sid); Ok(()) })?;
        }
        self.forget_bot_chat(&sid);
        self.forget_notifications(&sid);
        Ok(())
    }

    /// Drop the bots' notifications from a deleted session (see [`crate::notifications::Store::forget_session`]).
    pub(super) fn forget_notifications(&self, sid: &str) {
        let path = crate::notifications::default_path();
        if !path.exists() {
            return;
        }
        if let Err(e) = crate::notifications::Store::update(&path, |s| Ok(s.forget_session(sid))) {
            tracing::warn!("could not drop the deleted chat's notifications: {e:#}");
        }
    }

    /// A deleted session was a bot's one chat: the bot has no chat now, so the window stops asking for the old one,
    /// and the bot gets a new chat the next time it is opened (see [`Backend::bot_chat`]).
    pub(super) fn forget_bot_chat(&self, sid: &str) {
        let Ok(store) = Projects::load(&project::default_path()) else { return };
        for p in store.projects.iter().filter(|p| p.is_bot()) {
            let Ok(mut b) = bot::Bot::load(p) else { continue };
            if b.chat.as_deref() == Some(sid) {
                b.chat = None;
                if let Err(e) = b.save(p) {
                    tracing::warn!(bot = %p.id, "could not forget the bot's deleted chat: {e:#}");
                }
            }
        }
    }

    /// Session `id` as saved so far, with whether it is at work, for the side panel: reading it doesn't open it or
    /// change which conversation the window shows.
    pub fn read_session(&self, id: &str) -> Res<SessionView> {
        if let Some(key) = self.find_on_host(id) {
            let v =
                self.host_call(&key, "read_session", json!({"id": id})).map_err(|e| on_host::not_reached(&key, e))?;
            // The task's chat is the host's too: its task list and its other tasks are read there.
            if let Some(parent) = v["thread_of"]["id"].as_str() {
                self.on_host.note_session(parent, &key);
            }
            return on_host::typed(Ok(v));
        }
        let session = self.find_here(id)?;
        let meta = session.load_meta().map_err(err)?;
        worker::require_active_owner(&meta).map_err(err)?;
        let items = session.items().map_err(err)?;
        let (mut history, _) = crate::history::entries(&items);
        // Messages sent while the turn runs show at the end until the agent takes them in.
        history.extend(session.sent().into_iter().map(|text| Entry::User { text }));
        let busy = self.pool.live(&meta.session_id).is_some_and(|(_, shared)| shared.busy.load(Ordering::SeqCst))
            || session.is_running();
        // Its model as saved with it (a switch is saved at once), or the settings it was made with.
        let saved: Value =
            std::fs::read(session.config_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let field = |k: &str| saved.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let (provider, model) = (field("provider"), field("model"));
        let cwd =
            saved.get("workdir").and_then(Value::as_str).map(PathBuf::from).unwrap_or_else(|| session.dir.clone());
        Ok(SessionView {
            id: meta.session_id.clone(),
            title: meta.title.clone(),
            history,
            busy,
            waiting: session.waiting().is_some(),
            doing: session.doing(),
            thread_of: ForkParent::of(meta.thread_of.as_deref()),
            project: meta.project.clone(),
            space: meta.space.clone(),
            models: self.model_choices_in(&provider, &model, &cwd, meta.space.as_deref()),
            provider,
            model,
            permission: self.pool.mode_of(&meta.session_id).as_str().to_string(),
            plan: leeway_core::plan::Plan::load(&session.dir),
        })
    }

    /// The side panel's model picker: switch session `id` to `value` ("provider/model") from its next model call on.
    pub fn set_session_model(&self, id: &str, value: &str) -> Res<()> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "set_session_model", json!({"id": id, "model": value})));
        }
        let session = self.find_here(id)?;
        let meta = session.load_meta().map_err(err)?;
        worker::require_active_owner(&meta).map_err(err)?;
        let saved: Value =
            std::fs::read(session.config_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let cwd = saved.get("workdir").and_then(Value::as_str).map(PathBuf::from).unwrap_or_else(|| session.dir.clone());
        let _claim = meta.space.as_deref().map(|id| worker::space_claim(id, false)).transpose().map_err(err)?;
        let switch = self.switch_to_at(value, &cwd, true, meta.space.as_deref())?;
        let sid = meta.session_id;
        if self.pool.live(&sid).is_some_and(|(_, shared)| shared.busy.load(Ordering::SeqCst)) {
            return Err("a turn is still running; wait for it or press Stop".into());
        }
        if !self.pool.deliver(&sid, Cmd::SetModel(switch)).map_err(err)? {
            return Err("That conversation is open in another window or the CLI.".into());
        }
        Ok(())
    }

    /// The side panel's permission picker, for session `id` (see [`Backend::set_permission`]). Returns its mode now.
    pub fn set_session_permission(&self, id: &str, mode: &str) -> Res<String> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "set_session_permission", json!({"id": id, "mode": mode})));
        }
        let m = leeway_core::permission::Mode::parse(mode)
            .ok_or_else(|| format!("unknown permission mode {mode:?}; use auto, bypass or ask"))?;
        let session = self.find_here(id)?;
        let meta = session.load_meta().map_err(err)?;
        worker::require_active_owner(&meta).map_err(err)?;
        self.pool.choose_mode(&session, m).map_err(err)?;
        Ok(self.pool.mode_of(&meta.session_id).as_str().to_string())
    }

    /// The side panel's Edit in place, for session `id` (see [`Backend::edit_message`]).
    pub fn edit_session_message(&self, id: &str, message: usize, text: &str, new_text: &str) -> Res<()> {
        if let Some(key) = self.session_on_host(id) {
            let args = json!({"id": id, "message": message, "text": text, "new_text": new_text});
            return on_host::typed(self.host_call(&key, "edit_session_message", args));
        }
        let new_text = new_text.trim();
        if new_text.is_empty() {
            return Err("the message is empty".into());
        }
        let sid = Session::find(&Session::root(), id.trim()).map_err(err)?.load_meta().map_err(err)?.session_id;
        if self.pool.live(&sid).is_some_and(|(_, shared)| shared.busy.load(Ordering::SeqCst)) {
            return Err("Wait for the turn to finish, or press Stop, then edit.".into());
        }
        let cmd = Cmd::Edit { message, text: text.to_string(), new_text: new_text.to_string() };
        if !self.pool.deliver(&sid, cmd).map_err(err)? {
            return Err("That conversation is open in another window or the CLI.".into());
        }
        Ok(())
    }

    /// Send `text` to session `id` from the side panel, without opening it: it joins a running turn or starts one in
    /// the background, as a thread's messages do. A `spoken` turn (said to a bot from the voice panel) is answered
    /// short, as in talking mode.
    pub fn send_to_session(&self, id: &str, text: &str, spoken: bool) -> Res<()> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(
                &key,
                "send_to_session",
                json!({"id": id, "text": text, "spoken": spoken}),
            ));
        }
        let text = text.trim();
        if text.is_empty() {
            return Err("the message is empty".into());
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let meta = session.load_meta().map_err(err)?;
        let _claim = meta.space.as_deref().map(|id| worker::space_claim(id, false)).transpose().map_err(err)?;
        let sid = meta.session_id;
        if self.voice_typed(&sid, text, true) {
            return Ok(());
        }
        let cmd = if spoken { Cmd::Say(text.to_string()) } else { Cmd::Send(text.to_string()) };
        if !self.pool.deliver(&sid, cmd).map_err(err)? {
            return Err("That conversation is open in another window or the CLI.".into());
        }
        Ok(())
    }

    /// The threads session `id` started, with their state and last report, and the session that started it, for
    /// a thread.
    pub fn session_threads(&self, id: &str) -> Res<SessionThreads> {
        if let Some(key) = self.session_on_host(id) {
            let v = self.host_call(&key, "session_threads", json!({"id": id}))?;
            self.note_threads(&key, &v);
            return on_host::typed(Ok(v));
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let meta = session.load_meta().map_err(err)?;
        Ok(SessionThreads {
            parent: ForkParent::of(meta.thread_of.as_deref()),
            threads: leeway_core::thread::list(&session.dir),
        })
    }

    /// What waits on the person, oldest first: tool calls waiting for a yes in sessions, threads (run by this window
    /// or another) and scheduled runs; threads that finished since the person last opened them, as questions when
    /// their reply ends with one; and schedules whose latest run failed and wasn't opened since. Finished work and
    /// failures older than a week are left out.
    pub fn waiting_on_you(&self) -> Res<Vec<WaitingItem>> {
        let recent = leeway_core::util::now() - RECENT;
        let store = Projects::load(&project::default_path()).unwrap_or_default();
        let spaces = leeway_core::space::Spaces::load(&leeway_core::space::default_path()).unwrap_or_default();
        let mut out = vec![];
        let file = Schedules::load(&sched::default_path()).unwrap_or_default();
        // A routine's session also exposes its live wait for the board. The actual answer belongs to
        // the schedule gate, not the ordinary session IPC; keep precisely that WaitingItem below.
        let scheduled_waits: std::collections::HashSet<&str> = file
            .schedules
            .iter()
            .flat_map(|sch| sch.runs.iter())
            .filter(|r| r.status == "running" && r.waiting.is_some())
            .filter_map(|r| r.session.as_deref())
            .collect();
        for (s, m) in Session::list(&Session::root()) {
            if !worker::active_owner(&m, &store, &spaces) { continue; }
            if let Some(w) = s.waiting() {
                if scheduled_waits.contains(m.session_id.as_str()) {
                    continue;
                }
                out.push(WaitingItem {
                    kind: "approval",
                    session: m.session_id,
                    title: m.title,
                    thread_of: ForkParent::of(m.thread_of.as_deref()),
                    schedule: None,
                    schedule_id: None,
                    tool: w.tool,
                    what: w.what,
                    reason: w.reason,
                    since: w.since,
                });
                continue;
            }
            let Some(parent) = &m.thread_of else { continue };
            if session_archived(&store, &spaces, &m)
                || if m.space.is_some() { spaces.is_archived(parent) } else { store.is_archived(parent) } {
                continue;
            }
            // Explicit task review/input persists until the decision, even after the result is read or old.
            // Legacy threads retain their previous unread and seven-day behavior.
            use leeway_core::thread::{self, TaskOutcome};
            if thread::task_lifecycle_known(&s) {
                if !s.is_running() && thread::State::of(&s, &m) == thread::State::Done && !thread::is_complete(&s, &m) {
                    if let Ok(Some(receipt)) = thread::current_task_outcome(&s) {
                        if receipt.replied_at == m.replied
                            && receipt.completion_error.is_none()
                            && receipt.accepted_at.is_none()
                        {
                            let (kind, reason) = match receipt.outcome {
                                TaskOutcome::Review { reason, .. } => ("review", reason),
                                TaskOutcome::Input { reason } => ("question", reason),
                                _ => continue,
                            };
                            out.push(WaitingItem {
                                kind,
                                thread_of: ForkParent::of(Some(parent)),
                                session: m.session_id,
                                title: m.title,
                                schedule: None,
                                schedule_id: None,
                                tool: String::new(),
                                what: reason,
                                reason: None,
                                since: receipt.at,
                            });
                        }
                    }
                }
                continue; // New lifecycle, including corrupt, reopened, or unknown receipts.
            }
            let Some(replied) = m.replied.filter(|r| *r > recent) else { continue };
            if !s.unseen(&m)
                || leeway_core::thread::State::of(&s, &m) != leeway_core::thread::State::Done
                || leeway_core::thread::is_complete(&s, &m)
            {
                continue;
            }
            let (kind, what) = match &m.asks {
                Some(q) => ("question", q.clone()),
                None => ("review", m.last_reply.as_deref().map(flatten_whitespace).unwrap_or_default()),
            };
            out.push(WaitingItem {
                kind,
                thread_of: ForkParent::of(Some(parent)),
                session: m.session_id,
                title: m.title,
                schedule: None,
                schedule_id: None,
                tool: String::new(),
                what,
                reason: None,
                since: replied,
            });
        }
        let title_of = |sid: &str| {
            Session::find_exact(&Session::root(), sid).and_then(|s| s.load_meta().ok()).and_then(|m| m.title)
        };
        for sch in &file.schedules {
            for r in sch.runs.iter().filter(|r| r.status == "running") {
                let (Some(w), Some(sid)) = (&r.waiting, &r.session) else { continue };
                out.push(WaitingItem {
                    kind: "approval",
                    session: sid.clone(),
                    title: title_of(sid),
                    thread_of: None,
                    schedule: Some(sch.name.clone()),
                    schedule_id: Some(sch.id.clone()),
                    tool: w.tool.clone(),
                    what: w.what.clone(),
                    reason: w.reason.clone(),
                    since: w.since,
                });
            }
            // The latest run that ended: a failure shows until its session is opened or a later run goes well.
            let Some(r) = sch.runs.iter().rev().find(|r| matches!(r.status.as_str(), "done" | "failed" | "stopped"))
            else {
                continue;
            };
            let Some(ended) = r.finished.filter(|f| *f > recent) else { continue };
            let opened = r.session.as_deref().and_then(|sid| Session::find_exact(&Session::root(), sid)?.seen());
            if r.status != "failed" || opened.is_some_and(|o| o >= ended) {
                continue;
            }
            out.push(WaitingItem {
                kind: "failed",
                session: r.session.clone().unwrap_or_default(),
                title: Some(sch.name.clone()),
                thread_of: None,
                schedule: Some(sch.name.clone()),
                schedule_id: Some(sch.id.clone()),
                tool: String::new(),
                what: r.summary.as_deref().map(flatten_whitespace).unwrap_or_else(|| "Failed".into()),
                reason: None,
                since: ended,
            });
        }
        out.sort_by(|a, b| a.since.total_cmp(&b.since));
        Ok(out)
    }

    /// Stop the turn running in session `id`, open in the window or in the background. Returns whether one ran here.
    pub fn stop_session(&self, id: &str) -> Res<bool> {
        if let Some(key) = self.session_on_host(id) {
            return on_host::typed(self.host_call(&key, "stop_session", json!({"id": id})));
        }
        let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
        let sid = session.load_meta().map_err(err)?.session_id;
        Ok(match self.pool.live(&sid) {
            Some((_, shared)) if shared.busy.load(Ordering::SeqCst) => {
                shared.interrupt();
                true
            }
            _ => false,
        })
    }
}

/// How far back finished work and failed runs wait on the person: a week.
const RECENT: f64 = 7.0 * 24.0 * 3600.0;

/// Take away the worktrees of sessions `ids`, just archived, that have nothing to lose (see
/// [`crate::worktrees::tidy`]).
fn tidy(ids: &[String]) {
    let root = Session::root();
    crate::worktrees::tidy(ids.iter().filter_map(|id| Session::find_exact(&root, id)).collect());
}

#[cfg(test)]
mod space_owner_tests {
    use super::*;
    use leeway_core::{project::{Draft, Folder, Kind}, session::Meta, space};

    #[test]
    fn default_visibility_and_preferences_do_not_adopt_legacy_project() {
        let t = tempfile::tempdir().unwrap();
        let mut projects = Projects::default();
        let legacy = projects.create(Draft {
            name: "Legacy".into(), workdir: Some(Folder::local(t.path())), ..Default::default()
        }).unwrap();
        let bot = projects.create(Draft {
            name: "Bot".into(), kind: Kind::Bot, workdir: Some(Folder::local(t.path())), ..Default::default()
        }).unwrap();
        let mut spaces = space::Spaces::default();
        let fresh = spaces.create(space::Draft {
            name: "Fresh".into(), workdir: Some(Folder::local(t.path())), ..Default::default()
        }).unwrap();
        let old = Meta { project: Some(legacy.id), ..Meta::default() };
        let b = Meta { project: Some(bot.id), ..Meta::default() };
        let s = Meta { session_id: "fresh-session".into(), space: Some(fresh.id), ..Meta::default() };
        assert!(!worker::active_owner(&old, &projects, &spaces));
        assert!(worker::active_owner(&b, &projects, &spaces));
        assert!(worker::active_owner(&s, &projects, &spaces));
        assert!(worker::active_owner(&Meta::default(), &projects, &spaces));
        let missing = Meta { space: Some("space-missing".into()), ..Meta::default() };
        assert!(!worker::active_owner(&missing, &projects, &spaces));

        projects.set_archived([s.session_id.as_str()], true);
        projects.set_pinned(&s.session_id, true);
        assert!(!session_archived(&projects, &spaces, &s));
        assert!(!session_pinned(&projects, &spaces, &s));
        spaces.set_archived([s.session_id.as_str()], true);
        spaces.set_pinned(&s.session_id, true);
        assert!(session_archived(&projects, &spaces, &s));
        assert!(session_pinned(&projects, &spaces, &s));
    }
}
