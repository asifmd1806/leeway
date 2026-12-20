//! Review comments on diffs (docs/review-comments.md): the threads on a diff, adding and changing comments, and
//! sending them to the open session.

use super::*;

impl Backend {
    /// The review store of `workdir`'s repository (one of the open session's folders), or of the session's working
    /// folder; with the session's id and project, which a new thread records.
    pub(super) fn reviews(&self, workdir: Option<&str>) -> Res<(Reviews, Option<String>, Option<String>)> {
        let open = self.pool.open.lock().map_err(err)?;
        let o = open.as_ref().ok_or("no session is open")?;
        let session = o.shared.session_id.lock().map_err(err)?.clone();
        let activity = o.shared.activity.lock().map_err(err)?.clone().unwrap_or(Value::Null);
        let project = activity["session"]["project"]["id"].as_str().map(str::to_string);
        let dir = match workdir.map(str::trim).filter(|w| !w.is_empty()) {
            // Only the session's folders (its working folder and its source folders) or their repositories.
            Some(w) => {
                let dir = check_dir(w)?;
                let root = review::repo_root(&dir);
                let ours = std::iter::once(&o.workdir).chain(o.sources.iter()).any(|f| {
                    let f = f.canonicalize().unwrap_or_else(|_| f.clone());
                    dir.starts_with(&f) || review::repo_root(&f) == root
                });
                if !ours {
                    return Err(format!("{w} is not one of this session's folders"));
                }
                dir
            }
            None => o.workdir.clone(),
        };
        Ok((Reviews::for_folder(&dir), session, project))
    }

    /// The review threads of the repository, each with where it sits in `diff` (the diff it was made on when None).
    pub fn review_threads(
        &self,
        workdir: Option<&str>,
        diff: Option<&DiffRef>,
        include_resolved: bool,
    ) -> Res<ReviewList> {
        let (r, _, _) = self.reviews(workdir)?;
        let threads = r.placed(diff, include_resolved).map_err(err)?;
        Ok(ReviewList {
            repo: r.repo.display().to_string(),
            threads: threads.into_iter().map(|(thread, place)| PlacedThread { thread, place }).collect(),
        })
    }

    /// Start a thread on the lines `anchor` names, with the person's first comment.
    pub fn review_add(&self, workdir: Option<&str>, anchor: Anchor, body: &str) -> Res<Thread> {
        let (r, session, project) = self.reviews(workdir)?;
        r.add(anchor, body, session.as_deref(), project.as_deref()).map_err(err)
    }

    pub fn review_reply(&self, workdir: Option<&str>, thread: &str, body: &str) -> Res<Thread> {
        let (r, _, _) = self.reviews(workdir)?;
        r.reply(thread, Author::User, body, None).map_err(err)
    }

    pub fn review_edit(&self, workdir: Option<&str>, thread: &str, comment: &str, body: &str) -> Res<Thread> {
        let (r, _, _) = self.reviews(workdir)?;
        r.edit(thread, comment, body).map_err(err)
    }

    /// Delete one of the person's comments; None when that was the thread's last and the thread went with it.
    pub fn review_delete(&self, workdir: Option<&str>, thread: &str, comment: &str) -> Res<Option<Thread>> {
        let (r, _, _) = self.reviews(workdir)?;
        r.delete(thread, comment).map_err(err)
    }

    pub fn review_resolve(&self, workdir: Option<&str>, thread: &str, resolved: bool) -> Res<Thread> {
        let (r, _, _) = self.reviews(workdir)?;
        r.resolve(thread, Author::User, resolved, None, None).map_err(err)
    }

    /// Send open threads to the open session as one message: `threads` when given, else the ones with something new
    /// from the person. Returns how many went.
    pub fn review_send(&self, workdir: Option<&str>, threads: Option<&[String]>, diff: Option<&DiffRef>) -> Res<usize> {
        let (r, _, _) = self.reviews(workdir)?;
        let list = r.to_send(threads, diff).map_err(err)?;
        if list.is_empty() {
            return Err("there are no open review comments to send".into());
        }
        let shown = diff.cloned().unwrap_or_else(|| list[0].0.anchor.diff.clone());
        self.send_message(&review::message(&list, &shown), false)?;
        let ids: Vec<String> = list.iter().map(|(t, _)| t.id.clone()).collect();
        r.mark_sent(&ids).map_err(err)?;
        Ok(ids.len())
    }
}
