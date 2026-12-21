//! What the AI help reads from a repository: the staged changes for a commit message, a commit for an explanation,
//! and the unstaged changes as numbered hunks for staging by description. Each is cut to a size a model can take.

use super::{check_path, parse_diff, Repo};

/// Most bytes of a diff or a file handed to a model.
pub const MAX_INPUT: usize = 48 << 10;

/// One unstaged change a model can pick: a hunk of a file, or a new file whole.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub path: String,
    /// The hunk's place in the file's index-to-working-tree diff; None for a new file.
    pub hunk: Option<usize>,
    /// The change as a model reads it.
    pub text: String,
}

fn cut(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut i = max;
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    format!("{}\n[… cut: {} more bytes]", &s[..i], s.len() - i)
}

impl Repo<'_> {
    /// The staged changes: a summary of the files, then the diff, cut to [`MAX_INPUT`].
    pub fn staged_patch(&self) -> anyhow::Result<String> {
        let head = self.git_opt(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]);
        let base = head.unwrap_or_else(|| "4b825dc642cb6eb9a060e54bf8d69288fbee4904".into());
        let stat = self.git(&["diff", "--cached", "--stat", "--no-color", &base])?;
        let patch = self.git(&["diff", "--cached", "--no-color", "--no-ext-diff", "-M", &base])?;
        if patch.trim().is_empty() {
            anyhow::bail!("nothing is staged");
        }
        Ok(cut(&format!("{stat}\n{patch}"), MAX_INPUT))
    }

    /// The subjects of the last commits, newest first, so a message can follow the repository's style.
    pub fn recent_subjects(&self, n: usize) -> Vec<String> {
        let n = format!("--max-count={n}");
        self.git_opt(&["log", &n, "--format=%s"]).map(|s| s.lines().map(str::to_string).collect()).unwrap_or_default()
    }

    /// A commit's message, files and diff, cut to [`MAX_INPUT`].
    pub fn commit_patch(&self, rev: &str) -> anyhow::Result<String> {
        let commit = self.commit_of(rev)?;
        let out =
            self.git(&["show", "--stat", "--patch", "--no-color", "--no-ext-diff", "-M", "--end-of-options", &commit])?;
        Ok(cut(&out, MAX_INPUT))
    }

    /// A file at the root of `HEAD`'s tree (such as `AGENTS.md`), cut to `max` bytes; None when there is none.
    pub fn root_file(&self, name: &str, max: usize) -> Option<String> {
        let name = check_path(name).ok()?;
        let spec = format!("HEAD:{name}");
        self.git_opt(&["show", &spec]).map(|t| cut(&t, max))
    }

    /// The unstaged changes as numbered choices: each hunk of each changed file, and each new file whole.
    pub fn unstaged_changes(&self, max_files: usize) -> anyhow::Result<Vec<Change>> {
        let mut out = vec![];
        let names = self.git(&["diff", "--name-only", "-z"])?;
        for path in names.split('\0').filter(|p| !p.is_empty()).take(max_files) {
            let text = self.git(&["--literal-pathspecs", "diff", "--no-color", "--no-ext-diff", "-U3", "--", path])?;
            let d = parse_diff(&text);
            if d.binary || d.hunks.is_empty() {
                continue;
            }
            for (i, h) in d.hunks.iter().enumerate() {
                let mut t =
                    format!("@@ -{},{} +{},{} @@ {}\n", h.old_start, h.old_lines, h.new_start, h.new_lines, h.section);
                for l in &h.lines {
                    t.push(match l.kind {
                        "add" => '+',
                        "del" => '-',
                        _ => ' ',
                    });
                    t.push_str(&l.text);
                    t.push('\n');
                }
                out.push(Change { path: path.to_string(), hunk: Some(i), text: cut(&t, 4096) });
            }
        }
        let others = self.git(&["ls-files", "--others", "--exclude-standard", "-z"])?;
        for path in others.split('\0').filter(|p| !p.is_empty()).take(max_files) {
            let preview = self
                .git_out(&["diff", "--no-index", "--no-color", "--", "/dev/null", path])
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            out.push(Change { path: path.to_string(), hunk: None, text: cut(&preview, 2048) });
        }
        Ok(out)
    }

    /// Stage whole hunks of a file's unstaged diff, by their place in it.
    pub fn stage_hunks(&self, path: &str, hunks: &[usize]) -> anyhow::Result<()> {
        let d = self.unstaged_diff(path)?;
        let mut picked = super::lines::Picked::default();
        let staged = self.staged_diff(path, None)?;
        for (i, h) in d.hunks.iter().enumerate() {
            if !hunks.contains(&i) {
                continue;
            }
            for l in &h.lines {
                match l.kind {
                    "add" => picked.adds.extend(l.new),
                    "del" => picked.dels.extend(l.old.and_then(|k| super::lines::index_to_head(&staged, k))),
                    _ => {}
                }
            }
        }
        self.stage_lines(path, None, &picked)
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

    #[test]
    fn reads_changes_for_the_model_and_stages_picked_hunks() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        sh(d, &["init", "-q", "-b", "main"]);
        sh(d, &["config", "user.name", "t"]);
        sh(d, &["config", "user.email", "t@e"]);
        sh(d, &["config", "commit.gpgsign", "false"]);
        let text: Vec<String> = (1..=30).map(|n| n.to_string()).collect();
        fs::write(d.join("f.txt"), text.join("\n") + "\n").unwrap();
        fs::write(d.join("AGENTS.md"), "Be brief.\n").unwrap();
        sh(d, &["add", "."]);
        sh(d, &["commit", "-qm", "Add the numbers"]);
        let r = Repo::new(&Local, d.display().to_string());
        assert_eq!(r.recent_subjects(5), ["Add the numbers"]);
        assert_eq!(r.root_file("AGENTS.md", 100).as_deref(), Some("Be brief."));
        assert!(r.root_file("missing.md", 100).is_none());
        assert!(r.commit_patch("HEAD").unwrap().contains("Add the numbers"));
        assert!(r.staged_patch().is_err());
        let mut changed = text.clone();
        changed[1] = "TWO".into();
        changed[27] = "TWENTY-EIGHT".into();
        fs::write(d.join("f.txt"), changed.join("\n") + "\n").unwrap();
        fs::write(d.join("new.txt"), "fresh\n").unwrap();
        let c = r.unstaged_changes(50).unwrap();
        assert_eq!(c.len(), 3, "{c:?}");
        assert_eq!((c[0].hunk, c[1].hunk, c[2].hunk), (Some(0), Some(1), None));
        assert!(c[1].text.contains("+TWENTY-EIGHT") && c[2].text.contains("+fresh"));
        r.stage_hunks("f.txt", &[1]).unwrap();
        let idx = sh(d, &["show", ":f.txt"]);
        assert!(idx.contains("TWENTY-EIGHT") && !idx.contains("TWO"));
        assert!(r.staged_patch().unwrap().contains("+TWENTY-EIGHT"));
        assert!(cut(&"x".repeat(10), 4).starts_with("xxxx\n[… cut: 6 more bytes]"));
    }
}
