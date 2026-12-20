//! Skill search: find the skills that fit a task among every skill a session has (the person's own, the project's,
//! plugins' and the workbench's), ranked the same way as tool search ([`super::score_texts`]: meaning and words,
//! the same model, the same `tool_search_threshold`).
//!
//! In a session the model calls `find_skills` with a few words; it answers each skill that matches well enough with
//! where it comes from and its description, or "No skill found". Then `load_skill NAME` gives that skill's SKILL.md
//! and the other files in its folder, the way `mcp schema` follows `mcp search` for MCP tools. The skills are not
//! listed in the first message: the model finds them this way. `leeway skills search WORDS` searches from the
//! command line. The skills are read again on every call, so one added during a session is found.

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
/// The load tool's name.
pub const LOAD_NAME: &str = "load_skill";
/// The most of a SKILL.md that `load_skill` returns, in characters.
const LOAD_MAX_CHARS: usize = 60_000;
/// The most other files of a skill's folder that `load_skill` lists, and how deep it looks.
const LOAD_MAX_FILES: usize = 50;
const LOAD_MAX_DEPTH: usize = 3;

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
pub fn search(
    skills: &[Skill],
    query: &str,
    settings: &Settings,
    model: &ModelState,
    home: &Path,
    cwd: &Path,
) -> SkillResults {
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
            "{} skill{} match \"{}\" (matched by {}; showing a match of {} or more). Load a skill with load_skill before \
             you follow it:\n",
            r.hits.len(),
            if r.hits.len() == 1 { "" } else { "s" },
            r.query,
            r.method,
            pct(r.threshold)
        ));
        for (i, h) in r.hits.iter().enumerate() {
            out.push_str(&format!(
                "{}. {} ({}), match {}\n   {}\n   File: {}\n",
                i + 1,
                h.name,
                h.source,
                pct(h.score),
                h.description,
                h.path
            ));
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
                          that matches well enough, best first, with where it comes from, a match score and its \
                          description, or \"No skill found\". Skills aren't listed anywhere else, so use it before a \
                          task that a skill might cover, then load_skill with the skill's name to read it."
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

/// The other files of a skill's folder: paths relative to the folder, with sizes, at most [`LOAD_MAX_FILES`].
/// Hidden files and folders are left out. The second value is how many more there were.
fn folder_files(dir: &Path, skill_md: &Path) -> (Vec<(String, u64)>, usize) {
    fn walk(base: &Path, dir: &Path, depth: usize, skip: &Path, out: &mut Vec<(String, u64)>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let path = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if depth < LOAD_MAX_DEPTH {
                    walk(base, &path, depth + 1, skip, out);
                }
            } else if path != skip {
                let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                let rel = path.strip_prefix(base).unwrap_or(&path).display().to_string();
                out.push((rel, size));
            }
        }
    }
    let mut out = vec![];
    walk(dir, dir, 1, skill_md, &mut out);
    let more = out.len().saturating_sub(LOAD_MAX_FILES);
    out.truncate(LOAD_MAX_FILES);
    (out, more)
}

fn size_text(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    }
}

/// The names most like `name` among `skills`, at most three: names that contain it or that it contains, then the
/// best word matches of name and description.
fn closest(skills: &[Skill], name: &str, home: &Path, cwd: &Path) -> Vec<String> {
    let want = name.to_lowercase();
    let mut out: Vec<String> = skills
        .iter()
        .filter(|s| {
            let n = s.name.to_lowercase();
            n.contains(&want) || want.contains(&n)
        })
        .map(|s| s.name.clone())
        .collect();
    let query = name.replace([':', '_', '-', '/'], " ");
    for h in rank_all(skills, &query, &ModelState::Off, home, cwd).hits {
        if h.score > 0.0 && !out.contains(&h.name) {
            out.push(h.name);
        }
    }
    out.truncate(3);
    out
}

/// `load_skill NAME` as text: the skill's SKILL.md in full, then the other files of its folder. `skills` are the
/// ones the model may use; `hidden` are the ones kept for the person, named so the answer can say why.
pub fn load(skills: &[Skill], hidden: &[Skill], name: &str, home: &Path, cwd: &Path) -> String {
    let name = name.trim().trim_start_matches('/');
    let found =
        skills.iter().find(|s| s.name == name).or_else(|| skills.iter().find(|s| s.name.eq_ignore_ascii_case(name)));
    let Some(skill) = found else {
        if hidden.iter().any(|s| s.name.eq_ignore_ascii_case(name)) {
            return format!(
                "The skill {name} is kept for the person to start themselves (/{name}); it can't be loaded."
            );
        }
        let near = closest(skills, name, home, cwd);
        return if near.is_empty() {
            format!("No skill named {name}. Use find_skills to search by task.")
        } else {
            format!("No skill named {name}. Closest: {}. Use find_skills to search by task.", near.join(", "))
        };
    };
    let text = match std::fs::read_to_string(&skill.path) {
        Ok(t) => t,
        Err(e) => return format!("The skill {} couldn't be read ({}): {e}", skill.name, skill.path.display()),
    };
    let mut out = format!("Skill {} ({}), file {}\n\n", skill.name, source_of(skill, home, cwd), skill.path.display());
    if text.chars().count() > LOAD_MAX_CHARS {
        out.extend(text.chars().take(LOAD_MAX_CHARS));
        out.push_str(&format!("\n\n[Cut at {LOAD_MAX_CHARS} characters; read the file for the rest.]"));
    } else {
        out.push_str(text.trim_end());
    }
    if let Some(dir) = skill.path.parent() {
        let (files, more) = folder_files(dir, &skill.path);
        if !files.is_empty() {
            out.push_str(&format!(
                "\n\nOther files in the skill's folder {} (read one when the skill calls for it):\n",
                dir.display()
            ));
            for (path, size) in &files {
                out.push_str(&format!("- {path} ({})\n", size_text(*size)));
            }
            if more > 0 {
                out.push_str(&format!("- and {more} more\n"));
            }
        }
    }
    out.trim_end().to_string()
}

/// `load_skill`: gives a skill of the session it was added to, found by name.
pub struct LoadSkillTool {
    sources: Vec<Arc<dyn SkillSource>>,
}

impl Tool for LoadSkillTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: LOAD_NAME.into(),
            description: "Load a skill by its name, as find_skills gives it. Returns the skill's instructions \
                          (its SKILL.md) in full and a list of the other files in its folder. Follow the \
                          instructions for the task; read another of its files only when they call for it."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string", "description": "The skill's name."}
                },
                "required": ["name"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let name = args.get("name").and_then(Value::as_str).unwrap_or("").trim();
        if name.is_empty() {
            return Err("load_skill: give the skill's name in name".into());
        }
        let (skills, hidden): (Vec<Skill>, Vec<Skill>) =
            leeway_core::skills::merge(&self.sources, ctx.workdir).into_iter().partition(|s| s.model_invocation);
        Ok(load(&skills, &hidden, name, &leeway_core::config::home(), ctx.workdir))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

/// Add `find_skills` and `load_skill` to a session's registry, once its plugins and workbench are installed. Sessions with no skill
/// the model may use get neither.
pub fn add_find_skills(r: &mut Registry, cwd: &Path, config: &Config) {
    if !r.skills(cwd).iter().any(|s| s.model_invocation) {
        return;
    }
    let names: Vec<String> = r.tools().iter().map(|t| t.spec().name).collect();
    if !names.iter().any(|n| n == NAME) {
        let mut settings = Settings::from_config(config);
        settings.limit = DEFAULT_LIMIT;
        r.add_tool(Arc::new(FindSkillsTool { sources: r.skill_sources().to_vec(), settings }));
    }
    if !names.iter().any(|n| n == LOAD_NAME) {
        r.add_tool(Arc::new(LoadSkillTool { sources: r.skill_sources().to_vec() }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::embed::{self, Embedder};
    use std::path::PathBuf;

    fn skill(name: &str, desc: &str) -> Skill {
        Skill {
            name: name.into(),
            description: desc.into(),
            path: PathBuf::from(format!("/w/.agents/skills/{name}/SKILL.md")),
            model_invocation: true,
        }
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
        let none =
            search(&sample(), "book a flight to Lisbon", &words_only(), &ModelState::Off, &home, Path::new("/w"));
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
        let one =
            search(&list, "pdf", &Settings { limit: 1, ..words_only() }, &ModelState::Off, &home, Path::new("/w"));
        assert_eq!(one.hits.len(), 1);
    }

    #[test]
    fn meaning_finds_skills_words_miss() {
        let tmp = tempfile::tempdir().unwrap();
        // "changelog" and "release notes" share a direction; nothing else does.
        let vocab = [
            "[PAD]",
            "[UNK]",
            "changelog",
            "release",
            "notes",
            "write",
            "pdf",
            "forms",
            "review",
            "pull",
            "request",
            "spreadsheet",
            "chart",
        ];
        let rows = vec![
            vec![0.0, 0.0, 0.0],
            vec![0.0, 0.0, 0.0],
            vec![1.0, 0.0, 0.0],
            vec![1.0, 0.1, 0.0],
            vec![0.9, 0.0, 0.1],
            vec![0.2, 0.2, 0.2],
            vec![0.0, 1.0, 0.0],
            vec![0.0, 1.0, 0.1],
            vec![0.0, 0.1, 1.0],
            vec![0.0, 0.0, 1.0],
            vec![0.0, 0.0, 1.0],
            vec![0.0, 0.7, 0.7],
            vec![0.0, 0.7, 0.7],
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
        list.push(Skill {
            name: "mine".into(),
            description: "Fill PDF tax forms.".into(),
            path: home.join("skills/mine/SKILL.md"),
            model_invocation: true,
        });
        list.push(Skill {
            name: "dev-test".into(),
            description: "Run the PDF tests.".into(),
            path: home.join("workbenches/dev/skills/t/SKILL.md"),
            model_invocation: true,
        });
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

    #[test]
    fn load_gives_the_skill_file_and_its_other_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".agents/skills/pdf-forms");
        std::fs::create_dir_all(dir.join("scripts")).unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            "---\nname: pdf-forms\ndescription: Fill PDF forms.\n---\nRun scripts/fill.py.\n",
        )
        .unwrap();
        std::fs::write(dir.join("scripts/fill.py"), "print(1)\n").unwrap();
        std::fs::write(dir.join("reference.md"), "x".repeat(2048)).unwrap();
        std::fs::write(dir.join(".git/HEAD"), "x").unwrap();
        let k = Skill {
            name: "pdf-forms".into(),
            description: "Fill PDF forms.".into(),
            path: dir.join("SKILL.md"),
            model_invocation: true,
        };
        let hidden = Skill {
            name: "sign-pdf".into(),
            description: "Sign.".into(),
            path: dir.join("SKILL.md"),
            model_invocation: false,
        };
        let skills = vec![k, skill("release-notes", "Write release notes.")];
        let out = load(&skills, std::slice::from_ref(&hidden), "pdf-forms", Path::new("/h"), tmp.path());
        assert!(out.starts_with("Skill pdf-forms (project), file "), "{out}");
        assert!(out.contains("Run scripts/fill.py."), "{out}");
        assert!(out.contains("- reference.md (2.0 KB)"), "{out}");
        assert!(out.contains("- scripts/fill.py (9 B)"), "{out}");
        assert!(!out.contains(".git"), "{out}");
        assert!(!out.contains("- SKILL.md"), "{out}");
        assert!(load(&skills, &[], "PDF-Forms", Path::new("/h"), tmp.path()).starts_with("Skill pdf-forms"));

        let miss = load(&skills, &[], "pdf", Path::new("/h"), tmp.path());
        assert!(miss.starts_with("No skill named pdf. Closest: pdf-forms."), "{miss}");
        let none = load(&skills, &[], "flights", Path::new("/h"), tmp.path());
        assert!(none.starts_with("No skill named flights. Use find_skills"), "{none}");
        let kept = load(&skills, &[hidden], "sign-pdf", Path::new("/h"), tmp.path());
        assert!(kept.contains("can't be loaded"), "{kept}");
    }
}
