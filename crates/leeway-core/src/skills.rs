//! Skills in the Agent Skills format: a directory with a `SKILL.md` that opens with a `name:` and a `description:`.
//! When the session has `find_skills` and `load_skill`, the model is told only how many skills there are and finds and
//! loads one when its task needs it; otherwise it is told where each skill is. Nothing is injected otherwise.
//!
//! Skills distilled by other tools (from experience, from tutorials, or trained for a frozen agent) drop in as
//! directories, or come from a custom [`SkillSource`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    /// False when the SKILL.md says `disable-model-invocation: true`: kept for the person, not offered to the model.
    pub model_invocation: bool,
}

/// Where skills come from.
pub trait SkillSource: Send + Sync {
    fn skills(&self, cwd: &Path) -> Vec<Skill>;
}

/// The `key: value` lines between the two `---` lines that open a SKILL.md. A value may be quoted, or continue on
/// indented lines after `>` or `|`. Nothing else of YAML is read.
pub fn front_matter(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return out;
    }
    let mut key: Option<String> = None;
    for line in lines {
        if line.trim() == "---" {
            break;
        }
        if let Some(k) = &key {
            if line.starts_with(' ') || line.starts_with('\t') {
                let v: &mut String = out.get_mut(k).expect("key inserted");
                *v = format!("{} {}", v, line.trim()).trim().to_string();
                continue;
            }
        }
        let Some((name, value)) = line.split_once(':') else { continue };
        let name = name.trim();
        if name.is_empty() || name.starts_with('#') {
            continue;
        }
        let value = value.trim();
        let value = if matches!(value, ">" | "|" | ">-" | "|-") {
            String::new()
        } else {
            value.trim_matches(|c| c == '"' || c == '\'').to_string()
        };
        out.insert(name.to_string(), value);
        key = Some(name.to_string());
    }
    out
}

/// Skills found in a list of directories; a later directory's skill replaces an earlier one with the same name.
#[derive(Clone, Debug, Default)]
pub struct DirSkillSource {
    pub dirs: Vec<PathBuf>,
}

impl DirSkillSource {
    /// The person's own skills (`~/.leeway/skills`), then, when `project`, the repository's and cwd's
    /// `.agents/skills` and `.leeway/skills`.
    pub fn standard(cwd: &Path, project: bool) -> DirSkillSource {
        let mut dirs = vec![crate::config::home().join("skills")];
        if project {
            let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
            let mut bases = vec![];
            if let Some(root) = git_root(&cwd) {
                bases.push(root);
            }
            if !bases.contains(&cwd) {
                bases.push(cwd);
            }
            for b in bases {
                dirs.push(b.join(".agents").join("skills"));
                dirs.push(b.join(".leeway").join("skills"));
            }
        }
        DirSkillSource { dirs }
    }
}

impl SkillSource for DirSkillSource {
    fn skills(&self, _cwd: &Path) -> Vec<Skill> {
        let mut found: BTreeMap<String, Skill> = BTreeMap::new();
        for root in &self.dirs {
            let Ok(rd) = std::fs::read_dir(root) else { continue };
            let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path().join("SKILL.md"))).collect();
            entries.sort();
            for f in entries {
                let Ok(text) = std::fs::read_to_string(&f) else { continue };
                let head: String = text.chars().take(8000).collect();
                let meta = front_matter(&head);
                let dir_name = f.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string());
                let name = meta.get("name").filter(|s| !s.is_empty()).cloned().or(dir_name).unwrap_or_default();
                let description: String = meta
                    .get("description")
                    .map(|d| d.split_whitespace().collect::<Vec<_>>().join(" "))
                    .unwrap_or_default()
                    .chars()
                    .take(500)
                    .collect();
                let disabled = meta
                    .get("disable-model-invocation")
                    .map(|v| matches!(v.trim().to_lowercase().as_str(), "true" | "yes" | "1"))
                    .unwrap_or(false);
                found.insert(name.clone(), Skill { name, description, path: f, model_invocation: !disabled });
            }
        }
        found.into_values().collect()
    }
}

/// Every skill from `sources`, by name; a later source's skill replaces an earlier one with the same name.
pub fn merge(sources: &[std::sync::Arc<dyn SkillSource>], cwd: &Path) -> Vec<Skill> {
    let mut by_name: BTreeMap<String, Skill> = BTreeMap::new();
    for s in sources {
        for skill in s.skills(cwd) {
            by_name.insert(skill.name.clone(), skill);
        }
    }
    by_name.into_values().collect()
}

/// Where a skill comes from, by its file: `("yours", "")` (`HOME/skills`), `("workbench", NAME)`, `("plugin", NAME)`
/// (`NAME@MARKETPLACE` for one from a marketplace), `("project", "")` (under `cwd` or its repository), or
/// `("other", "")`. `home` is Leeway's home folder (`~/.leeway`).
pub fn origin(path: &Path, home: &Path, cwd: &Path) -> (&'static str, String) {
    let first = |base: PathBuf| {
        path.strip_prefix(&base)
            .ok()
            .and_then(|r| r.components().next())
            .map(|c| c.as_os_str().to_string_lossy().to_string())
    };
    if path.starts_with(home.join("skills")) {
        return ("yours", String::new());
    }
    if let Some(w) = first(home.join("workbenches")) {
        return ("workbench", w);
    }
    // A plugin from a marketplace sits in .../installed-plugins/MARKETPLACE/NAME/.
    let comps: Vec<String> = path.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
    if let Some(i) = comps.iter().position(|c| c == "installed-plugins") {
        if comps.len() > i + 2 {
            return ("plugin", format!("{}@{}", comps[i + 2], comps[i + 1]));
        }
    }
    if let Some(p) = first(home.join("plugins")) {
        return ("plugin", p);
    }
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    let real = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if real.starts_with(&cwd) || git_root(&cwd).is_some_and(|r| real.starts_with(r)) {
        return ("project", String::new());
    }
    ("other", String::new())
}

/// The nearest directory at or above `start` that holds `.git`.
pub fn git_root(start: &Path) -> Option<PathBuf> {
    let mut cur = Some(start);
    while let Some(p) = cur {
        if p.join(".git").exists() {
            return Some(p.to_path_buf());
        }
        cur = p.parent();
    }
    None
}

/// The prompt for a message that starts with `/NAME`, when NAME is one of `skills`: the model is told to read the
/// skill's file and follow it, with the rest of the message as its arguments. Plugin commands are skills too, so
/// `/plugin:command args` works the same way. Anything else gives `None` and the message is sent as typed.
pub fn slash_prompt(text: &str, skills: &[Skill]) -> Option<String> {
    let rest = text.trim().strip_prefix('/')?;
    let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let skill = skills.iter().find(|s| !name.is_empty() && s.name == name)?;
    let args = args.trim();
    Some(format!(
        "Use the skill \"{}\": read {} and follow it.{}",
        skill.name,
        skill.path.display(),
        if args.is_empty() { String::new() } else { format!("\n\n{args}") }
    ))
}

/// The `<skills>` block listed in the first message, or None when there are no skills to offer.
pub fn skills_block(skills: &[Skill]) -> Option<String> {
    let rows: Vec<String> = skills
        .iter()
        .filter(|s| s.model_invocation)
        .map(|s| format!("- {}: {} ({})", s.name, s.description, s.path.display()))
        .collect();
    if rows.is_empty() {
        return None;
    }
    Some(format!(
        "<skills>\nInstructions the person keeps for particular kinds of task, one file each. Read a file when your \
         task matches its description.\n{}\n</skills>",
        rows.join("\n")
    ))
}

/// The `<skills>` block sent in place of the list when the session has `find_skills` and `load_skill`: how many
/// skills there are and how to reach them, or None when there are none to offer.
pub fn skills_note(skills: &[Skill]) -> Option<String> {
    let n = skills.iter().filter(|s| s.model_invocation).count();
    if n == 0 {
        return None;
    }
    Some(format!(
        "<skills>\n{n} skill{} available. Use find_skills to find one that fits your task, then load_skill to read it.\n</skills>",
        if n == 1 { " is" } else { "s are" }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slash_names_a_skill() {
        let skills = vec![Skill {
            name: "review:pr".into(),
            description: String::new(),
            path: PathBuf::from("/p/pr.md"),
            model_invocation: true,
        }];
        assert_eq!(
            slash_prompt("/review:pr 42", &skills).unwrap(),
            "Use the skill \"review:pr\": read /p/pr.md and follow it.\n\n42"
        );
        assert!(slash_prompt("/review:pr", &skills).unwrap().ends_with("follow it."));
        assert!(slash_prompt("/home/me please", &skills).is_none());
        assert!(slash_prompt("review:pr", &skills).is_none());
    }

    #[test]
    fn reads_front_matter() {
        let m = front_matter(
            "---\nname: pdf\ndescription: >\n  Fill PDF forms\n  and read them\n# c: x\nx: 'q'\n---\nbody: no",
        );
        assert_eq!(m["name"], "pdf");
        assert_eq!(m["description"], "Fill PDF forms and read them");
        assert_eq!(m["x"], "q");
        assert!(!m.contains_key("body"));
        assert!(front_matter("no front matter").is_empty());
    }

    #[test]
    fn later_dirs_win_and_hidden_skills_are_not_listed() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        for (root, desc) in [(a.path(), "mine"), (b.path(), "project's")] {
            std::fs::create_dir_all(root.join("lint")).unwrap();
            std::fs::write(root.join("lint/SKILL.md"), format!("---\nname: lint\ndescription: {desc}\n---\n")).unwrap();
        }
        std::fs::create_dir_all(b.path().join("secret")).unwrap();
        std::fs::write(b.path().join("secret/SKILL.md"), "---\ndisable-model-invocation: yes\n---\n").unwrap();
        let src = DirSkillSource { dirs: vec![a.path().into(), b.path().into()] };
        let found = src.skills(a.path());
        assert_eq!(found.len(), 2);
        let lint = found.iter().find(|s| s.name == "lint").unwrap();
        assert_eq!(lint.description, "project's");
        let block = skills_block(&found).unwrap();
        assert!(block.contains("- lint: project's"));
        assert!(!block.contains("secret"));
        let n = found.iter().filter(|s| s.model_invocation).count();
        let note = skills_note(&found).unwrap();
        assert!(note.starts_with(&format!("<skills>\n{n} skill")), "{note}");
        assert!(note.contains("find_skills") && note.contains("load_skill") && !note.contains("lint"), "{note}");
        assert!(skills_note(&[]).is_none());
    }
}
