//! The Changes panel: the files changed in the working folder's git repository, with their diffs.

use leeway_workbench::view::{Action, Item, ItemReview, List, ReviewTarget};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::process::Command;

/// Characters of one file's diff shown in the panel.
const MAX_DIFF: usize = 6000;
const MAX_FILES: usize = 200;

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(["-c", "core.quotepath=off"])
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { format!("git {} failed", args[0]) } else { err });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn badge(code: char) -> String {
    match code {
        'M' => "changed",
        'A' => "added",
        'D' => "deleted",
        'R' => "renamed",
        'C' => "copied",
        'U' => "conflict",
        '?' => "new",
        _ => return code.to_string(),
    }
    .into()
}

fn empty(text: String) -> List {
    List { empty: Some(text), ..List::default() }
}

/// The first `n` characters of `s`, with a mark when there was more.
fn cut(s: String, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}\n…", &s[..i]),
        None => s,
    }
}

/// The Changes panel for the repository `workdir` is in.
pub fn changes(workdir: &Path) -> List {
    if leeway_core::util::on_path("git").is_none() {
        return empty("git isn't installed, so changes can't be shown.".into());
    }
    if git(workdir, &["rev-parse", "--is-inside-work-tree"]).is_err() {
        return empty("The working folder isn't in a git repository.".into());
    }
    let has_head = git(workdir, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok();
    let read = || -> Result<(String, String, String), String> {
        let branch = git(workdir, &["branch", "--show-current"])?.trim().to_string();
        let status = git(workdir, &["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
        let numstat = if has_head { git(workdir, &["diff", "--numstat", "HEAD"])? } else { String::new() };
        Ok((if branch.is_empty() { "detached HEAD".into() } else { branch }, status, numstat))
    };
    let (branch, status, numstat) = match read() {
        Ok(r) => r,
        Err(e) => return empty(format!("git: {e}")),
    };
    let mut stats: HashMap<String, (String, String)> = HashMap::new();
    for line in numstat.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if let [a, d, path] = parts[..] {
            let path = path.rsplit(" => ").next().unwrap_or(path).trim_end_matches('}');
            stats.insert(path.to_string(), (a.to_string(), d.to_string()));
        }
    }
    let entries: Vec<&str> = status.split('\0').collect();
    let mut items = vec![];
    let (mut added, mut removed) = (0u64, 0u64);
    let mut i = 0;
    while i < entries.len() && items.len() < MAX_FILES {
        let e = entries[i];
        i += 1;
        if e.len() < 4 || !e.is_char_boundary(3) {
            continue;
        }
        let (xy, path) = (&e[..2], &e[3..]);
        if matches!(xy.chars().next(), Some('R' | 'C')) {
            i += 1; // the old name follows
        }
        let code = xy.chars().find(|c| *c != ' ').unwrap_or('?');
        let (mut a, d) = stats.get(path).cloned().unwrap_or_default();
        added += a.parse::<u64>().unwrap_or(0);
        removed += d.parse::<u64>().unwrap_or(0);
        let diff = if xy == "??" {
            match std::fs::File::open(workdir.join(path)) {
                Ok(f) => {
                    let mut bytes = vec![];
                    let _ = f.take(4 * (MAX_DIFF as u64 + 1)).read_to_end(&mut bytes);
                    let text: String = String::from_utf8_lossy(&bytes).chars().take(MAX_DIFF + 1).collect();
                    let lines: Vec<String> = text.lines().map(|l| format!("+{l}")).collect();
                    a = lines.len().to_string();
                    lines.join("\n")
                }
                Err(_) => "(binary or unreadable)".into(),
            }
        } else {
            let args: &[&str] = if has_head { &["diff", "HEAD", "--", path] } else { &["diff", "--cached", "--", path] };
            match git(workdir, args) {
                Ok(d) => d
                    .lines()
                    .filter(|l| !["diff --git", "index ", "--- ", "+++ "].iter().any(|p| l.starts_with(p)))
                    .collect::<Vec<_>>()
                    .join("\n"),
                Err(e) => e,
            }
        };
        let detail: Vec<String> = [(a.as_str(), "+"), (d.as_str(), "−")]
            .iter()
            .filter(|(n, _)| !n.is_empty() && *n != "-")
            .map(|(n, sign)| format!("{sign}{n}"))
            .collect();
        items.push(Item {
            title: path.to_string(),
            detail: (!detail.is_empty()).then(|| detail.join(" ")),
            badge: Some(badge(code)),
            body: Some(cut(diff, MAX_DIFF)),
            format: Some("diff".into()),
            path: Some(workdir.join(path).display().to_string()),
            // Review comments on its lines (docs/review-comments.md).
            review: has_head.then(|| ItemReview { path: path.to_string(), old_path: None }),
            ..Item::default()
        });
    }
    let n = items.len();
    let mut note = format!("On {branch}: {n} file{} changed", if n == 1 { "" } else { "s" });
    if added > 0 || removed > 0 {
        note += &format!(", +{added} −{removed}");
    }
    List {
        items,
        note: Some(note),
        empty: Some(format!("On {branch}, nothing has changed since the last commit.")),
        // The app draws this button: it opens the review of the changes, where branches can be compared too.
        actions: vec![Action::open("Review changes", "review")],
        review: has_head.then(|| ReviewTarget { base: "HEAD".into(), head: None }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sh(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn changes_panel() {
        if leeway_core::util::on_path("git").is_none() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().canonicalize().unwrap();
        assert!(changes(&work).empty.unwrap().contains("isn't in a git repository"));
        sh(&work, &["init", "-q", "-b", "main"]);
        std::fs::write(work.join("a.txt"), "one\ntwo\n").unwrap();
        sh(&work, &["add", "a.txt"]);
        sh(&work, &["commit", "-qm", "first"]);
        assert!(changes(&work).items.is_empty());
        std::fs::write(work.join("a.txt"), "one\nthree\n").unwrap();
        std::fs::write(work.join("new file.txt"), "hello\n").unwrap();
        let p = serde_json::to_value(changes(&work)).unwrap();
        let by = |t: &str| p["items"].as_array().unwrap().iter().find(|i| i["title"] == t).cloned().unwrap();
        assert_eq!(by("a.txt")["badge"], "changed");
        assert_eq!(by("a.txt")["detail"], "+1 −1");
        assert!(by("a.txt")["body"].as_str().unwrap().contains("-two\n+three"));
        assert_eq!(by("new file.txt")["badge"], "new");
        assert_eq!(by("new file.txt")["body"], "+hello");
        assert!(p["note"].as_str().unwrap().contains("On main: 2 files changed"));
        assert_eq!(p["actions"], json!([{"label": "Review changes", "open": "review"}]));
        // Review comments: the list names its diff, each file its path in the repository.
        assert_eq!(p["review"], json!({"base": "HEAD", "head": null}));
        assert_eq!(by("new file.txt")["review"], json!({"path": "new file.txt"}));
    }
}
