//! The Security workbench: a security engagement is a normal Leeway project, and the workbench adds what bounds the
//! work. The engagement ([`engagement`]), the assessments and the findings ([`assessments`]) are Markdown files in the
//! project folder that the agent records with bounded local review tools; the Engagement and
//! Assessments panels show them; Security blocks network and arbitrary execution tool calls in every approval
//! mode ([`guard`]). Reports ([`reports`]) pull them in. The vulnerability database ([`vulndb`])
//! lists reference metadata shared by every security project.
//!
//! It adds no testing, recon, scanning or exploitation tools.

pub mod activity;
pub mod assessments;
pub mod engagement;
pub mod guard;
pub mod reports;
pub mod review_input;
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
            .description("Review explicitly scoped local source, configuration and prepared evidence with assessment and reporting workflows")
            .summary(
                "Offline defensive review of explicitly listed local inputs, with evidence-aware assessment, remediation, reports \
                 and vulnerability reference metadata. Arbitrary execution and network tool calls are blocked.",
            )
            .version("0.2.0")
            .starters(&["Plan a defensive review of my prepared source files", "Review selected dependency manifests", "Summarize evidence and remediation priorities"])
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
            ("skills/defensive-scope/SKILL.md", include_str!("../skills/defensive-scope/SKILL.md")),
            ("skills/secure-code-review/SKILL.md", include_str!("../skills/secure-code-review/SKILL.md")),
            ("skills/dependency-review/SKILL.md", include_str!("../skills/dependency-review/SKILL.md")),
            ("skills/access-policy-review/SKILL.md", include_str!("../skills/access-policy-review/SKILL.md")),
            ("skills/configuration-review/SKILL.md", include_str!("../skills/configuration-review/SKILL.md")),
            ("skills/data-handling-review/SKILL.md", include_str!("../skills/data-handling-review/SKILL.md")),
            ("skills/incident-log-review/SKILL.md", include_str!("../skills/incident-log-review/SKILL.md")),
            ("skills/remediation-retest/SKILL.md", include_str!("../skills/remediation-retest/SKILL.md")),
        ]
    }

    fn register(&self, registry: &mut Registry, _config: &Config, dir: &Path) -> anyhow::Result<()> {
        for t in self.tools() {
            registry.add_tool(t);
        }
        registry.add_hook(Arc::new(guard::Guard));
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
        assert_eq!(s.tools().len(), 10);
        assert_eq!(s.files().len(), 13);
        assert!(s.files().iter().any(|(p, _)| *p == "skills/engagement/SKILL.md"));
        assert!(s.files().iter().any(|(p, _)| *p == "skills/assessment/SKILL.md"));
        assert!(s.files().iter().any(|(p, _)| *p == "skills/report/SKILL.md"));
        assert!(s.files().iter().any(|(p, _)| *p == "skills/vulnerabilities/SKILL.md"));
    }
}
