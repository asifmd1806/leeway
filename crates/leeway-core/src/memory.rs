//! Memory: a folder of notes that lasts across sessions.
//!
//! The model is told where the folder is (`~/.leeway/memory` unless `memory_dir` says otherwise; a project's chats use
//! the project's own folder, `~/.leeway/projects/ID/memory`) and the `MEMORY.md`
//! in it is read into the first message of every session, like an `AGENTS.md`. What goes in the folder, and how it is
//! organised, is up to the model and the person; the harness only reads `MEMORY.md` and notes which files each
//! session's tool calls created, changed or removed, so a display can show a session's memory. `"memory": false`
//! turns it off.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The file read at the start of every session.
pub const INDEX: &str = "MEMORY.md";

/// The most of `MEMORY.md` that goes into the first message, in characters.
pub const INDEX_MAX_CHARS: usize = 20_000;

/// Files deeper than this, or past this many, are not watched.
const MAX_DEPTH: usize = 4;
const MAX_FILES: usize = 2_000;

/// One file a session's tool calls touched in the memory folder: its latest change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MemoryChange {
    /// Path inside the memory folder, with `/` between parts.
    pub path: String,
    /// `created`, `updated` or `deleted`. A file the session created stays `created` when it changes again.
    pub action: String,
    /// The turn of the latest change.
    pub turn: u64,
    /// When the change was seen (Unix seconds).
    pub at: f64,
}

/// Size and modification time of each file in the folder, by path inside it.
pub type Snapshot = BTreeMap<String, (u64, u128)>;

/// What the memory folder holds now. A missing folder is empty.
pub fn snapshot(dir: &Path) -> Snapshot {
    let mut out = Snapshot::new();
    walk(dir, dir, 0, &mut out);
    out
}

fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Snapshot) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if out.len() >= MAX_FILES {
            return;
        }
        let Ok(ft) = e.file_type() else { continue };
        let path = e.path();
        if ft.is_dir() {
            if depth + 1 < MAX_DEPTH {
                walk(root, &path, depth + 1, out);
            }
        } else if ft.is_file() {
            let Ok(md) = e.metadata() else { continue };
            let mtime = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let rel = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            out.insert(rel, (md.len(), mtime));
        }
    }
}

/// The files that appeared, changed or went away between two snapshots, with `created`, `updated` or `deleted`.
pub fn diff(before: &Snapshot, after: &Snapshot) -> Vec<(String, &'static str)> {
    let mut out = vec![];
    for (path, now) in after {
        match before.get(path) {
            None => out.push((path.clone(), "created")),
            Some(was) if was != now => out.push((path.clone(), "updated")),
            _ => {}
        }
    }
    for path in before.keys() {
        if !after.contains_key(path) {
            out.push((path.clone(), "deleted"));
        }
    }
    out
}

/// Add changes to a session's list, one entry per file. A file created in the session stays `created` when it
/// changes again, and drops off the list when it is removed again.
pub fn record(list: &mut Vec<MemoryChange>, changes: &[(String, &'static str)], turn: u64, at: f64) {
    for (path, action) in changes {
        match list.iter().position(|c| &c.path == path) {
            Some(i) if list[i].action == "created" && *action == "deleted" => {
                list.remove(i);
            }
            Some(i) => {
                let c = &mut list[i];
                if !(c.action == "created" && *action == "updated") {
                    c.action = action.to_string();
                }
                c.turn = turn;
                c.at = at;
            }
            None => list.push(MemoryChange { path: path.clone(), action: action.to_string(), turn, at }),
        }
    }
}

/// `MEMORY.md` in `dir`, if it exists.
pub fn index_path(dir: &Path) -> Option<PathBuf> {
    let root = dir.canonicalize().ok()?;
    let p = root.join(INDEX).canonicalize().ok()?;
    (p.starts_with(&root) && p.is_file()).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn index_cannot_read_a_symlink_outside_memory() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("memory");
        std::fs::create_dir(&dir).unwrap();
        let outside = tmp.path().join("outside.md");
        std::fs::write(&outside, "private outside text").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join(INDEX)).unwrap();
        assert!(index_path(&dir).is_none());
        std::fs::remove_file(dir.join(INDEX)).unwrap();
        let inside = dir.join("notes.md");
        std::fs::write(&inside, "allowed inside text").unwrap();
        std::os::unix::fs::symlink(&inside, dir.join(INDEX)).unwrap();
        assert_eq!(index_path(&dir), Some(inside.canonicalize().unwrap()));
    }

    #[test]
    fn sees_files_appear_change_and_go() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("memory");
        assert!(snapshot(&dir).is_empty(), "a missing folder is empty");
        std::fs::create_dir_all(dir.join("topics")).unwrap();
        std::fs::write(dir.join("MEMORY.md"), "a").unwrap();
        let one = snapshot(&dir);
        std::fs::write(dir.join("MEMORY.md"), "ab").unwrap();
        std::fs::write(dir.join("topics/rust.md"), "x").unwrap();
        let two = snapshot(&dir);
        assert_eq!(diff(&one, &two), vec![("MEMORY.md".into(), "updated"), ("topics/rust.md".into(), "created")]);
        std::fs::remove_file(dir.join("MEMORY.md")).unwrap();
        assert_eq!(diff(&two, &snapshot(&dir)), vec![("MEMORY.md".into(), "deleted")]);
    }

    #[test]
    fn keeps_one_entry_per_file() {
        let mut list = vec![];
        record(&mut list, &[("a.md".into(), "created"), ("b.md".into(), "updated")], 1, 1.0);
        record(&mut list, &[("a.md".into(), "updated")], 2, 2.0);
        assert_eq!(list[0].action, "created", "a file made in this session stays created");
        assert_eq!(list[0].turn, 2);
        record(&mut list, &[("a.md".into(), "deleted"), ("b.md".into(), "deleted")], 3, 3.0);
        assert_eq!(list.len(), 1, "created then removed: nothing left to show");
        assert_eq!(list[0].path, "b.md");
        assert_eq!(list[0].action, "deleted");
    }
}
