//! Staging, unstaging and throwing away single lines of a file, as `git add -p` does, from the one diff the Changes
//! view shows: the last commit to the working tree.
//!
//! A line of that diff is named by its number on its own side: an added line by its number in the working tree, a
//! removed line by its number in `HEAD`. Whether it is staged follows from two more diffs: an added line is staged
//! unless the index-to-working-tree diff adds it, and a removed line is staged when the `HEAD`-to-index diff removes
//! it ([`Repo::line_states`]).
//!
//! To stage lines, the index-to-working-tree diff is cut down to them (other added lines dropped, other removed lines
//! kept as context) and applied to the index. Unstaging cuts the `HEAD`-to-index diff down the other way and applies
//! it to the index in reverse; discarding does the same with the index-to-working-tree diff on the working tree.

use super::{check_path, parse_diff, FileDiff, Line, Repo};
use serde::Serialize;

/// Which of a file's changed lines are not where the next commit would take them from.
#[derive(Clone, Debug, Serialize, PartialEq, Default)]
pub struct LineStates {
    /// Added lines (working tree numbers) that are not staged.
    pub unstaged_adds: Vec<u32>,
    /// Removed lines (`HEAD` numbers) whose removal is staged.
    pub staged_dels: Vec<u32>,
}

/// The lines picked: added lines by their working tree numbers, removed lines by their `HEAD` numbers.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
pub struct Picked {
    #[serde(default)]
    pub adds: Vec<u32>,
    #[serde(default)]
    pub dels: Vec<u32>,
}

/// Where a hunk's lines start on one side, as a position before which lines are untouched: git writes a side with no
/// lines (`-5,0`) as the line after which the others come.
fn start(at: u32, count: u32) -> i64 {
    if count == 0 {
        at as i64 + 1
    } else {
        at as i64
    }
}

/// A line's number on the other side of a diff: `new_to_old` for a line of the new side, None when the diff adds it.
fn map(d: &FileDiff, k: u32, from_new: bool) -> Option<u32> {
    let k = k as i64;
    let mut offset = 0i64;
    for h in &d.hunks {
        let (fs, fc, ts, tc) = if from_new {
            (h.new_start, h.new_lines, h.old_start, h.old_lines)
        } else {
            (h.old_start, h.old_lines, h.new_start, h.new_lines)
        };
        let first = start(fs, fc);
        if k < first {
            break;
        }
        if k < first + fc as i64 {
            let line =
                h.lines.iter().find(|l| if from_new { l.new == Some(k as u32) } else { l.old == Some(k as u32) });
            return match line {
                Some(l) if l.kind == "context" => {
                    if from_new {
                        l.old
                    } else {
                        l.new
                    }
                }
                _ => None,
            };
        }
        offset = (start(ts, tc) + tc as i64) - (first + fc as i64);
    }
    u32::try_from(k + offset).ok()
}

/// An index line's number in `HEAD`, by the `HEAD`-to-index diff; None for a line the index added.
pub(super) fn index_to_head(staged: &FileDiff, k: u32) -> Option<u32> {
    map(staged, k, true)
}

/// A patch of `d` cut down to the lines `keep` takes. Forward (to apply as it is): a line not kept that the diff adds
/// is left out, and one it removes stays as context. Reverse (to apply with `--reverse`): the other way round. None
/// when no change is kept.
fn cut(d: &FileDiff, old_path: &str, path: &str, keep: impl Fn(&Line) -> bool, forward: bool) -> Option<String> {
    let mut out = format!("diff --git a/{old_path} b/{path}\n--- a/{old_path}\n+++ b/{path}\n");
    let mut any = false;
    let mut delta = 0i64;
    for h in &d.hunks {
        let mut body = String::new();
        let (mut olds, mut news, mut changed) = (0u32, 0u32, false);
        for l in &h.lines {
            let kept = l.kind != "context" && keep(l);
            let sign = match (l.kind, kept, forward) {
                ("context", ..) => ' ',
                ("add", true, _) => '+',
                ("del", true, _) => '-',
                ("add", false, true) | ("del", false, false) => continue,
                _ => ' ',
            };
            match sign {
                '+' => news += 1,
                '-' => olds += 1,
                _ => {
                    olds += 1;
                    news += 1;
                }
            }
            changed |= sign != ' ';
            body.push(sign);
            body.push_str(&l.text);
            body.push('\n');
            if l.no_newline {
                body.push_str("\\ No newline at end of file\n");
            }
        }
        // The side the patch applies to keeps its place: the old side going forward, the new side in reverse. The
        // other side moves by what the hunks before it kept.
        let (old_start, new_start) = if forward {
            (h.old_start, (h.old_start as i64 + delta).max(0) as u32)
        } else {
            ((h.new_start as i64 + delta).max(0) as u32, h.new_start)
        };
        delta += if forward { news as i64 - olds as i64 } else { olds as i64 - news as i64 };
        if !changed {
            continue;
        }
        any = true;
        out.push_str(&format!("@@ -{old_start},{olds} +{new_start},{news} @@\n"));
        out.push_str(&body);
    }
    any.then_some(out)
}

fn patch_path(p: &str) -> anyhow::Result<&str> {
    let p = check_path(p)?;
    if p.chars().any(|c| c.is_control() || c == '"' || c == '\\') {
        anyhow::bail!("{p} can only be staged as a whole file");
    }
    Ok(p)
}

impl Repo<'_> {
    /// One diff of a file with every line numbered on both sides, read for staging.
    fn diff_of(&self, args: &[&str], paths: &[&str]) -> anyhow::Result<FileDiff> {
        let mut a = vec!["--literal-pathspecs", "diff", "--no-color", "--no-ext-diff", "--no-textconv", "-M"];
        a.extend_from_slice(args);
        a.push("--");
        a.extend_from_slice(paths);
        let d = parse_diff(&self.git(&a)?);
        if d.binary {
            anyhow::bail!("a binary file can only be staged whole");
        }
        if d.truncated {
            anyhow::bail!("this file's diff is too long to stage by line");
        }
        Ok(d)
    }

    /// The index to the working tree.
    pub(super) fn unstaged_diff(&self, path: &str) -> anyhow::Result<FileDiff> {
        self.diff_of(&["-U3"], &[path])
    }

    /// `HEAD` to the index (nothing staged in a repository with no commits is read as an empty diff).
    pub(super) fn staged_diff(&self, path: &str, old_path: Option<&str>) -> anyhow::Result<FileDiff> {
        if !self.has_head_commit() {
            return Ok(FileDiff { path: path.into(), old_path: None, binary: false, hunks: vec![], truncated: false });
        }
        match old_path.filter(|o| *o != path) {
            Some(o) => self.diff_of(&["--cached", "-U3", "HEAD"], &[o, path]),
            None => self.diff_of(&["--cached", "-U3", "HEAD"], &[path]),
        }
    }

    fn has_head_commit(&self) -> bool {
        self.git_opt(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]).is_some()
    }

    fn untracked(&self, path: &str) -> anyhow::Result<bool> {
        let out = self.git(&["--literal-pathspecs", "ls-files", "--others", "--exclude-standard", "-z", "--", path])?;
        Ok(!out.is_empty())
    }

    fn apply(&self, patch: &str, args: &[&str]) -> anyhow::Result<()> {
        let mut a = vec!["apply", "--recount", "--whitespace=nowarn"];
        a.extend_from_slice(args);
        let out = self.host.run_input(&self.dir, "git", &a, patch.as_bytes())?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
            anyhow::bail!("git apply failed: {}", if why.is_empty() { format!("exit {}", out.status) } else { why });
        }
        Ok(())
    }

    /// Which of a file's changed lines are unstaged additions and staged removals. An untracked file's lines are all
    /// unstaged: call this only for a file git knows.
    pub fn line_states(&self, path: &str, old_path: Option<&str>) -> anyhow::Result<LineStates> {
        let path = check_path(path)?;
        let old_path = old_path.map(check_path).transpose()?;
        let unstaged = self.unstaged_diff(path)?;
        let staged = self.staged_diff(path, old_path)?;
        let lines = |d: &FileDiff, kind: &str| -> Vec<u32> {
            d.hunks
                .iter()
                .flat_map(|h| &h.lines)
                .filter(|l| l.kind == kind)
                .filter_map(|l| if kind == "add" { l.new } else { l.old })
                .collect()
        };
        Ok(LineStates { unstaged_adds: lines(&unstaged, "add"), staged_dels: lines(&staged, "del") })
    }

    /// Stage the picked lines that aren't staged yet.
    pub fn stage_lines(&self, path: &str, old_path: Option<&str>, picked: &Picked) -> anyhow::Result<()> {
        let path = patch_path(path)?;
        let old_path = old_path.map(patch_path).transpose()?;
        if self.untracked(path)? {
            self.git(&["--literal-pathspecs", "add", "--intent-to-add", "--", path])?;
        }
        let unstaged = self.unstaged_diff(path)?;
        let staged = self.staged_diff(path, old_path)?;
        // A removed line of this diff is numbered in the index; the person picked it by its number in HEAD.
        let keep = |l: &Line| match l.kind {
            "add" => l.new.is_some_and(|n| picked.adds.contains(&n)),
            _ => l.old.and_then(|k| map(&staged, k, true)).is_some_and(|n| picked.dels.contains(&n)),
        };
        match cut(&unstaged, path, path, keep, true) {
            Some(p) => self.apply(&p, &["--cached"]),
            None => Ok(()),
        }
    }

    /// Unstage the picked lines that are staged, keeping them in the working tree.
    pub fn unstage_lines(&self, path: &str, old_path: Option<&str>, picked: &Picked) -> anyhow::Result<()> {
        let path = patch_path(path)?;
        let old_path = old_path.map(patch_path).transpose()?;
        let unstaged = self.unstaged_diff(path)?;
        let staged = self.staged_diff(path, old_path)?;
        // An added line of this diff is numbered in the index; the person picked it by its number in the working tree.
        let keep = |l: &Line| match l.kind {
            "add" => l.new.and_then(|j| map(&unstaged, j, false)).is_some_and(|m| picked.adds.contains(&m)),
            _ => l.old.is_some_and(|n| picked.dels.contains(&n)),
        };
        let from = old_path.unwrap_or(path);
        match cut(&staged, from, path, keep, false) {
            Some(p) => self.apply(&p, &["--cached", "--reverse"]),
            None => Ok(()),
        }
    }

    /// Throw away the picked lines' unstaged changes in the working tree: added lines go, removed lines come back.
    pub fn discard_lines(&self, path: &str, old_path: Option<&str>, picked: &Picked) -> anyhow::Result<()> {
        let path = patch_path(path)?;
        let old_path = old_path.map(patch_path).transpose()?;
        if self.untracked(path)? {
            anyhow::bail!("discard a new file whole");
        }
        let unstaged = self.unstaged_diff(path)?;
        let staged = self.staged_diff(path, old_path)?;
        let keep = |l: &Line| match l.kind {
            "add" => l.new.is_some_and(|n| picked.adds.contains(&n)),
            _ => l.old.and_then(|k| map(&staged, k, true)).is_some_and(|n| picked.dels.contains(&n)),
        };
        match cut(&unstaged, path, path, keep, false) {
            Some(p) => self.apply(&p, &["--reverse"]),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Local;
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    fn sh(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git").args(args).current_dir(dir).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    const TEN: &str = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";

    fn repo(text: &str) -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        sh(d, &["init", "-q", "-b", "main"]);
        sh(d, &["config", "user.name", "t"]);
        sh(d, &["config", "user.email", "t@e"]);
        sh(d, &["config", "commit.gpgsign", "false"]);
        fs::write(d.join("f.txt"), text).unwrap();
        sh(d, &["add", "."]);
        sh(d, &["commit", "-qm", "first"]);
        t
    }

    fn index(d: &Path) -> String {
        sh(d, &["show", ":f.txt"])
    }

    fn picked(adds: &[u32], dels: &[u32]) -> Picked {
        Picked { adds: adds.to_vec(), dels: dels.to_vec() }
    }

    #[test]
    fn stages_and_unstages_single_lines() {
        let t = repo(TEN);
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        // Line 2 becomes "two", "2.5" is added after it, and line 9 goes.
        fs::write(d.join("f.txt"), "1\ntwo\n2.5\n3\n4\n5\n6\n7\n8\n10\n").unwrap();
        let s = r.line_states("f.txt", None).unwrap();
        assert_eq!(s.unstaged_adds, [2, 3]);
        assert!(s.staged_dels.is_empty());
        // Stage only the new "2.5" (working tree line 3) and the removal of line 9.
        r.stage_lines("f.txt", None, &picked(&[3], &[9])).unwrap();
        assert_eq!(index(d), "1\n2\n2.5\n3\n4\n5\n6\n7\n8\n10\n");
        let s = r.line_states("f.txt", None).unwrap();
        assert_eq!((s.unstaged_adds, s.staged_dels), (vec![2], vec![9]));
        // Now the removal of line 2 and its replacement.
        r.stage_lines("f.txt", None, &picked(&[2], &[2])).unwrap();
        assert_eq!(index(d), fs::read_to_string(d.join("f.txt")).unwrap());
        // Take "2.5" back out of the index; the working tree keeps it.
        r.unstage_lines("f.txt", None, &picked(&[3], &[])).unwrap();
        assert_eq!(index(d), "1\ntwo\n3\n4\n5\n6\n7\n8\n10\n");
        r.unstage_lines("f.txt", None, &picked(&[], &[9])).unwrap();
        assert_eq!(index(d), "1\ntwo\n3\n4\n5\n6\n7\n8\n9\n10\n");
        assert_eq!(r.line_states("f.txt", None).unwrap(), LineStates { unstaged_adds: vec![3], staged_dels: vec![2] });
        assert_eq!(fs::read_to_string(d.join("f.txt")).unwrap(), "1\ntwo\n2.5\n3\n4\n5\n6\n7\n8\n10\n");
    }

    #[test]
    fn discards_only_the_picked_unstaged_lines() {
        let t = repo(TEN);
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        fs::write(d.join("f.txt"), "1\ntwo\n3\n4\n5\n6\n7\n8\n10\neleven\n").unwrap();
        r.stage_lines("f.txt", None, &picked(&[2], &[2])).unwrap();
        // Throw away the added "eleven" and bring line 9 back; "two" is staged and stays.
        r.discard_lines("f.txt", None, &picked(&[10], &[9])).unwrap();
        assert_eq!(fs::read_to_string(d.join("f.txt")).unwrap(), "1\ntwo\n3\n4\n5\n6\n7\n8\n9\n10\n");
        assert_eq!(index(d), "1\ntwo\n3\n4\n5\n6\n7\n8\n9\n10\n");
    }

    #[test]
    fn stages_part_of_a_new_file_and_lines_far_apart() {
        let t = repo(&(1..=40).map(|n| format!("{n}\n")).collect::<String>());
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        fs::write(d.join("new.txt"), "a\nb\nc\n").unwrap();
        r.stage_lines("new.txt", None, &picked(&[1, 3], &[])).unwrap();
        assert_eq!(sh(d, &["show", ":new.txt"]), "a\nc\n");
        // Two hunks far apart: stage only the second.
        let mut text: Vec<String> = (1..=40).map(|n| n.to_string()).collect();
        text[2] = "THREE".into();
        text[35] = "THIRTY-SIX".into();
        fs::write(d.join("f.txt"), text.join("\n") + "\n").unwrap();
        r.stage_lines("f.txt", None, &picked(&[36], &[36])).unwrap();
        let idx = index(d);
        assert!(idx.contains("\n3\n") && idx.contains("THIRTY-SIX") && !idx.contains("THREE"), "{idx}");
    }

    #[test]
    fn finds_a_removed_line_by_its_head_number_after_staged_lines_moved_it() {
        let t = repo(TEN);
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        fs::write(d.join("f.txt"), "0\n1\n2\n3\n4\n6\n7\n8\n9\n10\n").unwrap();
        r.stage_lines("f.txt", None, &picked(&[1], &[])).unwrap();
        // HEAD's line 5 is line 6 of the index now.
        r.stage_lines("f.txt", None, &picked(&[], &[5])).unwrap();
        assert_eq!(index(d), fs::read_to_string(d.join("f.txt")).unwrap());
        r.unstage_lines("f.txt", None, &picked(&[1], &[])).unwrap();
        assert_eq!(index(d), "1\n2\n3\n4\n6\n7\n8\n9\n10\n");
    }

    #[test]
    fn keeps_a_missing_final_newline() {
        let t = repo("a\nb");
        let d = t.path();
        let r = Repo::new(&Local, d.display().to_string());
        fs::write(d.join("f.txt"), "A\na\nb").unwrap();
        r.stage_lines("f.txt", None, &picked(&[1], &[])).unwrap();
        assert_eq!(index(d), "A\na\nb");
    }

    #[test]
    fn maps_line_numbers_across_a_diff() {
        // Old: 1..10. New: line 3 removed, two lines added after 6.
        let d = parse_diff("@@ -3 +2,0 @@\n-3\n@@ -6,0 +6,2 @@\n+x\n+y\n");
        assert_eq!(map(&d, 2, true), Some(2));
        assert_eq!(map(&d, 3, true), Some(4));
        assert_eq!(map(&d, 5, true), Some(6));
        assert_eq!(map(&d, 6, true), None);
        assert_eq!(map(&d, 8, true), Some(7));
        assert_eq!(map(&d, 4, false), Some(3));
        assert_eq!(map(&d, 3, false), None);
        assert_eq!(map(&d, 7, false), Some(8));
    }
}
