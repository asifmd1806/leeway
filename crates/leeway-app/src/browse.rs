//! The folder browser a new project's working folder is picked with: the folders in one folder, on this computer or,
//! through its relay, on an SSH host (the relay runs the same code there, so the listing is that computer's).

use serde::Serialize;
use std::path::{Path, PathBuf};

/// One folder's subfolders.
#[derive(Debug, Serialize, PartialEq)]
pub struct Listing {
    /// The folder, absolute and resolved.
    pub path: String,
    /// The folder above it; none at the top.
    pub parent: Option<String>,
    /// The home folder, for the browser's Home button.
    pub home: String,
    /// The subfolders' names, sorted (case aside); hidden ones only when asked for.
    pub dirs: Vec<String>,
    /// More subfolders than are listed.
    pub truncated: bool,
}

/// Folders past this many aren't listed (a folder of a million builds shouldn't hang the window).
const MOST: usize = 5000;

/// `~` and `~/…` are in the home folder; an empty path is the home folder.
fn expand(path: &str) -> PathBuf {
    let home = leeway_host::home_dir();
    let p = path.trim();
    if p.is_empty() || p == "~" {
        home
    } else if let Some(rest) = p.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(p)
    }
}

fn shown(p: &Path) -> String {
    p.display().to_string()
}

/// The subfolders of `path` (see [`Listing`]).
pub fn list(path: &str, hidden: bool) -> Result<Listing, String> {
    let asked = expand(path);
    if !asked.is_absolute() {
        return Err(format!("{} is not an absolute path", asked.display()));
    }
    let dir = asked
        .canonicalize()
        .map_err(|e| format!("{}: {e}", asked.display()))?;
    if !dir.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    let mut dirs = vec![];
    let mut truncated = false;
    for entry in std::fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().to_string();
        if !hidden && name.starts_with('.') {
            continue;
        }
        // A link to a folder counts as a folder.
        if !entry.path().is_dir() {
            continue;
        }
        if dirs.len() == MOST {
            truncated = true;
            break;
        }
        dirs.push(name);
    }
    dirs.sort_by_key(|d| d.to_lowercase());
    Ok(Listing {
        path: shown(&dir),
        parent: dir.parent().map(shown),
        home: shown(&leeway_host::home_dir()),
        dirs,
        truncated,
    })
}

/// Make the folder `name` in `path`, and list it.
pub fn make(path: &str, name: &str, hidden: bool) -> Result<Listing, String> {
    let n = name.trim();
    if n.is_empty() || n == "." || n == ".." || n.contains(['/', '\\']) || n.contains('\0') {
        return Err(format!("{n:?} isn't a folder name"));
    }
    let parent = list(path, true)?;
    let new = Path::new(&parent.path).join(n);
    if new.exists() {
        return Err(format!("{} already exists", new.display()));
    }
    std::fs::create_dir(&new).map_err(|e| format!("{}: {e}", new.display()))?;
    list(&shown(&new), hidden)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_folders_only_sorted() {
        let t = tempfile::tempdir().unwrap();
        for d in ["beta", "Alpha", ".hidden"] {
            std::fs::create_dir(t.path().join(d)).unwrap();
        }
        std::fs::write(t.path().join("file.txt"), "x").unwrap();
        let l = list(&t.path().display().to_string(), false).unwrap();
        assert_eq!(l.dirs, vec!["Alpha", "beta"]);
        assert_eq!(
            l.path,
            t.path().canonicalize().unwrap().display().to_string()
        );
        assert!(l.parent.is_some());
        assert_eq!(
            list(&l.path, true).unwrap().dirs,
            vec![".hidden", "Alpha", "beta"]
        );
        assert!(list("relative/path", false).is_err());
        assert!(list(&t.path().join("file.txt").display().to_string(), false).is_err());
    }

    #[test]
    fn makes_a_folder_and_opens_it() {
        let t = tempfile::tempdir().unwrap();
        let at = t.path().display().to_string();
        let l = make(&at, "app", false).unwrap();
        assert!(l.path.ends_with("app") && l.dirs.is_empty());
        assert!(make(&at, "app", false)
            .unwrap_err()
            .contains("already exists"));
        for bad in ["", "..", "a/b"] {
            assert!(make(&at, bad, false).is_err(), "{bad}");
        }
    }
}
