//! The Studio workbench: video editing in a Leeway project. Each edit is a folder in the project's `edits/` folder,
//! and the agent edits it with Cutlass's tools ([`tools`]), run by [`leeway_studio`]: it reads and changes the
//! timeline, undoes, looks at frames and exports movies and stills, drawing on the GPU or the CPU as the person picks
//! in Settings > Studio.

pub mod jobs;
pub mod media;
pub mod panel;
pub mod tools;
pub mod voices;

use leeway_core::config::Config;
use leeway_core::hooks::{Hook, SessionEvent};
use leeway_core::plugin::Registry;
use leeway_core::tool::Tool;
use leeway_workbench::{About, Choice, Panel, ViewKind, Workbench};
use std::path::Path;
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
            .version("0.1.1")
            .starters(&[
                "Make a new edit from the clips in this folder",
                "Cut the pauses out of this interview",
                "Export the edit for YouTube",
            ])
    }

    fn panels(&self) -> Vec<Panel> {
        vec![
            Panel::new("edit", "Edit", ViewKind::Edit),
            Panel::new("media", "Media", ViewKind::Media),
            Panel::new("exports", "Exports", ViewKind::Exports),
        ]
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        tools::all()
    }

    fn register(&self, registry: &mut Registry, config: &Config, dir: &Path) -> anyhow::Result<()> {
        for t in self.tools() {
            registry.add_tool(t);
        }
        leeway_workbench::add_files(registry, NAME, dir);
        registry.add_hook(Arc::new(FollowJobs { config: config.clone() }));
        Ok(())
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
            ("skills/media/SKILL.md", MEDIA_SKILL),
            ("skills/film-screenplay/SKILL.md", include_str!("../skills/film-screenplay/SKILL.md")),
            ("skills/film-continuity/SKILL.md", include_str!("../skills/film-continuity/SKILL.md")),
            ("skills/film-cinematography/SKILL.md", include_str!("../skills/film-cinematography/SKILL.md")),
            ("skills/film-lighting-art/SKILL.md", include_str!("../skills/film-lighting-art/SKILL.md")),
            ("skills/film-performance/SKILL.md", include_str!("../skills/film-performance/SKILL.md")),
            ("skills/film-editing/SKILL.md", include_str!("../skills/film-editing/SKILL.md")),
            ("skills/film-sound/SKILL.md", include_str!("../skills/film-sound/SKILL.md")),
            ("skills/film-direction/SKILL.md", include_str!("../skills/film-direction/SKILL.md")),
            ("skills/film-storyboard/SKILL.md", include_str!("../skills/film-storyboard/SKILL.md")),
            ("skills/film-production-design/SKILL.md", include_str!("../skills/film-production-design/SKILL.md")),
            ("skills/film-vfx/SKILL.md", include_str!("../skills/film-vfx/SKILL.md")),
            ("skills/film-finishing/SKILL.md", include_str!("../skills/film-finishing/SKILL.md")),
            ("skills/film-genre-tone/SKILL.md", include_str!("../skills/film-genre-tone/SKILL.md")),
        ]
    }

    fn choices(&self) -> Vec<Choice> {
        vec![render_choice()]
    }
}

/// The media skill: how the agent makes pictures, video and sound with the media tools.
pub const MEDIA_SKILL: &str = include_str!("../skills/media/SKILL.md");

/// What a project outside Studio gets when media generation is on for it: the media tools, the media skill and the
/// hook that follows its chats' jobs again after a restart.
pub fn media_for(registry: &mut Registry, config: &Config) {
    for t in tools::media() {
        registry.add_tool(t);
    }
    registry.add_skill_source(Arc::new(MediaSkill));
    registry.add_hook(Arc::new(FollowJobs { config: config.clone() }));
}

/// The media skill, written where the agent can read it as a file like any other skill.
struct MediaSkill;

impl leeway_core::skills::SkillSource for MediaSkill {
    fn skills(&self, cwd: &Path) -> Vec<leeway_core::skills::Skill> {
        let root = leeway_core::config::home().join("media").join("skills");
        let file = root.join("media").join("SKILL.md");
        // Written again whenever Leeway's copy differs (a new version, or an edit to the file).
        if std::fs::read_to_string(&file).ok().as_deref() != Some(MEDIA_SKILL) {
            let _ = std::fs::create_dir_all(root.join("media"));
            let _ = std::fs::write(&file, MEDIA_SKILL);
        }
        leeway_core::skills::DirSkillSource { dirs: vec![root] }.skills(cwd)
    }
}

/// Follows a chat's media jobs again when it starts or the person writes, so a job that was being made when Leeway
/// stopped is saved once it is done (see [`jobs`]).
struct FollowJobs {
    config: Config,
}

impl FollowJobs {
    fn resume(&self, ev: &SessionEvent<'_>) {
        let dir = leeway_core::session::Session::root().join(ev.session);
        if dir.join(".state").join("jobs.json").is_file() {
            jobs::resume(&jobs::Place::new(&dir, ev.cwd, &self.config), &self.config);
        }
    }
}

impl Hook for FollowJobs {
    fn name(&self) -> String {
        "studio media jobs".into()
    }

    fn handles(&self, event: &str) -> bool {
        matches!(event, "on_session_start" | "on_user_prompt")
    }

    fn on_session_start(&self, ev: &SessionEvent<'_>) {
        self.resume(ev);
    }

    fn on_user_prompt(&self, ev: &SessionEvent<'_>, _prompt: &str) {
        self.resume(ev);
    }
}

#[cfg(test)]
mod tests {
    use leeway_workbench::Workbench;

    /// Each skill names its own folder and says what it is for, and only Studio's tools are named in it.
    #[test]
    fn a_project_outside_studio_gets_the_media_tools_and_skill() {
        let (_one, dir) = crate::media::tests::home();
        let mut r = leeway_core::plugin::Registry::default();
        super::media_for(&mut r, &leeway_core::config::Config::default());
        let names: Vec<String> = r.tools().iter().map(|t| t.spec().name).collect();
        assert_eq!(names, ["media_generate", "media_video_capabilities", "media_jobs", "media_wait", "media_cancel"]);
        assert!(r.skills(dir.path()).iter().any(|s| s.name == "media"));
    }

    #[test]
    fn the_skills_are_named_for_their_folders() {
        let skills: Vec<_> =
            super::Studio.files().into_iter().filter(|(path, _)| path.starts_with("skills/")).collect();
        assert_eq!(skills.len(), 21);
        for (path, text) in skills {
            let folder = path.split('/').nth(1).unwrap();
            assert!(text.starts_with(&format!("---\nname: {folder}\ndescription: ")), "{path}");
            for word in text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')) {
                assert!(
                    !word.starts_with("draft.") && !word.starts_with("speech.") && !word.starts_with("player."),
                    "{path}: {word}"
                );
            }
        }
    }

    #[test]
    fn studio_registration_offers_modular_filmmaking_skills_from_installed_files() {
        let folder = tempfile::tempdir().unwrap();
        let studio = super::Studio;
        for (path, text) in studio.files() {
            let path = folder.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let mut registry = leeway_core::plugin::Registry::default();
        studio.register(&mut registry, &leeway_core::Config::default(), folder.path()).unwrap();
        let skills = registry.skills(folder.path());
        assert_eq!(skills.len(), 21);
        let film: Vec<_> = skills.iter().filter(|s| s.name.starts_with("film-")).collect();
        assert_eq!(film.len(), 13);
        let names: Vec<_> = film.iter().map(|s| s.name.as_str()).collect();
        for name in ["film-direction", "film-storyboard", "film-production-design", "film-vfx", "film-finishing", "film-genre-tone"] {
            assert!(names.contains(&name), "{name}");
        }
        for name in ["film-action", "film-comedy", "film-drama", "film-anime-pacing", "film-mobile-stories"] {
            assert!(!names.contains(&name), "{name}");
        }
        for skill in film {
            assert!(skill.model_invocation && !skill.description.is_empty(), "{skill:?}");
            assert!(skill.path.starts_with(folder.path().join("skills")));
        }
        let note = leeway_core::skills::skills_note(&skills).unwrap();
        assert!(note.contains("21 skill") && note.contains("find_skills"));
        assert!(!note.contains("film-continuity"));
    }
}
