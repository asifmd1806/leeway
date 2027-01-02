//! What the window offers on a reply: its hook stats, forking a session at it, and bookmarks.

use super::*;

impl Backend {
    /// The hooks that ran in the turn that ended with the reply whose key is `reply_key` (see
    /// [`leeway_core::hooks::reply_key`]). `found` is false for a reply from before hook stats were kept.
    pub fn hook_stats(&self, session_id: &str, reply_key: &str) -> Res<HookStatsReply> {
        if let Some(key) = self.session_on_host(session_id) {
            let args = json!({"session_id": session_id, "reply_key": reply_key});
            let mut reply: HookStatsReply = on_host::typed(self.host_call(&key, "hook_stats", args))?;
            reply.runs = reply.runs.iter().map(crate::tool_view::hook_run).collect();
            return Ok(reply);
        }
        let session = Session::find(&Session::root(), session_id.trim()).map_err(err)?;
        Ok(match session.hook_stats(reply_key.trim()) {
            Some((stats, at)) => HookStatsReply {
                found: true,
                recorded: Some(at),
                rows: stats.rows,
                runs: session.hook_runs_of(reply_key.trim()).iter().map(crate::tool_view::hook_run).collect(),
            },
            None => HookStatsReply { found: false, recorded: None, rows: vec![], runs: vec![] },
        })
    }

    /// Fork a session at a reply: a new session with the conversation up to and including that turn, opened in place
    /// of the current one. The original session is left as it was.
    pub fn fork_session(&self, session_id: &str, turn: usize, reply_key: &str) -> Res<Opened> {
        self.not_busy()?;
        let root = Session::root();
        let session = Session::find(&root, session_id.trim()).map_err(err)?;
        let items = leeway_core::agent::parse_transcript(&std::fs::read(session.transcript_path()).map_err(err)?)?;
        let cut = crate::history::fork_point(&items, turn, reply_key.trim()).ok_or(
            "that reply is no longer in the session's context (compaction folded it into a summary), so the \
             session can't be forked there; fork from a later reply",
        )?;
        let fork = session.fork_at(&root, cut).map_err(err)?;
        crate::worktrees::fork(&fork).map_err(err)?;
        let id = fork.load_meta().map_err(err)?.session_id;
        self.resume_session(&id)
    }

    /// Fork a session just before one of the person's messages: a new session holding the conversation as it stood
    /// when they sent it, opened in place of the current one, for them to send the message again, changed (the window
    /// puts it back in the message box). `message` counts their messages from 0 and `text` is the one shown, which
    /// picks the right message when compaction has folded earlier ones away. The original session is left as it was.
    pub fn fork_before_message(&self, session_id: &str, message: usize, text: &str) -> Res<Opened> {
        self.not_busy()?;
        let root = Session::root();
        let session = Session::find(&root, session_id.trim()).map_err(err)?;
        let items = session.items().map_err(err)?;
        let at = crate::history::message_point(&items, message, text).ok_or(
            "that message is no longer in the session's context (compaction folded it into a summary), so the \
             session can't be forked there; fork from a later message",
        )?;
        let fork = session.fork_at(&root, at).map_err(err)?;
        crate::worktrees::fork(&fork).map_err(err)?;
        let id = fork.load_meta().map_err(err)?.session_id;
        self.resume_session(&id)
    }

    /// Go on in a copy of a session: the whole conversation, in a new session opened in place of the current one (the
    /// `/fork` command). The original session is left as it was.
    pub fn fork_copy(&self, session_id: &str) -> Res<Opened> {
        self.not_busy()?;
        let root = Session::root();
        let session = Session::find(&root, session_id.trim()).map_err(err)?;
        let n = session.items().map_err(err)?.len();
        let fork = session.fork_at(&root, n).map_err(err)?;
        crate::worktrees::fork(&fork).map_err(err)?;
        let id = fork.load_meta().map_err(err)?.session_id;
        self.resume_session(&id)
    }

    /// A fork is refused while a turn runs in the open session: the transcript is still being written.
    pub(super) fn not_busy(&self) -> Res<()> {
        if let Some(open) = self.pool.open().as_ref() {
            if open.shared.busy.load(Ordering::SeqCst) {
                return Err("a turn is still running; wait for it or press Stop, then fork".into());
            }
        }
        Ok(())
    }

    /// Every bookmark, newest first, with its session's title and project when the session is still there. A chat on
    /// an SSH host is looked up on the host while it is connected, and waits for it otherwise.
    pub fn list_bookmarks(&self) -> Res<Vec<BookmarkRow>> {
        let store = Bookmarks::load(&bookmarks::default_path()).map_err(err)?;
        let root = Session::root();
        let here: Vec<Option<_>> = store
            .bookmarks
            .iter()
            .map(|b| Session::find_exact(&root, &b.session_id).and_then(|s| s.load_meta().ok()))
            .collect();
        let on_hosts = if here.iter().any(Option::is_none) {
            let q = SessionQuery {
                include_archived: true,
                include_threads: true,
                limit: Some(100_000),
                ..SessionQuery::default()
            };
            // A stored bookmark is an explicit reference, not a default roster entry.
            // Resolve it on its known host even for a retained direct Project.
            let projects = Projects::load(&project::default_path()).map_err(err)?;
            self.host_sessions_for_projects(&q, Some(&projects.projects))
        } else {
            Vec::new()
        };
        let connected = self.hosts.relays();
        let mut rows: Vec<BookmarkRow> = store
            .bookmarks
            .into_iter()
            .zip(here)
            .map(|(b, meta)| {
                let (exists, title, project, space, waiting_for) = match meta {
                    Some(m) => (true, m.title, m.project, m.space, None),
                    None => match on_hosts.iter().find(|r| r.id == b.session_id) {
                        Some(r) => (true, r.title.clone(), r.project.clone(), r.space.clone(), None),
                        None => {
                            let offline = b.host.clone().filter(|k| !connected.iter().any(|(c, _)| c == k));
                            (false, None, None, None, offline)
                        }
                    },
                };
                BookmarkRow { exists, title, project, space, waiting_for, bookmark: b }
            })
            .collect();
        rows.sort_by(|a, b| b.bookmark.created.partial_cmp(&a.bookmark.created).unwrap_or(std::cmp::Ordering::Equal));
        Ok(rows)
    }

    /// Bookmark a reply: `text` is the reply, `message` the message it answers, `turn` which turn of the session.
    pub fn add_bookmark(&self, session_id: &str, turn: usize, text: &str, message: &str) -> Res<Bookmark> {
        let _held = self.bookmarks.lock().map_err(err)?;
        let path = bookmarks::default_path();
        let mut store = Bookmarks::load(&path).map_err(err)?;
        let mut b = store.add(session_id, turn, text, message).map_err(err)?;
        if let Some(key) = self.session_on_host(session_id) {
            b.host = Some(key);
            if let Some(kept) = store.bookmarks.iter_mut().find(|k| k.id == b.id) {
                kept.host = b.host.clone();
            }
        }
        store.save(&path).map_err(err)?;
        Ok(b)
    }

    /// Take a bookmark off. Returns whether there was one.
    pub fn remove_bookmark(&self, id: &str) -> Res<bool> {
        let _held = self.bookmarks.lock().map_err(err)?;
        let path = bookmarks::default_path();
        let mut store = Bookmarks::load(&path).map_err(err)?;
        let gone = store.remove(id);
        if gone {
            store.save(&path).map_err(err)?;
        }
        Ok(gone)
    }
}
