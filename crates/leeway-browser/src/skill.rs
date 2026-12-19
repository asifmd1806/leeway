//! The browser skill: how the agent opens and works in pages, on this computer or an SSH host, and what it does when
//! no browser is installed there (asks the person before installing one). It ships inside Leeway, and is offered in
//! project chats while the browser is on, beside the browser tools.

use leeway_core::skills::{DirSkillSource, Skill, SkillSource};
use std::path::{Path, PathBuf};

/// The skill's text.
pub const TEXT: &str = include_str!("../skill/SKILL.md");

/// The folder the skill is written to, so the agent can read it as a file like any other skill.
pub fn dir() -> PathBuf {
    leeway_core::config::home().join("browsers").join("skills")
}

/// The browser skill, while the browser is on.
pub struct BrowserSkill;

impl SkillSource for BrowserSkill {
    fn skills(&self, cwd: &Path) -> Vec<Skill> {
        if !crate::sites::current().enabled {
            return vec![];
        }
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
}
