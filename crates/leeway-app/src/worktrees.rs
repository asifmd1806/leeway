//! Where a new session works: a git worktree of its own when its folder is in a git repository (see
//! [`leeway_core::worktree`]), kept in the folder Settings > Session names.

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

/// Put new session `id` in a worktree of its own when `dir` is in a git repository: the config's working folder and
/// its source folders in that repository move into it. Returns the folder the session works in: its place in the
/// worktree, or `dir` as it is.
pub fn place(config: &mut Config, dir: &Path, id: &str) -> anyhow::Result<PathBuf> {
    place_in(config, dir, id, &root())
}

fn place_in(config: &mut Config, dir: &Path, id: &str, root: &Path) -> anyhow::Result<PathBuf> {
    config.worktree = None;
    let Some((w, workdir)) = worktree::make(dir, root, id, None).context("could not make the session's worktree")?
    else {
        return Ok(dir.to_path_buf());
    };
    config.source_dirs = config.source_dirs.iter().map(|d| w.map(d)).collect();
    config.workdir = Some(workdir.clone());
    config.worktree = Some(w);
    Ok(workdir)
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

/// A new interactive session as [`Session::create_as`] makes it (`id` None: a new id), in a worktree of its own when
/// `dir` is in a git repository (see [`place`]).
pub fn create(root: &Path, id: Option<&str>, dir: &Path, config: &mut Config) -> anyhow::Result<Session> {
    let id = id.map(str::to_string).unwrap_or_else(leeway_core::util::new_session_id);
    let dir = place(config, dir, &id)?;
    Session::create_as(root, &id, &dir, config, true).inspect_err(|_| discard(config))
}

/// Take away the worktree of a session that never started (`config` is the one [`place`] filled in).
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
    let Some((w, _)) = worktree::make(&first.repo, root, &meta.session_id, Some(&first.branch))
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
    fn a_session_moves_into_its_worktree_and_a_fork_into_another() {
        let r = repo();
        let root = tempfile::tempdir().unwrap();
        let sessions = tempfile::tempdir().unwrap();
        let mut config =
            Config { source_dirs: vec![r.path().to_path_buf(), PathBuf::from("/other")], ..Config::default() };
        let dir = place_in(&mut config, r.path(), "20261222-000000-aaaaaa", root.path()).unwrap();
        let w = config.worktree.clone().unwrap();
        assert_eq!(dir, w.checkout);
        assert_eq!(config.workdir.as_deref(), Some(dir.as_path()));
        assert_eq!(config.source_dirs, vec![w.checkout.clone(), PathBuf::from("/other")]);

        let s = Session::create_as(sessions.path(), "20261222-000000-aaaaaa", &dir, &config, true).unwrap();
        let fork = s.fork_at(sessions.path(), 0).unwrap();
        fork_in(&fork, root.path()).unwrap();
        let theirs: Config = serde_json::from_slice(&std::fs::read(fork.config_path()).unwrap()).unwrap();
        let fw = theirs.worktree.unwrap();
        assert_ne!(fw.checkout, w.checkout);
        assert_eq!(fw.from.as_deref(), Some(w.branch.as_str()));
        assert_eq!(fork.load_meta().unwrap().cwd, fw.checkout);
        assert_eq!(theirs.source_dirs, vec![fw.checkout.clone(), PathBuf::from("/other")]);

        // The first session made its worktree; the fork made its own.
        assert_eq!(of(&s).map(|w| w.branch), Some(w.branch.clone()));
        assert_eq!(of(&fork).map(|w| w.branch), Some(fw.branch.clone()));

        discard(&config);
        assert!(!w.checkout.exists());
        // Brought back when the session opens again.
        restore(&config).unwrap();
        assert!(w.checkout.is_dir());
    }

    #[test]
    fn a_folder_outside_git_stays_as_it_is() {
        let plain = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        assert_eq!(place_in(&mut config, plain.path(), "s1", root.path()).unwrap(), plain.path());
        assert!(config.worktree.is_none() && config.workdir.is_none());
    }
}
