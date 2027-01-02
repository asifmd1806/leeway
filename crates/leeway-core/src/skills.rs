//! Skills in the Agent Skills format: a directory with a `SKILL.md` that opens with a `name:` and a `description:`.
//! When the session has `find_skills` and `load_skill`, the model is told only how many skills there are and finds and
//! loads one when its task needs it; otherwise it is told where each skill is. Nothing is injected otherwise.
//!
//! Skills distilled by other tools (from experience, from tutorials, or trained for a frozen agent) drop in as
//! directories, or come from a custom [`SkillSource`].

use leeway_prompts::{context, render, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub mod builtin;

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

/// Default inventory on the machine running the session. Bundled skills are lowest-priority so
/// the person's own skills, workspace skills and enabled plugin/workbench resources may override them.
pub fn standard_sources(cwd: &Path, project: bool) -> Vec<Arc<dyn SkillSource>> {
    vec![
        Arc::new(builtin::BuiltinSkillSource::new(&crate::config::home())),
        Arc::new(DirSkillSource::standard(cwd, project)),
    ]
}

/// Stable, machine-bound identity for an explicitly selected Space skill. The path is
/// logical and relative to the catalog source, never an arbitrary caller-supplied file path.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpaceSkillRef {
    pub name: String,
    pub origin: String,
    pub path: String,
}

/// Discovery lists all selectable identities, not the name-merged default inventory.
/// A Space only receives those references that can still be resolved exactly.
pub fn space_catalog(home: &Path, workdir: &Path) -> Vec<(SpaceSkillRef, Skill)> {
    space_catalog_filtered(home, workdir, None)
}

fn space_catalog_filtered(home: &Path, workdir: &Path, selected: Option<&[SpaceSkillRef]>) -> Vec<(SpaceSkillRef, Skill)> {
    let mut out = vec![];
    let cwd = workdir.canonicalize().unwrap_or_else(|_| workdir.to_path_buf());
    if selected.is_none_or(|refs| refs.iter().any(|r| r.origin == "builtin")) {
    for skill in builtin::BuiltinSkillSource::new(home).skills(&cwd) {
        if let Ok(path) = skill.path.strip_prefix(home.join(builtin::DIRECTORY)) {
            out.push((SpaceSkillRef { name: skill.name.clone(), origin: "builtin".into(),
                path: path.to_string_lossy().replace('\\', "/") }, skill));
        }
    }
    }
    let canonical_home = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    let mut roots = vec![("yours", "".to_string(), canonical_home.join("skills"))];
    // Folder::checked already persisted a canonical working folder. If it was
    // replaced by a symlink, don't follow it into a different workspace.
    let workspace_unchanged = cwd == workdir && cwd.is_dir();
    let repository = workspace_unchanged.then(|| git_root(&cwd)).flatten();
    for (prefix, root) in [("repo", repository), ("cwd", workspace_unchanged.then(|| cwd.clone()))] {
        let Some(root) = root else { continue };
        if prefix == "repo" && root == cwd { continue; }
        let prefix = if prefix == "repo" {
            // The original folder anchors this ancestor distance. Do not resolve a
            // selected repository skill from a different (new) repository root.
            let Ok(relative) = cwd.strip_prefix(&root) else { continue; };
            format!("repo-{}", relative.components().count())
        } else { prefix.to_string() };
        for dir in [".agents", ".leeway"] {
            let rel = format!("{dir}/skills");
            roots.push(("project", format!("{prefix}/{rel}/"), root.join(dir).join("skills")));
        }
    }
    for (origin, prefix, root) in roots {
        // Do not attach a link that could later point at an unrelated skill or outside its declared root.
        if root.canonicalize().ok().as_ref() != Some(&root) { continue; }
        let Ok(entries) = std::fs::read_dir(&root) else { continue };
        for entry in entries.flatten() {
            let file = entry.path().join("SKILL.md");
            if !entry.file_type().is_ok_and(|m| m.is_dir()) ||
                !std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) { continue; }
            let Ok(rel) = file.strip_prefix(&root) else { continue };
            let Some(rel) = rel.to_str() else { continue };
            let path = format!("{prefix}{}", rel.replace('\\', "/"));
            // A runtime lookup does not even parse unselected local skill content.
            if selected.is_some_and(|refs| !refs.iter().any(|r| r.origin == origin && r.path == path)) { continue; }
            let Some(skill) = read_skill(&file, file.clone()) else { continue };
            out.push((SpaceSkillRef { name: skill.name.clone(), origin: origin.to_string(), path }, skill));
        }
    }
    out.sort_by(|(a,_),(b,_)| a.cmp(b));
    out
}

#[derive(Clone, Debug)]
pub struct SpaceSkillSource {
    pub home: PathBuf,
    pub workdir: PathBuf,
    pub selected: Vec<SpaceSkillRef>,
}

impl SkillSource for SpaceSkillSource {
    fn skills(&self, _cwd: &Path) -> Vec<Skill> {
        if self.selected.is_empty() { return vec![]; }
        space_catalog_filtered(&self.home, &self.workdir, Some(&self.selected)).into_iter()
            .filter_map(|(reference, skill)| self.selected.contains(&reference).then_some(skill)).collect()
    }
}

/// Preserve explicit source identity when a selected plugin/workbench also supplies the name.
pub(crate) struct ExceptSkills {
    pub source: Arc<dyn SkillSource>,
    pub names: Vec<String>,
}
impl SkillSource for ExceptSkills {
    fn skills(&self, cwd: &Path) -> Vec<Skill> {
        self.source.skills(cwd).into_iter().filter(|s| !self.names.contains(&s.name)).collect()
    }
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
                if let Some(skill) = read_skill(&f, f.clone()) {
                    found.insert(skill.name.clone(), skill);
                }
            }
        }
        found.into_values().collect()
    }
}

/// Shared skill parsing, with the logical directory name as a fallback and the validated file as the read path.
fn read_skill(logical: &Path, file: PathBuf) -> Option<Skill> {
    let text = std::fs::read_to_string(&file).ok()?;
    let head: String = text.chars().take(8000).collect();
    let meta = front_matter(&head);
    let dir_name = logical.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string());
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
    Some(Skill { name, description, path: file, model_invocation: !disabled })
}

/// Plugin-owned skills must stay in the plugin, unlike ordinary user/project skills which may deliberately
/// link to a shared library. Check the directory and each actual SKILL.md during preflight and again when read.
#[derive(Clone, Debug)]
pub struct PluginSkillSource {
    root: PathBuf,
    dir: PathBuf,
}

impl PluginSkillSource {
    pub fn new(root: &Path, dir: &Path) -> anyhow::Result<Self> {
        let source = Self { root: root.canonicalize()?, dir: dir.to_path_buf() };
        source.checked_files()?;
        Ok(source)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn contained(&self, path: &Path) -> anyhow::Result<PathBuf> {
        let real = path.canonicalize()?;
        if !real.starts_with(&self.root) {
            anyhow::bail!(
                "skill resource {} must stay inside the plugin folder {}",
                path.display(),
                self.root.display()
            );
        }
        Ok(real)
    }

    /// Enumerate only the same one-level skill directories the ordinary skill loader would inspect.
    /// Return canonical file paths, so neither metadata parsing nor the subsequent skill consumer follows an
    /// unchecked SKILL.md link. Missing SKILL.md in a normal directory is not an error.
    fn checked_files(&self) -> anyhow::Result<Vec<(PathBuf, PathBuf)>> {
        if self.root.canonicalize()? != self.root {
            anyhow::bail!("plugin skill root {} changed", self.root.display());
        }
        let real_dir = self.contained(&self.dir)?;
        let mut files = vec![];
        for entry in std::fs::read_dir(real_dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if !kind.is_dir() && !kind.is_symlink() {
                continue;
            }
            let dir = entry.path();
            let resolved = self.contained(&dir)?;
            if !resolved.is_dir() {
                continue;
            }
            let skill = dir.join("SKILL.md");
            match std::fs::symlink_metadata(&skill) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
                Ok(_) => {}
            }
            let real = self.contained(&skill)?;
            if !real.is_file() {
                anyhow::bail!("skill resource {} must be a file", skill.display());
            }
            files.push((skill, real));
        }
        files.sort_by(|(a, _), (b, _)| a.cmp(b));
        Ok(files)
    }
}

impl SkillSource for PluginSkillSource {
    fn skills(&self, _cwd: &Path) -> Vec<Skill> {
        let files = match self.checked_files() {
            Ok(files) => files,
            Err(e) => {
                eprintln!("leeway: plugin skills skipped for {}: {e:#}", self.root.display());
                return vec![];
            }
        };
        let mut found = BTreeMap::new();
        for (logical, file) in files {
            if let Some(skill) = read_skill(&logical, file) {
                found.insert(skill.name.clone(), skill);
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

/// Where a skill comes from, by its file: `("builtin", "")`, `("yours", "")` (`HOME/skills`), `("workbench", NAME)`, `("plugin", NAME)`
/// (`NAME@MARKETPLACE` for one from a marketplace), `("project", "")` (under `cwd` or its repository), or
/// `("other", "")`. `home` is Leeway's home folder (`~/.leeway`).
pub fn origin(path: &Path, home: &Path, cwd: &Path) -> (&'static str, String) {
    let first = |base: PathBuf| {
        path.strip_prefix(&base)
            .ok()
            .and_then(|r| r.components().next())
            .map(|c| c.as_os_str().to_string_lossy().to_string())
    };
    if path.starts_with(home.join(builtin::DIRECTORY)) {
        return ("builtin", String::new());
    }
    if path.starts_with(home.join("skills")) ||
        home.canonicalize().ok().is_some_and(|h| path.starts_with(h.join("skills"))) {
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

/// The prompt for a message that starts with `/NAME` (`prompts/skills/slash.md.jinja`), when NAME is one of `skills`: the
/// model is told to read the skill's file and follow it, with the rest of the message as its arguments. Plugin
/// commands are skills too, so `/plugin:command args` works the same way. Anything else gives `None` and the message
/// is sent as typed.
pub fn slash_prompt(text: &str, skills: &[Skill]) -> Option<String> {
    let rest = text.trim().strip_prefix('/')?;
    let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let skill = skills.iter().find(|s| !name.is_empty() && s.name == name)?;
    let ctx = context! { name => &skill.name, path => skill.path.display().to_string(), args => args.trim() };
    Some(render("skills/slash.md.jinja", ctx))
}

/// The `<skills>` block listed in the first message (`prompts/skills/list.md.jinja`), or None when there are no skills to
/// offer.
pub fn skills_block(skills: &[Skill]) -> Option<String> {
    let rows: Vec<Value> = skills
        .iter()
        .filter(|s| s.model_invocation)
        .map(|s| context! { name => &s.name, description => &s.description, path => s.path.display().to_string() })
        .collect();
    if rows.is_empty() {
        return None;
    }
    Some(render("skills/list.md.jinja", context! { skills => rows }))
}

/// The `<skills>` block sent in place of the list when the session has `find_skills` and `load_skill`
/// (`prompts/skills/search.md.jinja`): how many skills there are and how to reach them, or None when there are none to offer.
pub fn skills_note(skills: &[Skill]) -> Option<String> {
    let count = skills.iter().filter(|s| s.model_invocation).count();
    if count == 0 {
        return None;
    }
    Some(render("skills/search.md.jinja", context! { count, find_skills => "find_skills", load_skill => "load_skill" }))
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
    fn space_skill_references_are_explicit_and_never_resolve_to_same_named_other_source() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let workdir = tmp.path().join("work");
        let other = tmp.path().join("other");
        for (root, desc) in [(home.join("skills"), "machine"), (workdir.join(".leeway/skills"), "workspace"),
            (other.join(".leeway/skills"), "other")] {
            std::fs::create_dir_all(root.join("same")).unwrap();
            std::fs::write(root.join("same/SKILL.md"), format!("---\nname: same\ndescription: {desc}\n---\n")).unwrap();
        }
        let workdir = workdir.canonicalize().unwrap();
        let catalog = space_catalog(&home, &workdir);
        let selected = catalog.iter().find(|(r,_)| r.name == "same" && r.origin == "project").unwrap().0.clone();
        let source = SpaceSkillSource { home: home.clone(), workdir: workdir.clone(), selected: vec![selected] };
        let fallback = ExceptSkills { source: Arc::new(DirSkillSource { dirs: vec![home.join("skills")] }), names: vec!["same".into()] };
        assert!(fallback.skills(&other).is_empty());
        let found = source.skills(&other);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].description, "workspace");
        std::fs::remove_file(workdir.join(".leeway/skills/same/SKILL.md")).unwrap();
        assert!(source.skills(&other).is_empty());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(other.join(".leeway/skills/same/SKILL.md"), workdir.join(".leeway/skills/same/SKILL.md")).unwrap();
            assert!(source.skills(&other).is_empty());
        }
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
