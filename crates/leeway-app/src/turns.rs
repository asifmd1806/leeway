//! Turns that a daemon was running when it ended, carried on by the next one. A daemon ([`crate::daemon`] on this
//! computer, [`crate::hostd`] on an SSH host) keeps the sessions with a turn running in `~/.leeway/turns/KIND-NAME.json`
//! ([`crate::backend::Backend::record_turns`]); one that ends with turns running (the computer restarted, or it was
//! ended) leaves them there. The next daemon to start takes over every such file whose daemon no longer runs, its own
//! name's included, and carries each turn on ([`crate::backend::Backend::carry_on_from`]).

use std::path::{Path, PathBuf};

fn dir() -> PathBuf {
    leeway_core::config::home().join("turns")
}

/// Where the daemon of `kind` (`app`, `host`) named `name` (its build or version) keeps its running turns.
pub fn file(kind: &str, name: &str) -> PathBuf {
    file_in(&dir(), kind, name)
}

fn file_in(d: &Path, kind: &str, name: &str) -> PathBuf {
    let _ = std::fs::create_dir_all(d);
    d.join(format!("{kind}-{name}.json"))
}

/// Take over the records of daemons of `kind` that no longer run (`running(name)` says whether one does; this
/// daemon's own name counts as ended, since it has just started): each is renamed so no other daemon takes it, and
/// the new paths are returned, to carry on and then remove ([`done`]).
pub fn left_over(kind: &str, running: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    left_over_in(&dir(), kind, running)
}

fn left_over_in(d: &Path, kind: &str, running: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let prefix = format!("{kind}-");
    let mut out = Vec::new();
    for entry in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        let Some(build) = name.strip_prefix(&prefix).and_then(|n| n.strip_suffix(".json")) else { continue };
        if running(build) {
            continue;
        }
        let taken = path.with_extension(format!("{}.carry", std::process::id()));
        if std::fs::rename(&path, &taken).is_ok() {
            out.push(taken);
        }
    }
    out
}

/// A record taken over is carried on.
pub fn done(path: &Path) {
    let _ = std::fs::remove_file(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_records_of_daemons_that_ended_are_taken() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        std::fs::write(file_in(d, "app", "a"), "{}").unwrap();
        std::fs::write(file_in(d, "app", "b"), "{}").unwrap();
        std::fs::write(file_in(d, "host", "c"), "{}").unwrap();
        let taken = left_over_in(d, "app", |name| name == "b");
        assert_eq!(taken.len(), 1);
        assert!(taken[0].file_name().unwrap().to_str().unwrap().starts_with("app-a."));
        assert!(!file_in(d, "app", "a").exists() && file_in(d, "app", "b").exists());
        assert!(file_in(d, "host", "c").exists());
        done(&taken[0]);
        assert!(!taken[0].exists());
    }
}
