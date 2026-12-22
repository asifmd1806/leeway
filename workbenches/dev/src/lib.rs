//! The Dev workbench: what changed in the repository beside the chat. (Files and terminals are the app's own, in
//! every session's panel.)
//!
//! * Panel: Changes (the app's comparison: the uncommitted changes, all the changes against the base branch, or two
//!   sides picked by hand, with the file list beside the diff; with the uncommitted changes it also stages, discards,
//!   commits and pushes).
//! * Tool: `run_tests`, which runs the project's tests and reports counts and failing tests. Each run's full output is
//!   kept in the session's folder (`SESSION/workbench/dev/test-*.log`).
//! * Git tools: `git_commit`, `git_create_branch`, `git_create_worktree` and `git_push`. Bash commands that change a
//!   repository are turned away, so git changes always go through Leeway.

mod git_tools;
mod tests_tool;

use leeway_core::plugin::Registry;
use leeway_core::tool::Tool;
use leeway_core::Config;
use leeway_workbench::{add_files, About, Panel, ViewKind, Workbench};
use std::path::Path;
use std::sync::Arc;

pub use git_tools::{changes_git, ShellGit};
pub use tests_tool::{count, detect, RunTests};

pub const NAME: &str = "dev";

/// The Dev workbench.
pub struct Dev;

impl Workbench for Dev {
    fn about(&self) -> About {
        About::new(NAME, "Dev")
            .description("Run tests and follow changes while you code")
            .summary(
                "Browse and edit the project's files, use a terminal, run tests, and see what \
                 changed in the repository: the uncommitted changes, a branch's commits and two branches compared, \
                 beside the chat. Stage, commit and push from the same view.",
            )
            .version("0.8.0")
            .requires(&["git"])
            .starters(&[
                "Run the tests and fix what fails.",
                "Review my uncommitted changes.",
                "Summarise what changed on this branch.",
            ])
    }

    fn panels(&self) -> Vec<Panel> {
        vec![Panel::new("git", "Changes", ViewKind::Review)]
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        let mut tools: Vec<Arc<dyn Tool>> = vec![Arc::new(RunTests)];
        tools.extend(git_tools::tools());
        tools
    }

    fn register(&self, registry: &mut Registry, _config: &Config, dir: &Path) -> anyhow::Result<()> {
        for t in self.tools() {
            registry.add_tool(t);
        }
        registry.add_hook(Arc::new(ShellGit));
        add_files(registry, NAME, dir);
        Ok(())
    }

    fn files(&self) -> Vec<(&'static str, &'static str)> {
        vec![("INSTRUCTIONS.md", include_str!("../INSTRUCTIONS.md"))]
    }
}
