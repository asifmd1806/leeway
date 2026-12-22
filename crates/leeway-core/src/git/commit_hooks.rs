//! What the commit hooks (`PreCommit` and `PostCommit`, see [`crate::hooks::MOMENTS`]) are told about a commit.
//!
//! Leeway runs them for the commits it makes: from the git panel, and from an agent's tool that commits (see
//! [`crate::tool::Tool::commits`]). Both make the commit with the git program, so the repository's own hooks in
//! `.git/hooks` run too, between `PreCommit` and `PostCommit`. A commit made any other way (a `git commit` typed in a
//! terminal, or run through the shell) runs only the repository's own hooks.

use super::work::Staged;
use super::Repo;
use serde_json::{json, Value};

/// `source` for a commit from the git panel.
pub const FROM_GIT_PANEL: &str = "git_client";
/// `source` for a commit an agent's tool makes.
pub const FROM_AGENT: &str = "agent";

impl Repo<'_> {
    /// `HEAD`'s commit, or None in a repository with no commits yet.
    pub fn head_commit(&self) -> Option<String> {
        self.git_opt(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
    }

    /// `PreCommit`'s input keys: where the commit goes and what it takes. `message` is None when it isn't known
    /// before git asks for it (an agent's commit that opens an editor, or an amend that keeps its message).
    pub fn pre_commit_fields(&self, source: &str, message: Option<&str>, amend: bool, push: bool) -> Value {
        let status = self.status().ok();
        let staged: Vec<String> = status
            .iter()
            .flat_map(|s| s.files.iter())
            .filter(|f| f.staged != Staged::None && !f.untracked)
            .map(|f| f.path.clone())
            .collect();
        json!({
            "source": source,
            "repo": self.root().unwrap_or_else(|_| self.dir.clone()),
            "branch": status.as_ref().and_then(|s| s.branch.clone()),
            "head": status.as_ref().and_then(|s| s.head.clone()),
            "message": message.map(str::trim).filter(|m| !m.is_empty()),
            "amend": amend,
            "push": push,
            "staged_files": staged,
        })
    }

    /// `PostCommit`'s input keys: the commit that `HEAD` now points at, its message and files. `pushed` is whether
    /// the push after it went through, None when none was asked for.
    pub fn post_commit_fields(&self, source: &str, amend: bool, pushed: Option<bool>) -> Value {
        let commit = self.head_commit();
        let message = self.git_opt(&["log", "-1", "--format=%B"]);
        let files: Vec<String> = self
            .git_opt(&["show", "--name-only", "--format=", "-z", "HEAD"])
            .map(|out| out.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect())
            .unwrap_or_default();
        json!({
            "source": source,
            "repo": self.root().unwrap_or_else(|_| self.dir.clone()),
            "branch": self.git_opt(&["symbolic-ref", "--quiet", "--short", "HEAD"]),
            "commit": commit,
            "message": message,
            "amend": amend,
            "pushed": pushed,
            "files": files,
        })
    }
}

/// The commit a tool call makes (see [`crate::tool::Tool::commits`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommitCall {
    /// The folder the commit is made in, relative to the session's working folder; None for that folder.
    pub dir: Option<String>,
    /// The commit's message; None when it isn't known before the commit (an amend that keeps its message).
    pub message: Option<String>,
    pub amend: bool,
    /// Whether the call pushes the branch after the commit.
    pub push: bool,
}
