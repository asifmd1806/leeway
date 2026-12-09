//! Open a folder in the computer's file manager, for the desktop app's activity panel and workbench tabs.
//!
//! Only the desktop app offers this: `leeway serve` may be opened from another computer, where a file manager
//! window on the server would help no one, so the web app copies the path instead and its server has no such
//! command. The window may only open the open session's own folders ([`allowed`]), so a page can't use it to
//! launch arbitrary paths.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The folders an activity report names: the working folder, the source folders, the session's folder, the memory
/// folder, and the folders holding the instruction files that were sent.
pub fn roots(activity: &Value) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut push = |v: &Value| {
        if let Some(s) = v.as_str().filter(|s| !s.is_empty()) {
            out.push(PathBuf::from(s));
        }
    };
    push(&activity["workdir"]);
    for d in activity["source_dirs"].as_array().into_iter().flatten() {
        push(d);
    }
    push(&activity["session"]["dir"]);
    push(&activity["memory"]["dir"]);
    for f in activity["instructions"].as_array().into_iter().flatten() {
        if let Some(parent) = f["path"].as_str().and_then(|p| Path::new(p).parent()) {
            out.push(parent.to_path_buf());
        }
    }
    out
}

/// `path` as a folder that may be opened: an existing folder that is one of the report's [`roots`] or inside one.
/// Both sides are resolved first, so `..` and links can't step outside.
pub fn allowed(activity: &Value, path: &str) -> Result<PathBuf, String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("no folder given".into());
    }
    let want = std::fs::canonicalize(path).map_err(|_| format!("{path} doesn't exist"))?;
    if !want.is_dir() {
        return Err(format!("{path} is not a folder"));
    }
    let inside = roots(activity)
        .iter()
        .filter_map(|r| std::fs::canonicalize(r).ok())
        .any(|r| want.starts_with(&r));
    if !inside {
        return Err(format!("{path} is not one of this session's folders"));
    }
    Ok(want)
}

/// The command that shows `dir` in the system's file manager.
pub fn open_command(dir: &Path) -> Command {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let mut c = Command::new(program);
    c.arg(dir);
    c
}

/// Show `dir` in the file manager without waiting for it.
pub fn open(dir: &Path) -> Result<(), String> {
    let mut child = open_command(dir).spawn().map_err(|e| format!("could not open the folder: {e}"))?;
    // Reap it when it exits, so it doesn't linger; explorer.exe and open return at once, xdg-open soon after.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_sessions_folders_open() {
        let tmp = tempfile::tempdir().unwrap();
        let p = |s: &str| {
            let d = tmp.path().join(s);
            std::fs::create_dir_all(&d).unwrap();
            d
        };
        let (work, src, session, memory, home, other) = (p("work"), p("src"), p("s/1"), p("mem"), p("home"), p("other"));
        let nested = p("work/a/b");
        std::fs::write(home.join("AGENTS.md"), "x").unwrap();
        std::fs::write(work.join("file.txt"), "x").unwrap();
        let s = |d: &Path| d.display().to_string();
        let activity = json!({
            "workdir": s(&work),
            "source_dirs": [s(&src)],
            "session": {"dir": s(&session)},
            "memory": {"dir": s(&memory)},
            "instructions": [{"path": s(&home.join("AGENTS.md"))}],
        });
        for ok in [&work, &src, &session, &memory, &home, &nested] {
            assert!(allowed(&activity, &s(ok)).is_ok(), "{ok:?}");
        }
        assert!(allowed(&activity, &s(&other)).unwrap_err().contains("not one of"));
        assert!(allowed(&activity, &s(&work.join("a/../../other"))).unwrap_err().contains("not one of"));
        assert!(allowed(&activity, &s(&work.join("file.txt"))).unwrap_err().contains("not a folder"));
        assert!(allowed(&activity, &s(&work.join("missing"))).unwrap_err().contains("doesn't exist"));
        assert!(allowed(&activity, "  ").is_err());
        assert!(allowed(&Value::Null, &s(&work)).is_err());
        let c = open_command(&work);
        assert_eq!(c.get_args().collect::<Vec<_>>(), [work.as_os_str()]);
    }
}
