//! Agents: named roles the `subagent` tool can hand a task to.
//!
//! An agent is a Markdown file whose front matter names it and says what it is for, with the instructions it works by
//! as the body:
//!
//! ```text
//! ---
//! name: reviewer
//! description: Reviews a change for bugs before it is merged
//! model: anthropic/claude-opus-5-5
//! effort: high
//! ---
//! Read the diff, then ...
//! ```
//!
//! They live in `~/.leeway/agents/` (the person's own, for every session) and, when project files are loaded, in the
//! repository's and the working folder's `.leeway/agents/`. A later folder's agent replaces an earlier one with the
//! same name. A subagent run as an agent gets the instructions added to its system prompt, and its session records
//! the agent's name (see [`crate::session::Meta::agent`]), so the runs of each agent can be found again.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The longest instructions read from one agent file, in characters.
pub const MAX_INSTRUCTIONS: usize = 40_000;

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct AgentDef {
    pub name: String,
    pub description: String,
    /// The model it runs on, `provider/model` from the models file; None: the model the agent picks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The reasoning effort it runs with; None: the one the agent picks, or the model's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub instructions: String,
    pub path: PathBuf,
    /// `user` (`~/.leeway/agents`) or `project` (a `.leeway/agents` folder of the repository or working folder).
    pub scope: &'static str,
}

/// The folders agents are read from, in order, with the scope of each.
pub fn dirs(cwd: &Path, project: bool) -> Vec<(PathBuf, &'static str)> {
    let mut out = vec![(crate::config::home().join("agents"), "user")];
    if project {
        let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
        let mut bases = vec![];
        if let Some(root) = crate::skills::git_root(&cwd) {
            bases.push(root);
        }
        if !bases.contains(&cwd) {
            bases.push(cwd);
        }
        for b in bases {
            out.push((b.join(".leeway").join("agents"), "project"));
        }
    }
    out
}

/// The folder a new project agent goes in: the working folder's `.leeway/agents`.
pub fn project_dir(cwd: &Path) -> PathBuf {
    cwd.join(".leeway").join("agents")
}

/// Every agent a session in `cwd` can use, by name.
pub fn load(cwd: &Path, project: bool) -> Vec<AgentDef> {
    let mut found: BTreeMap<String, AgentDef> = BTreeMap::new();
    for (dir, scope) in dirs(cwd, project) {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "md") && p.is_file())
            .collect();
        files.sort();
        for f in files {
            let Ok(text) = std::fs::read_to_string(&f) else { continue };
            if let Some(a) = parse(&f, &text, scope) {
                found.insert(a.name.clone(), a);
            }
        }
    }
    found.into_values().collect()
}

/// One agent file. The name comes from `name:` or the file's name; a file with neither is skipped.
pub fn parse(path: &Path, text: &str, scope: &'static str) -> Option<AgentDef> {
    let meta = crate::skills::front_matter(text);
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string());
    let name = meta.get("name").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).or(stem)?;
    let description: String = meta
        .get("description")
        .map(|d| d.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
        .chars()
        .take(500)
        .collect();
    // `tier:` from older files is ignored: fast, standard and deep are gone.
    let field = |k: &str| meta.get(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let model = field("model");
    let effort = field("effort").map(|e| e.to_ascii_lowercase());
    let instructions: String = body(text).trim().chars().take(MAX_INSTRUCTIONS).collect();
    Some(AgentDef { name, description, model, effort, instructions, path: path.to_path_buf(), scope })
}

/// The text after the front matter (all of it when there is none).
fn body(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else { return text };
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        at += line.len();
        if line.trim() == "---" {
            return &rest[at..];
        }
    }
    text
}

/// A name an agent file may have: lowercase letters, digits and `-`, starting with a letter, at most 48 long.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase())
        && name.len() <= 48
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The text of an agent file.
pub fn render(name: &str, description: &str, model: Option<&str>, effort: Option<&str>, instructions: &str) -> String {
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = format!("---\nname: {name}\ndescription: {}\n", one_line(description));
    for (k, v) in [("model", model), ("effort", effort)] {
        if let Some(v) = v.map(one_line).filter(|v| !v.is_empty()) {
            out.push_str(&format!("{k}: {v}\n"));
        }
    }
    out.push_str("---\n\n");
    out.push_str(instructions.trim());
    out.push('\n');
    out
}

/// The text added to the system prompt of a subagent run as `agent` (`prompts/session/agent-role.md.jinja`).
pub fn prompt_addition(agent: &AgentDef) -> String {
    crate::system_prompt::SystemPrompt {
        base_prompt: Some(""),
        agent_source: Some(crate::system_prompt::AgentRole { name: &agent.name, instructions: agent.instructions.trim() }),
        ..Default::default()
    }
    .render()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_front_matter_and_body() {
        let a = parse(
            Path::new("/x/rev.md"),
            "---\nname: reviewer\ndescription: Finds\n  bugs\ntier: deep\nmodel: anthropic/claude-opus-5-5\neffort: High\n---\n\nRead the diff.\n",
            "project",
        )
        .unwrap();
        assert_eq!(a.name, "reviewer");
        assert_eq!(a.description, "Finds bugs");
        // `tier:` from older files is ignored.
        assert_eq!((a.model.as_deref(), a.effort.as_deref()), (Some("anthropic/claude-opus-5-5"), Some("high")));
        assert_eq!(a.instructions, "Read the diff.");
    }

    #[test]
    fn name_from_file_and_no_front_matter() {
        let a = parse(Path::new("/x/helper.md"), "Just help.", "user").unwrap();
        assert_eq!(a.name, "helper");
        assert_eq!(a.instructions, "Just help.");
        assert_eq!((a.model, a.effort), (None, None));
    }

    #[test]
    fn render_round_trips() {
        let text = render("writer", "Writes\ndocs", Some("groq/small"), None, "Be clear.\n");
        assert!(!text.contains("effort:"));
        let a = parse(Path::new("/x/writer.md"), &text, "project").unwrap();
        assert_eq!(
            (a.name.as_str(), a.description.as_str(), a.model.as_deref(), a.instructions.as_str()),
            ("writer", "Writes docs", Some("groq/small"), "Be clear.")
        );
    }

    #[test]
    fn names() {
        assert!(valid_name("code-reviewer2"));
        assert!(!valid_name("Reviewer"));
        assert!(!valid_name("2x"));
        assert!(!valid_name("a/b"));
        assert!(!valid_name(""));
    }

    #[test]
    fn project_agent_replaces_user_agent() {
        let t = tempfile::tempdir().unwrap();
        let dir = project_dir(t.path());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.md"), render("a", "project one", None, None, "P")).unwrap();
        let got = load(t.path(), true);
        assert_eq!(got.iter().filter(|a| a.name == "a").count(), 1);
        assert_eq!(got.iter().find(|a| a.name == "a").unwrap().scope, "project");
        assert!(load(t.path(), false).iter().all(|a| a.scope == "user"));
    }
}
