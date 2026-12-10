//! The Dev workbench: the session's files and a terminal beside the chat, what changed in the repository, a review
//! of the changes between two sides, and the project's test runs.
//!
//! * Panels: Files (the app's file explorer and editor), Changes (the working tree's diff), Review (the app's
//!   comparison of two branches), Tests (this session's runs of `run_tests`) and Terminal (the app's terminals).
//! * Tool: `run_tests`, which runs the project's tests and keeps the result for the Tests panel.
//!
//! Test runs are kept in the session's folder (`SESSION/workbench/dev/tests.json`, with each run's output beside it).

mod changes;
mod tests_tool;

use leeway_core::tool::Tool;
use leeway_workbench::{About, Panel, PanelContext, View, ViewKind, Workbench};
use std::sync::Arc;

pub use changes::changes;
pub use tests_tool::{count, detect, tests_panel, RunTests};

pub const NAME: &str = "dev";

/// The Dev workbench.
pub struct Dev;

impl Workbench for Dev {
    fn about(&self) -> About {
        About::new(NAME, "Dev")
            .description("Run tests and follow changes while you code")
            .summary(
                "Browse and edit the project's files, use a terminal, run tests and see their results, follow what \
                 changed in the repository, and review the changes between branches, beside the chat.",
            )
            .version("0.3.0")
            .requires(&["git"])
            .starters(&["Run the tests and fix what fails.", "Review my uncommitted changes.", "Summarise what changed on this branch."])
    }

    fn panels(&self) -> Vec<Panel> {
        vec![
            Panel::new("files", "Files", ViewKind::Files),
            Panel::new("changes", "Changes", ViewKind::List),
            Panel::new("review", "Review", ViewKind::Review),
            Panel::new("tests", "Tests", ViewKind::List),
            Panel::new("terminal", "Terminal", ViewKind::Terminal),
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
            "changes" => Ok(changes(ctx.workdir).into()),
            "tests" => Ok(tests_panel(ctx.session_dir).into()),
            _ => Err(format!("Dev has no panel {id:?}")),
        }
    }
}
