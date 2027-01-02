//! Defensive workbench tool boundary. Arbitrary execution, network tools and delegated
//! workers are not available to the model in Security sessions. Unknown calls fail closed.
//! This is a model-tool gate, not an OS sandbox for installed hooks/plugins or processes.

use leeway_core::hooks::{Hook, ToolEvent};
pub struct Guard;

const ALLOWED: &[&str] = &[
    "find_skills",
    "load_skill",
    "update_plan",
    "task_outcome",
    "security_review_input",
    "security_review_record",
    "report_list",
    "report_get",
    "report_write",
    "report_refresh",
    "vuln_search",
    "vuln_get",
    "vuln_add",
    "vuln_update",
];

fn reason(tool: &str, is_mcp: bool) -> Option<String> {
    if !is_mcp && ALLOWED.contains(&tool) {
        return None;
    }
    Some("Stopped: Security is an offline defensive review workbench. Use explicitly scoped prepared files, local reference metadata and evidence notes; do not attempt another execution or network path.".into())
}

impl Hook for Guard {
    fn name(&self) -> String {
        "security scope".into()
    }

    fn handles(&self, event: &str) -> bool {
        event == "pre_tool"
    }

    fn pre_tool(&self, ev: &ToolEvent<'_>) -> Option<String> {
        reason(ev.tool, ev.info.mcp_tool.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_execution_network_delegation_and_unknown_tools() {
        for name in [
            "bash",
            "browser_navigate",
            "web_fetch",
            "fetch",
            "server__tool",
            "git_create_worktree",
            "spawn_agent",
            "start_thread",
            "unknown",
        ] {
            assert!(reason(name, false).is_some(), "{name}");
        }
        // Do not accept an MCP tool even if its normalized name resembles a local tool.
        assert!(reason("report_get", true).is_some());
    }

    #[test]
    fn local_review_and_reporting_remain_available() {
        for name in ALLOWED {
            assert!(reason(name, false).is_none(), "{name}");
        }
    }
}
