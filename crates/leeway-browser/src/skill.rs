//! Browser command environment, limited to owned sessions by the app. The default browser skill is
//! provided by the core bundled catalog; it does not grant a command or a browser profile.

use leeway_core::tool::ToolEnv;
use std::path::Path;

/// Single source of browser guidance, used by the default catalog and verified against this CLI.
pub use leeway_core::skills::builtin::BROWSER as TEXT;

/// The `browser` command, on the PATH of the programs the agent runs.
pub struct Command;

impl leeway_core::eval::Environment for Command {
    fn name(&self) -> &str {
        "browser"
    }

    fn prepare(&self, _workdir: &Path) -> anyhow::Result<()> {
        Ok(())
    }

    fn describe(&self) -> Option<String> {
        Some(leeway_prompts::render("session/browser.md.jinja", ()))
    }

    fn tool_env(&self) -> ToolEnv {
        ToolEnv { vars: vec![], path: crate::cli::Shim::dir().into_iter().collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skill_has_a_name_and_says_to_ask_before_installing() {
        let meta = leeway_core::skills::front_matter(TEXT);
        assert_eq!(meta.get("name").map(String::as_str), Some("browser"));
        assert!(meta.get("description").is_some_and(|d| !d.is_empty()));
        assert!(TEXT.contains("Install nothing until they say yes"));
    }

    #[test]
    fn the_skill_names_every_command() {
        for cmd in [
            "open",
            "snapshot",
            "text",
            "click",
            "hover",
            "type",
            "select",
            "press",
            "scroll",
            "wait",
            "back",
            "forward",
            "reload",
            "eval",
            "screenshot",
            "dialog",
            "tabs",
            "tab",
            "close",
            "quit",
        ] {
            assert!(TEXT.contains(&format!("browser {cmd}")), "{cmd}");
            assert!(crate::cli::USAGE.contains(cmd), "unsupported command {cmd}");
        }
        for flag in ["--tab", "--timeout", "--new-tab", "--submit", "--append", "--double", "--right", "--full"] {
            assert!(TEXT.contains(flag) && crate::cli::USAGE.contains(flag), "{flag}");
        }
    }
}
