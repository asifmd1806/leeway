//! The Dev workbench: what changed in the repository beside the chat, and the project's test runs. (Files and
//! terminals are the app's own, in every session's panel.)
//!
//! * Panels: Changes (the app's comparison: the uncommitted changes, all the changes against the base branch, or two
//!   sides picked by hand, with the file list beside the diff) and Tests (this session's runs of `run_tests`).
//! * Tool: `run_tests`, which runs the project's tests and keeps the result for the Tests panel.
//!
//! Test runs are kept in the session's folder (`SESSION/workbench/dev/tests.json`, with each run's output beside it).

mod tests_tool;

use leeway_core::tool::Tool;
use leeway_workbench::{About, Panel, PanelContext, View, ViewKind, Workbench};
use std::sync::Arc;

pub use tests_tool::{count, detect, tests_panel, RunTests};

pub const NAME: &str = "dev";

/// The Dev workbench.
pub struct Dev;

impl Workbench for Dev {
    fn about(&self) -> About {
        About::new(NAME, "Dev")
            .description("Run tests and follow changes while you code")
            .summary(
                "Browse and edit the project's files, use a terminal, run tests and see their results, and see what \
                 changed in the repository: the uncommitted changes, a branch's commits and two branches compared, \
                 beside the chat.",
            )
            .version("0.4.0")
            .requires(&["git"])
            .starters(&["Run the tests and fix what fails.", "Review my uncommitted changes.", "Summarise what changed on this branch."])
    }

    fn panels(&self) -> Vec<Panel> {
        vec![
            Panel::new("git", "Changes", ViewKind::Review),
            Panel::new("tests", "Tests", ViewKind::List),
        ]
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        vec![Arc::new(RunTests)]
    }

    fn files(&self) -> Vec<(&'static str, &'static str)> {
        vec![
            ("INSTRUCTIONS.md", include_str!("../INSTRUCTIONS.md")),
            ("skills/review-changes/SKILL.md", include_str!("../skills/review-changes/SKILL.md")),
            ("skills/fix-failing-tests/SKILL.md", include_str!("../skills/fix-failing-tests/SKILL.md")),
        ]
    }

    fn panel(&self, id: &str, ctx: &PanelContext) -> Result<View, String> {
        match id {
            "tests" => Ok(tests_panel(ctx.session_dir).into()),
            _ => Err(format!("Dev has no panel {id:?}")),
        }
    }
}
