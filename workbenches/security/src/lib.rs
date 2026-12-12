//! The Security workbench: a security engagement is a normal Leeway project, and the workbench adds what bounds the
//! work. This first part keeps the engagement (targets, scope and rules of engagement) in the Engagement panel, gives
//! the agent tools to read it and check scope, and stops any call that would reach a target outside the scope, in
//! every approval mode ([`guard`]).
//!
//! It adds no testing, recon, scanning or exploitation tools.

pub mod engagement;
pub mod guard;
pub mod scope;
pub mod tools;

use leeway_core::plugin::Registry;
use leeway_core::tool::Tool;
use leeway_core::Config;
use leeway_workbench::{add_files, About, Panel, ViewKind, Workbench};
use std::path::Path;
use std::sync::Arc;

pub const NAME: &str = "security";

/// The Security workbench.
pub struct Security;

impl Workbench for Security {
    fn about(&self) -> About {
        About::new(NAME, "Security")
            .description("Keep a security engagement's targets, scope and rules of engagement")
            .summary(
                "Keep a security engagement's targets, scope and rules of engagement beside the chat. Leeway stops any \
                 call that would reach a target outside the scope, in every approval mode.",
            )
            .version("0.1.0")
            .starters(&["Read the engagement and plan the first day's work within scope", "Is this in scope? ", "Draft a scope change request to add "])
    }

    fn panels(&self) -> Vec<Panel> {
        vec![Panel::new("engagement", "Engagement", ViewKind::Engagement)]
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        tools::all()
    }

    fn files(&self) -> Vec<(&'static str, &'static str)> {
        vec![("INSTRUCTIONS.md", include_str!("../INSTRUCTIONS.md")), ("skills/engagement/SKILL.md", include_str!("../skills/engagement/SKILL.md"))]
    }

    fn register(&self, registry: &mut Registry, _config: &Config, dir: &Path) -> anyhow::Result<()> {
        for t in self.tools() {
            registry.add_tool(t);
        }
        registry.add_hook(Arc::new(guard::Guard { home: None }));
        add_files(registry, NAME, dir);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_the_engagement_panel_tools_and_files() {
        let s = Security;
        assert_eq!(s.about().name, NAME);
        assert_eq!(s.panels().len(), 1);
        assert!(s.panels()[0].view.app_drawn());
        assert_eq!(s.tools().len(), 4);
        assert!(s.files().iter().any(|(p, _)| *p == "skills/engagement/SKILL.md"));
    }
}
