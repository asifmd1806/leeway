//! Skill search: find the skills that fit a task among every skill a session has (the person's own, the project's,
//! plugins' and the workbench's), ranked the same way as tool search ([`super::score_texts`]: meaning and words,
//! the same model, the same `tool_search_threshold`).
//!
//! In a session the model calls `find_skills` with a few words; it answers each skill that matches well enough with
//! where it comes from, its description and the SKILL.md to read, or "No skill found". `leeway skills search WORDS`
//! does the same from the command line. The skills are read again on every call, so one added during a session is
//! found.

use super::{model, model_note, score_texts, ModelState, Settings};
use leeway_core::config::Config;
use leeway_core::plugin::Registry;
use leeway_core::skills::{Skill, SkillSource};
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

/// The tool's name.
pub const NAME: &str = "find_skills";
/// The most skills returned unless the call asks for another number.
pub const DEFAULT_LIMIT: usize = 10;

/// A skill that matched.
#[derive(Clone, Debug, Serialize)]
pub struct SkillHit {
    pub name: String,
    pub description: String,
    /// Where it comes from, in words: `your skills`, `project`, `plugin review`, `workbench dev`.
    pub source: String,
    /// Its SKILL.md.
    pub path: String,
    /// The match score, 0 to 1.
    pub score: f32,
    /// The meaning score, when the model was used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meaning: Option<f32>,
    pub words: f32,
}

/// What a skill search found.
#[derive(Clone, Debug, Serialize)]
pub struct SkillResults {
    pub query: String,
    /// The skills at or above the threshold, best first.
    pub hits: Vec<SkillHit>,
    /// `meaning and words`, or `words` when the model wasn't used.
    pub method: String,
    pub threshold: f32,
    /// How many skills were searched.
    pub searched: usize,
    /// Why the model wasn't used, when it wasn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Where a skill comes from, in words.
pub fn source_of(skill: &Skill, home: &Path, cwd: &Path) -> String {
    match leeway_core::skills::origin(&skill.path, home, cwd) {
        ("yours", _) => "your skills".into(),
        ("project", _) => "project".into(),
        (kind, name) if !name.is_empty() => format!("{kind} {name}"),
        (kind, _) => kind.to_string(),
    }
}

/// What search reads of a skill: its name's words and its description.
fn text_of(s: &Skill) -> String {
    let name = s.name.replace([':', '_', '-', '/'], " ");
    format!("{name}. {}", s.description)
}

/// Score `skills` against `query` and keep those at or above the threshold, best first.
pub fn search(skills: &[Skill], query: &str, settings: &Settings, model: &ModelState, home: &Path, cwd: &Path) -> SkillResults {
    let texts: Vec<String> = skills.iter().map(text_of).collect();
    let (scores, used) = score_texts(&texts, query, model);
    let mut hits: Vec<SkillHit> = skills
        .iter()
        .zip(scores)
        .map(|(k, s)| SkillHit {
            name: k.name.clone(),
            description: k.description.clone(),
            source: source_of(k, home, cwd),
            path: k.path.display().to_string(),
            score: s.score,
            meaning: s.meaning,
            words: s.words,
        })
        .collect();
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.name.cmp(&b.name)));
    hits.retain(|h| h.score >= settings.threshold && h.score > 0.0);
    hits.truncate(settings.limit.max(1));
    SkillResults {
        query: query.to_string(),
        hits,
        method: if used { "meaning and words".into() } else { "words".into() },
        threshold: settings.threshold,
        searched: skills.len(),
        note: model_note(model, used),
    }
}

/// Every skill scored, best first, with no threshold (`leeway skills search --all`).
pub fn rank_all(skills: &[Skill], query: &str, model: &ModelState, home: &Path, cwd: &Path) -> SkillResults {
    let s = Settings { threshold: 0.0, limit: skills.len().max(1), model: String::new() };
    let mut r = search(skills, query, &s, model, home, cwd);
    r.threshold = 0.0;
    r
}

fn pct(x: f32) -> String {
    format!("{}%", (x * 100.0).round() as i64)
}

/// The results as text for the model.
pub fn render(r: &SkillResults) -> String {
    let mut out = String::new();
    if r.hits.is_empty() {
        out.push_str("No skill found.");
    } else {
        out.push_str(&format!(
            "{} skill{} match \"{}\" (matched by {}; showing a match of {} or more). Read a skill's file before you \
             follow it:\n",
            r.hits.len(),
            if r.hits.len() == 1 { "" } else { "s" },
            r.query,
            r.method,
            pct(r.threshold)
        ));
        for (i, h) in r.hits.iter().enumerate() {
            out.push_str(&format!("{}. {} ({}), match {}\n   {}\n   File: {}\n", i + 1, h.name, h.source, pct(h.score), h.description, h.path));
        }
    }
    if let Some(n) = &r.note {
        out.push_str(&format!("\nNote: {n}."));
    }
    out.trim_end().to_string()
}

/// `find_skills`: searches the skills of the session it was added to.
pub struct FindSkillsTool {
    sources: Vec<Arc<dyn SkillSource>>,
    settings: Settings,
}

impl FindSkillsTool {
    /// The skills the model may use, read now.
    fn skills(&self, cwd: &Path) -> Vec<Skill> {
        leeway_core::skills::merge(&self.sources, cwd).into_iter().filter(|s| s.model_invocation).collect()
    }
}

impl Tool for FindSkillsTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: NAME.into(),
            description: "Find the skills that fit a task among this session's skills (the person's own, the \
                          project's, plugins' and the workbench's), by meaning and by words. Returns every skill \
                          that matches well enough, best first, with where it comes from, a match score, its \
                          description and the file to read, or \"No skill found\". Use it before a task when you \
                          don't know whether a skill covers it."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "The task, in a few words."},
                    "limit": {"type": "integer", "description": "The most skills to return (default 10)."}
                },
                "required": ["query"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let query = args.get("query").and_then(Value::as_str).unwrap_or("").trim();
        if query.is_empty() {
            return Err("find_skills: say what the task is in query".into());
        }
        let mut s = self.settings.clone();
        if let Some(l) = args.get("limit").and_then(Value::as_u64) {
            s.limit = (l as usize).clamp(1, 50);
        }
        let skills = self.skills(ctx.workdir);
        let r = search(&skills, query, &s, &model(&s.model), &leeway_core::config::home(), ctx.workdir);
        Ok(render(&r))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

/// Add `find_skills` to a session's registry, once its plugins and workbench are installed. Sessions with no skill
/// the model may use get none.
pub fn add_find_skills(r: &mut Registry, cwd: &Path, config: &Config) {
    if r.tools().iter().any(|t| t.spec().name == NAME) || !r.skills(cwd).iter().any(|s| s.model_invocation) {
        return;
    }
    let mut settings = Settings::from_config(config);
    settings.limit = DEFAULT_LIMIT;
    r.add_tool(Arc::new(FindSkillsTool { sources: r.skill_sources().to_vec(), settings }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::embed::{self, Embedder};
    use std::path::PathBuf;

    fn skill(name: &str, desc: &str) -> Skill {
        Skill { name: name.into(), description: desc.into(), path: PathBuf::from(format!("/w/.agents/skills/{name}/SKILL.md")), model_invocation: true }
    }

    fn sample() -> Vec<Skill> {
        vec![
            skill("pdf-forms", "Fill in PDF forms and read the fields of a PDF."),
            skill("release-notes", "Write release notes from the commits since the last tag."),
            skill("review:checklist", "Review a pull request against the team's checklist."),
            skill("spreadsheet", "Clean up and chart data in a spreadsheet."),
        ]
    }

    fn words_only() -> Settings {
        Settings { model: "off".into(), limit: DEFAULT_LIMIT, ..Settings::default() }
    }

    #[test]
    fn words_rank_skills_and_drop_poor_matches() {
        let home = PathBuf::from("/h");
        let r = search(&sample(), "review a pull request", &words_only(), &ModelState::Off, &home, Path::new("/w"));
        assert_eq!(r.method, "words");
        assert_eq!(r.hits.first().map(|h| h.name.as_str()), Some("review:checklist"), "{}", render(&r));
        assert!(r.hits.iter().all(|h| h.score >= 0.4));
        assert_eq!(r.searched, 4);
        let none = search(&sample(), "book a flight to Lisbon", &words_only(), &ModelState::Off, &home, Path::new("/w"));
        assert!(none.hits.is_empty());
        assert!(render(&none).starts_with("No skill found."), "{}", render(&none));
    }

    #[test]
    fn every_applicable_skill_comes_back_up_to_the_limit() {
        let mut list = sample();
        list.push(skill("pdf-merge", "Merge several PDF files into one PDF."));
        let home = PathBuf::from("/h");
        let r = search(&list, "pdf", &words_only(), &ModelState::Off, &home, Path::new("/w"));
        let names: Vec<&str> = r.hits.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.contains(&"pdf-forms") && names.contains(&"pdf-merge"), "{names:?}");
        let one = search(&list, "pdf", &Settings { limit: 1, ..words_only() }, &ModelState::Off, &home, Path::new("/w"));
        assert_eq!(one.hits.len(), 1);
    }

    #[test]
    fn meaning_finds_skills_words_miss() {
        let tmp = tempfile::tempdir().unwrap();
        // "changelog" and "release notes" share a direction; nothing else does.
        let vocab = ["[PAD]", "[UNK]", "changelog", "release", "notes", "write", "pdf", "forms", "review", "pull", "request", "spreadsheet", "chart"];
        let rows = vec![
            vec![0.0, 0.0, 0.0], vec![0.0, 0.0, 0.0],
            vec![1.0, 0.0, 0.0], vec![1.0, 0.1, 0.0], vec![0.9, 0.0, 0.1], vec![0.2, 0.2, 0.2],
            vec![0.0, 1.0, 0.0], vec![0.0, 1.0, 0.1], vec![0.0, 0.1, 1.0], vec![0.0, 0.0, 1.0],
            vec![0.0, 0.0, 1.0], vec![0.0, 0.7, 0.7], vec![0.0, 0.7, 0.7],
        ];
        embed::write_test_model(tmp.path(), &vocab, &rows).unwrap();
        let m = ModelState::Ready(Arc::new(Embedder::load(tmp.path()).unwrap()));
        let r = search(&sample(), "changelog", &Settings::default(), &m, Path::new("/h"), Path::new("/w"));
        assert_eq!(r.method, "meaning and words");
        assert_eq!(r.hits.first().map(|h| h.name.as_str()), Some("release-notes"), "{}", render(&r));
        assert!(r.hits.iter().all(|h| h.name == "release-notes"), "{}", render(&r));
    }

    #[test]
    fn rendered_results_name_the_source_and_file() {
        let home = PathBuf::from("/h");
        let mut list = sample();
        list.push(Skill { name: "mine".into(), description: "Fill PDF tax forms.".into(), path: home.join("skills/mine/SKILL.md"), model_invocation: true });
        list.push(Skill { name: "dev-test".into(), description: "Run the PDF tests.".into(), path: home.join("workbenches/dev/skills/t/SKILL.md"), model_invocation: true });
        let r = search(&list, "pdf forms", &words_only(), &ModelState::Off, &home, Path::new("/w"));
        let text = render(&r);
        assert!(text.contains("pdf-forms (project), match "), "{text}");
        assert!(text.contains("mine (your skills), match "), "{text}");
        assert!(text.contains("File: /h/skills/mine/SKILL.md"), "{text}");
        assert!(text.contains("Fill PDF tax forms."), "{text}");
        assert!(text.contains("Note: meaning match is off"), "{text}");
        let all = rank_all(&list, "pdf forms", &ModelState::Off, &home, Path::new("/w"));
        let names: Vec<&str> = all.hits.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(all.hits.iter().any(|h| h.source == "workbench dev"));
    }
}
