//! Environments and evaluators: what a task runs in, and how its outcome is judged.
//!
//! An [`Environment`] prepares the working directory before the first turn (check out a repository, write fixtures,
//! start a service) and can describe itself to the model. An [`Evaluator`] scores a finished run; scores are written
//! to `log/result.md` and the journal, so runs can be compared, or fed to tools that improve skills, environments or
//! evaluators from feedback.

use std::path::Path;

/// What a finished run produced.
#[derive(Clone, Debug)]
pub struct RunOutcome<'a> {
    pub task: &'a str,
    pub status: &'a str,
    pub summary: &'a str,
    pub workdir: &'a Path,
    pub session_dir: &'a Path,
    pub cost_usd: f64,
    pub turns: u64,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Evaluation {
    pub evaluator: String,
    /// In [0, 1].
    pub score: f64,
    pub passed: bool,
    pub feedback: String,
}

pub trait Environment: Send + Sync {
    fn name(&self) -> &str;
    /// Prepare `workdir` before the first turn of a new session.
    fn prepare(&self, workdir: &Path) -> anyhow::Result<()>;
    /// Text added to the `<environment>` block of the first message.
    fn describe(&self) -> Option<String> {
        None
    }
    /// Whether [`Environment::describe`] tells the model about MCP servers (their instructions, how to call them).
    /// Only displays read it, to count that text as MCP server instructions rather than as the environment.
    fn describes_mcp(&self) -> bool {
        false
    }
    /// Variables and PATH entries for the programs tools start (bash, plugin-folder tools).
    fn tool_env(&self) -> crate::tool::ToolEnv {
        crate::tool::ToolEnv::default()
    }
}

pub trait Evaluator: Send + Sync {
    fn name(&self) -> &str;
    fn evaluate(&self, outcome: &RunOutcome<'_>) -> Evaluation;
}
