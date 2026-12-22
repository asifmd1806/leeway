//! The Security workbench: a security engagement is a normal Leeway project, and the workbench adds what bounds the
//! work. This first part keeps the engagement (targets, scope and rules of engagement) in the Engagement panel, gives
//! the agent tools to read it, check scope and add targets, and stops any call that would reach a target outside the
//! scope, in every approval mode ([`guard`]). Assessments and findings are Markdown files in the project folder
//! ([`assessments`]), listed in the Assessments panel; reports ([`reports`]) pull them in. The vulnerability database
//! ([`vulndb`]) lists known vulnerabilities and pointers to public exploits by product and version, shared by every
//! security project. CycloneDX SBOMs are imported into a project ([`sbom`]): their vulnerabilities join the database,
//! and their components are checked against it.
//!
//! It adds no testing, recon, scanning or exploitation tools.

pub mod activity;
pub mod assessments;
pub mod engagement;
pub mod guard;
pub mod reports;
pub mod sbom;
pub mod scope;
pub mod tools;
pub mod vulndb;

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
            .description("Keep a security engagement's targets, scope, rules of engagement, assessments and reports, with a database of known vulnerabilities")
            .summary(
                "Keep a security engagement's targets, scope and rules of engagement beside the chat, its assessments \
                 and findings as files in the project, reports that pull them in, and a database of known vulnerabilities and public \
                 exploits by product and version. Leeway stops any call that would \
                 reach a target outside the scope, in every approval mode.",
            )
            .version("0.1.0")
            .starters(&["Read the engagement and plan the first day's work within scope", "Which in-scope targets haven't been assessed yet?", "Is this in scope? "])
    }

    fn panels(&self) -> Vec<Panel> {
        vec![
            Panel::new("engagement", "Engagement", ViewKind::Engagement),
            Panel::new("assessments", "Assessments", ViewKind::Assessments),
            Panel::new("reports", "Reports", ViewKind::Reports),
            Panel::new("vulns", "Vulnerabilities", ViewKind::Vulns),
        ]
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        tools::all()
    }

    fn files(&self) -> Vec<(&'static str, &'static str)> {
        vec![
            ("INSTRUCTIONS.md", include_str!("../INSTRUCTIONS.md")),
            ("skills/engagement/SKILL.md", include_str!("../skills/engagement/SKILL.md")),
            ("skills/assessment/SKILL.md", include_str!("../skills/assessment/SKILL.md")),
            ("skills/report/SKILL.md", include_str!("../skills/report/SKILL.md")),
            ("skills/vulnerabilities/SKILL.md", include_str!("../skills/vulnerabilities/SKILL.md")),
        ]
    }

    fn net_limit(&self) -> Option<Arc<dyn leeway_core::sandbox::NetLimit>> {
        Some(Arc::new(guard::ScopeNet { home: None }))
    }

    fn register(&self, registry: &mut Registry, _config: &Config, dir: &Path) -> anyhow::Result<()> {
        for t in self.tools() {
            registry.add_tool(t);
        }
        registry.add_hook(Arc::new(guard::Guard { home: None }));
        if let Some(l) = self.net_limit() {
            registry.add_net_limit(l);
        }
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
        assert_eq!(s.panels().len(), 4);
        assert!(s.panels().iter().all(|p| p.view.app_drawn()));
        assert_eq!(s.tools().len(), 22);
        assert!(s.files().iter().any(|(p, _)| *p == "skills/engagement/SKILL.md"));
        assert!(s.files().iter().any(|(p, _)| *p == "skills/assessment/SKILL.md"));
        assert!(s.files().iter().any(|(p, _)| *p == "skills/report/SKILL.md"));
        assert!(s.files().iter().any(|(p, _)| *p == "skills/vulnerabilities/SKILL.md"));
    }
}
