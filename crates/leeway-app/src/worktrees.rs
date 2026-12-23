//! Sessions' git worktrees, which they make with the Dev workbench's `git_create_worktree` (see
//! [`leeway_core::worktree`]), kept in the folder Settings > Session names: the folders a session in one shows, its
//! cleanup when archived, and bringing it back when it opens.

use crate::settings::DesktopSettings;
use anyhow::Context;
use leeway_core::session::Session;
use leeway_core::worktree::{self, Worktree};
use leeway_core::Config;
use std::path::{Path, PathBuf};

/// The worktrees folder: the setting, or `~/.leeway/worktrees`.
pub fn root() -> PathBuf {
    let s = DesktopSettings::load(&leeway_core::config::home());
    worktree::root_of(s.session.worktrees.as_deref())
}

/// The folders a session's panels show besides its working folder: its source folders and, for a session in a
/// worktree, the repository's own checkout (where its branch is merged).
pub fn folders(config: &Config) -> Vec<PathBuf> {
    let mut out = config.source_dirs.clone();
    if let Some(w) = &config.worktree {
        if !out.contains(&w.repo) {
            out.push(w.repo.clone());
        }
    }
    out
}

/// The worktree session `session` made, if it made one (a thread working in its session's has none of its own).
pub fn of(session: &Session) -> Option<Worktree> {
    let config: Config = serde_json::from_slice(&std::fs::read(session.config_path()).ok()?).ok()?;
    let id = session.load_meta().ok()?.session_id;
    config.worktree.filter(|w| w.made_by(&id))
}

/// Take away the worktrees of archived sessions that have nothing to lose: no changes left uncommitted and no
/// commits the branch they were made from doesn't have. Others are kept. A session brought back gets its worktree
/// again when it opens (see [`restore`]).
pub fn tidy(sessions: Vec<Session>) {
    if sessions.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for s in sessions {
            if s.is_running() {
                continue;
            }
            let Some(w) = of(&s) else { continue };
            match w.unsaved() {
                Ok(u) if u.is_empty() => {
                    if let Err(e) = worktree::discard(&w) {
                        tracing::warn!("could not remove the worktree {}: {e:#}", w.checkout.display());
                    }
                }
                Ok(_) => {}
                Err(e) => tracing::warn!("could not check the worktree {}: {e:#}", w.checkout.display()),
            }
        }
    });
}

/// Before a session opens: its worktree made again when it was taken away (see [`Worktree::restore`]).
pub fn restore(config: &Config) -> anyhow::Result<()> {
    match &config.worktree {
        Some(w) => w.restore().context("could not bring back the session's worktree"),
        None => Ok(()),
    }
}

/// Take away the worktree `config` names, whatever is in it.
pub fn discard(config: &Config) {
    if let Some(w) = &config.worktree {
        if let Err(e) = worktree::discard(w) {
            tracing::warn!("could not remove the worktree {}: {e:#}", w.checkout.display());
        }
    }
}

/// A fork of a session that worked in a worktree gets one of its own, made from the first one's branch, so the two
/// don't write over each other. Its config and its working folder move there.
pub fn fork(session: &Session) -> anyhow::Result<()> {
    fork_in(session, &root())
}

fn fork_in(session: &Session, root: &Path) -> anyhow::Result<()> {
    let path = session.config_path();
    let mut config: Config = serde_json::from_slice(&std::fs::read(&path)?)?;
    let Some(first) = config.worktree.clone() else {
        return Ok(());
    };
    let mut meta = session.load_meta()?;
    let branch = format!("{}-fork-{}", first.branch, meta.session_id);
    let dir = first.scope.as_ref().map(|s| first.repo.join(s)).unwrap_or_else(|| first.repo.clone());
    let scoped = first.scope.is_some();
    let Some((w, _)) = worktree::make_scoped(&dir, root, &meta.session_id, &branch, Some(&first.branch), scoped)
        .context("could not make the fork's worktree")?
    else {
        return Ok(());
    };
    let moved = |p: &Path| moved(&first, &w, p);
    let workdir = moved(config.workdir.as_deref().unwrap_or(&meta.cwd));
    config.source_dirs = config.source_dirs.iter().map(|d| moved(d)).collect();
    config.workdir = Some(workdir.clone());
    config.worktree = Some(w);
    std::fs::write(&path, serde_json::to_string_pretty(&config)?)?;
    meta.cwd = workdir;
    session.save_meta(&meta)?;
    Ok(())
}

/// `p`, a folder in worktree `from`, as the same folder in worktree `to`; any other folder as it is.
fn moved(from: &Worktree, to: &Worktree, p: &Path) -> PathBuf {
    match p.strip_prefix(&from.checkout) {
        Ok(rel) => to.checkout.join(rel),
        Err(_) => p.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn repo() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        let run =
            |args: &[&str]| assert!(Command::new("git").arg("-C").arg(t.path()).args(args).status().unwrap().success());
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.email", "a@b.c"]);
        run(&["config", "user.name", "A"]);
        std::fs::write(t.path().join("a.txt"), "a").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "first"]);
        t
    }

    #[test]
    fn a_fork_gets_its_own_worktree_and_an_archived_one_comes_back() {
        let r = repo();
        let root = tempfile::tempdir().unwrap();
        let sessions = tempfile::tempdir().unwrap();
        let id = "20261222-000000-aaaaaa";
        let (w, dir) = worktree::make_on(r.path(), root.path(), id, "fix/one", None).unwrap().unwrap();
        let config = Config {
            source_dirs: vec![w.checkout.clone(), PathBuf::from("/other")],
            workdir: Some(dir.clone()),
            worktree: Some(w.clone()),
            ..Config::default()
        };
        assert_eq!(folders(&config), vec![w.checkout.clone(), PathBuf::from("/other"), w.repo.clone()]);

        let s = Session::create_as(sessions.path(), id, &dir, &config, true).unwrap();
        let fork = s.fork_at(sessions.path(), 0).unwrap();
        fork_in(&fork, root.path()).unwrap();
        let theirs: Config = serde_json::from_slice(&std::fs::read(fork.config_path()).unwrap()).unwrap();
        let fw = theirs.worktree.unwrap();
        assert_ne!(fw.checkout, w.checkout);
        assert_eq!(fw.from.as_deref(), Some("fix/one"));
        assert_eq!(fork.load_meta().unwrap().cwd, fw.checkout);
        assert_eq!(theirs.source_dirs, vec![fw.checkout.clone(), PathBuf::from("/other")]);
        // Each owns its own.
        assert_eq!(of(&s).map(|w| w.branch), Some("fix/one".to_string()));
        assert_eq!(of(&fork).map(|w| w.branch), Some(fw.branch.clone()));

        discard(&config);
        assert!(!w.checkout.exists());
        restore(&config).unwrap();
        assert!(w.checkout.is_dir());
    }
}
