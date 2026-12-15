//! The Studio workbench: video editing in a Leeway project. Each edit is a folder in the project's `edits/` folder,
//! and the agent edits it with Cutlass's tools ([`tools`]), run by [`leeway_studio`]: it reads and changes the
//! timeline, undoes, looks at frames and exports movies and stills, drawing on the GPU or the CPU as the person picks
//! in Settings > Studio.

pub mod media;
pub mod panel;
pub mod tools;
pub mod voices;

use leeway_core::tool::Tool;
use leeway_workbench::{About, Choice, Panel, ViewKind, Workbench};
use std::sync::Arc;

pub const NAME: &str = "studio";

/// The Studio workbench.
pub struct Studio;

/// Settings > Studio's "Render on": where pictures and effect clips are drawn.
pub fn render_choice() -> Choice {
    let words: Vec<&str> = leeway_studio::RenderOn::ALL.iter().map(|r| r.label()).collect();
    Choice::new("render_on", "Render on", &words)
}

/// The person's pick for "Render on".
pub fn render_on() -> leeway_studio::RenderOn {
    leeway_studio::RenderOn::from_label(&leeway_workbench::chosen(NAME, &render_choice()))
}

impl Workbench for Studio {
    fn about(&self) -> About {
        About::new(NAME, "Studio")
            .description("Edit video with the agent: cut, arrange, title, colour, mix and export")
            .summary(
                "Edit video in the project with the agent: it cuts and arranges clips, adds titles, effects, \
                 transitions and colour, mixes and levels the sound, looks at frames to check its work, and exports \
                 movies and stills. Edits are kept in the project's edits folder.",
            )
            .version("0.1.0")
            .starters(&["Make a new edit from the clips in this folder", "Cut the pauses out of this interview", "Export the edit for YouTube"])
    }

    fn panels(&self) -> Vec<Panel> {
        vec![Panel::new("edit", "Edit", ViewKind::Edit), Panel::new("media", "Media", ViewKind::Media), Panel::new("exports", "Exports", ViewKind::Exports)]
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        tools::all()
    }

    fn files(&self) -> Vec<(&'static str, &'static str)> {
        vec![
            ("INSTRUCTIONS.md", include_str!("../INSTRUCTIONS.md")),
            ("skills/captions/SKILL.md", include_str!("../skills/captions/SKILL.md")),
            ("skills/remove-pauses/SKILL.md", include_str!("../skills/remove-pauses/SKILL.md")),
            ("skills/motion-graphics/SKILL.md", include_str!("../skills/motion-graphics/SKILL.md")),
            ("skills/product-demo/SKILL.md", include_str!("../skills/product-demo/SKILL.md")),
            ("skills/project-setup/SKILL.md", include_str!("../skills/project-setup/SKILL.md")),
            ("skills/rough-cut/SKILL.md", include_str!("../skills/rough-cut/SKILL.md")),
            ("skills/vertical-short/SKILL.md", include_str!("../skills/vertical-short/SKILL.md")),
        ]
    }

    fn choices(&self) -> Vec<Choice> {
        vec![render_choice()]
    }
}

#[cfg(test)]
mod tests {
    use leeway_workbench::Workbench;

    /// Each skill names its own folder and says what it is for, and only Studio's tools are named in it.
    #[test]
    fn the_skills_are_named_for_their_folders() {
        let skills: Vec<_> = super::Studio.files().into_iter().filter(|(path, _)| path.starts_with("skills/")).collect();
        assert_eq!(skills.len(), 7);
        for (path, text) in skills {
            let folder = path.split('/').nth(1).unwrap();
            assert!(text.starts_with(&format!("---\nname: {folder}\ndescription: ")), "{path}");
            for word in text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')) {
                assert!(!word.starts_with("draft.") && !word.starts_with("speech.") && !word.starts_with("player."), "{path}: {word}");
            }
        }
    }
}
