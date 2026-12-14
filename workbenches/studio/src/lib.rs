//! The Studio workbench: video editing in a Leeway project. Each edit is a folder in the project's `edits/` folder,
//! and the agent edits it with Cutlass's tools ([`tools`]), run by [`leeway_studio`]: it reads and changes the
//! timeline, undoes, looks at frames and exports movies and stills, drawing on the GPU or the CPU as the person picks
//! in Settings > Studio.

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
        vec![("INSTRUCTIONS.md", include_str!("../INSTRUCTIONS.md"))]
    }

    fn choices(&self) -> Vec<Choice> {
        vec![render_choice()]
    }
}
