//! Undo and rewind: the checkpoint before each message, and going back to one.

use super::*;

impl Agent {
    /// Save the transcript (and, when on, the working directory) before the person's message `text`.
    pub(super) fn checkpoint(&mut self, text: &str) {
        let snapshot = if self.config.undo_files && self.snapshots_off.is_none() {
            match crate::undo::unsuitable(&self.workdir) {
                Some(why) => {
                    self.snapshots_off = Some(why);
                    None
                }
                None => match crate::undo::Snapshots::new(&self.session.state_dir(), &self.workdir)
                    .take(&format!("before message: {}", text.chars().take(60).collect::<String>()))
                {
                    Ok(c) => Some(c),
                    Err(e) => {
                        self.session.journal("snapshot_error", json!({"error": e.to_string()}));
                        None
                    }
                },
            }
        } else {
            None
        };
        let cp = crate::undo::Checkpoint {
            text: text.to_string(),
            items: self.items.clone(),
            snapshot,
            time: now(),
            plan: self.plan(),
        };
        if let Err(e) = crate::undo::Checkpoints::new(&self.session.state_dir()).push(&cp) {
            self.session.journal("checkpoint_error", json!({"error": e.to_string()}));
        }
    }

    /// How many messages can be undone.
    pub fn undo_depth(&self) -> usize {
        crate::undo::Checkpoints::new(&self.session.state_dir()).len()
    }

    /// Go back to before the person's last message: the transcript as it was and, when a snapshot was taken, the
    /// files of the working directory as they were. Returns None when there is nothing to undo.
    pub fn undo(&mut self) -> anyhow::Result<Option<Undone>> {
        let Some(cp) = crate::undo::Checkpoints::new(&self.session.state_dir()).pop()? else { return Ok(None) };
        self.go_back(cp).map(Some)
    }

    /// Go back to just before the person's message at `point` in the transcript (an index into its items), to send
    /// it again changed: the transcript, and the files as they were before it when the undo history has them. The
    /// message's own checkpoint is used: the one saved for that message's text with the transcript cut there, else
    /// the newest one for that text (compaction shortens the transcript). With none, the transcript is cut at
    /// `point` and the files stay as they are (`files_note` says so).
    pub fn rewind(&mut self, point: usize) -> anyhow::Result<Undone> {
        let Some(item) = self.items.get(point).filter(|i| i.is_message()) else {
            anyhow::bail!("there is no message of yours at that place in the conversation");
        };
        let text = crate::session::message_text(item);
        let cps = crate::undo::Checkpoints::new(&self.session.state_dir());
        let mut exact = None;
        let mut same_text = None;
        let mut back = 0;
        while let Some(cp) = cps.get(back)? {
            if cp.text.trim() == text.trim() {
                if cp.items.len() == point {
                    exact = Some(back);
                    break;
                }
                same_text.get_or_insert(back);
            }
            if cp.items.len() < point {
                break;
            }
            back += 1;
        }
        if let Some(back) = exact.or(same_text) {
            for _ in 0..back {
                cps.pop()?;
            }
            let cp = cps.pop()?.expect("the checkpoint was just read");
            return self.go_back(cp);
        }
        // No checkpoint for it (a fork, or a session from before undo): cut the transcript, and drop the
        // checkpoints of the messages after it.
        while cps.get(0)?.is_some_and(|cp| cp.items.len() > point) {
            cps.pop()?;
        }
        if self.task_eligible() {
            crate::thread::invalidate_task_outcome(&self.session)?;
        }
        let tools_ran = self.items[point..].iter().any(|i| matches!(i, Item::ToolCall { .. }));
        self.items.truncate(point);
        self.notes.clear();
        self.edited_pending = false;
        self.save_transcript(true)?;
        if self.items.is_empty() {
            let _ = std::fs::remove_file(self.session.last_good_path());
        }
        self.session.journal("rewind", json!({"message": text, "items": self.items.len(), "files": false}));
        self.save_meta();
        // Only tools change files: with none run since, there is nothing to put back.
        let files_note = tools_ran.then(|| {
            "files the agent changed after that message were not put back: the undo history has no copy of them"
                .to_string()
        });
        Ok(Undone { text, files: None, files_note })
    }

    /// Put the transcript, the plan and (when a snapshot was taken) the files back as `cp` saved them.
    pub(super) fn go_back(&mut self, cp: crate::undo::Checkpoint) -> anyhow::Result<Undone> {
        if self.task_eligible() {
            crate::thread::invalidate_task_outcome(&self.session)?;
        }
        let mut files = None;
        let mut files_note = self.snapshots_off.clone().map(|why| format!("files were not restored: {why}"));
        if let Some(commit) = &cp.snapshot {
            let snaps = crate::undo::Snapshots::new(&self.session.state_dir(), &self.workdir);
            match snaps.changed_since(commit).and_then(|changed| snaps.restore(commit).map(|before| (changed, before)))
            {
                Ok((changed, before)) => {
                    self.session.journal(
                        "undo_files",
                        json!({"restored_to": commit, "saved_before": before, "files": changed}),
                    );
                    files = Some(changed);
                }
                Err(e) => files_note = Some(format!("files were not restored: {e}")),
            }
        } else if files_note.is_none() && self.config.undo_files {
            files_note = Some("files were not restored: no snapshot was taken for that message".into());
        }
        self.items = cp.items;
        self.notes.clear();
        self.edited_pending = false;
        self.plan_unseen = false;
        self.plan_idle = 0;
        if let Err(e) = crate::plan::Plan::store(&self.session.dir, cp.plan.as_ref()) {
            self.session.journal("plan_error", json!({"error": e.to_string()}));
        }
        self.observe(Event::Plan { plan: self.plan() });
        self.save_transcript(true)?;
        if self.items.is_empty() {
            let _ = std::fs::remove_file(self.session.last_good_path());
        }
        self.session.journal("undo", json!({"message": cp.text, "items": self.items.len()}));
        self.save_meta();
        Ok(Undone { text: cp.text, files, files_note })
    }
}
