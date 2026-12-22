//! The browser skill: how the agent opens and works in pages with the `browser` command, on this computer or an SSH
//! host, and what it does when no browser is installed there (asks the person before installing one). It ships
//! inside Leeway and is offered in project chats, with [`Command`], which puts the `browser` command on the PATH of
//! the agent's bash.

use leeway_core::skills::{DirSkillSource, Skill, SkillSource};
use leeway_core::tool::ToolEnv;
use std::path::{Path, PathBuf};

/// The skill's text.
pub const TEXT: &str = include_str!("../skill/SKILL.md");

/// The folder the skill is written to, so the agent can read it as a file like any other skill.
pub fn dir() -> PathBuf {
    leeway_core::config::home().join("browsers").join("skills")
}

/// The browser skill.
pub struct BrowserSkill;

impl SkillSource for BrowserSkill {
    fn skills(&self, cwd: &Path) -> Vec<Skill> {
        let root = dir();
        let file = root.join("browser").join("SKILL.md");
        // Written again whenever Leeway's copy differs (a new version, or an edit to the file).
        if std::fs::read_to_string(&file).ok().as_deref() != Some(TEXT) {
            let _ = std::fs::create_dir_all(root.join("browser"));
            let _ = std::fs::write(&file, TEXT);
        }
        DirSkillSource { dirs: vec![root] }.skills(cwd)
    }
}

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
        Some(
            "Browser: the `browser` command in bash opens and drives the browser installed on the computer this chat runs on, in a \
             window the person sees (`browser open URL`, then `browser snapshot`, `browser click REF` and the rest). \
             When the person asks to open the browser or a page, use it. Load the browser skill first for how."
                .into(),
        )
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
            "type",
            "select",
            "press",
            "scroll",
            "wait",
            "screenshot",
            "dialog",
            "tabs",
            "quit",
        ] {
            assert!(TEXT.contains(&format!("browser {cmd}")), "{cmd}");
        }
    }
}
