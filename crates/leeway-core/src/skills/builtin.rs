//! The developer-owned skill catalog. Materialize the known bundled files when constructing the
//! registry; subsequent skill discovery only reads them. User/project/plugin sources still win.
use super::{read_skill, Skill, SkillSource};
use crate::persistence::{self, Policy};
use std::io;
use std::path::{Path, PathBuf};

pub const BROWSER: &str = include_str!("../../skills/browser/SKILL.md");
pub const COMPUTER_USE: &str = include_str!("../../skills/computer-use/SKILL.md");
const CATALOG: &[(&str, &str)] = &[("browser", BROWSER), ("computer-use", COMPUTER_USE)];
pub const DIRECTORY: &str = "builtin-skills";

/// Only the compiled-in inventory is considered, even if someone puts other files in the cache.
pub struct BuiltinSkillSource {
    files: Vec<(PathBuf, &'static str)>,
}

impl BuiltinSkillSource {
    pub fn new(home: &Path) -> Self {
        let root = home.join(DIRECTORY);
        let files = CATALOG
            .iter()
            .filter_map(|(name, text)| match materialize(&root, name, text) {
                Ok(file) => Some((file, *text)),
                Err(e) => {
                    eprintln!("leeway: could not prepare built-in skill {name}: {e}");
                    None
                }
            })
            .collect();
        Self { files }
    }
}

impl SkillSource for BuiltinSkillSource {
    fn skills(&self, _cwd: &Path) -> Vec<Skill> {
        self.files
            .iter()
            .filter_map(|(file, text)| {
                // Re-check the actual file, not a symlink or a modified cache entry. Overrides live
                // in the regular user/project directories, never in this generated cache.
                let dir = file.parent()?;
                let root = dir.parent()?;
                if !std::fs::symlink_metadata(root).ok()?.file_type().is_dir()
                    || !std::fs::symlink_metadata(dir).ok()?.file_type().is_dir()
                    || !std::fs::symlink_metadata(file).ok()?.file_type().is_file()
                    || std::fs::read_to_string(file).ok()?.as_str() != *text
                {
                    return None;
                }
                read_skill(file, file.clone())
            })
            .collect()
    }
}

fn directory(path: &Path) -> io::Result<()> {
    std::fs::create_dir_all(path)?;
    if !std::fs::symlink_metadata(path)?.file_type().is_dir() {
        return Err(io::Error::other(format!("{} is not a regular directory", path.display())));
    }
    Ok(())
}

fn materialize(root: &Path, name: &str, text: &str) -> io::Result<PathBuf> {
    directory(root)?;
    let dir = root.join(name);
    directory(&dir)?;
    let file = dir.join("SKILL.md");
    match std::fs::symlink_metadata(&file) {
        Ok(meta) if !meta.file_type().is_file() => {
            return Err(io::Error::other(format!("{} is not a regular file", file.display())));
        }
        Ok(_) => {
            if std::fs::read_to_string(&file)? == text {
                return Ok(file);
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    persistence::write(&file, text.as_bytes(), Policy::Preserve)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::{front_matter, merge, origin, DirSkillSource};
    use std::sync::Arc;

    #[test]
    fn bundled_catalog_defaults_are_readable_and_user_and_workspace_overrides_win() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("machine");
        let cwd = tmp.path().join("workspace");
        let mine = home.join("skills");
        let local = cwd.join(".leeway/skills");
        let builtin = Arc::new(BuiltinSkillSource::new(&home));
        assert!(!mine.exists(), "built-ins do not touch the person's skills folder");
        let defaults = builtin.skills(&cwd);
        assert_eq!(defaults.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["browser", "computer-use"]);
        for (skill, (name, text)) in defaults.iter().zip(CATALOG) {
            assert_eq!(skill.name, *name);
            assert!(skill.model_invocation && !skill.description.is_empty());
            assert_eq!(std::fs::read_to_string(&skill.path).unwrap(), *text);
            assert_eq!(origin(&skill.path, &home, &cwd), ("builtin", String::new()));
            assert_eq!(front_matter(text)["name"], *name);
        }
        let write = |root: &Path, name: &str, desc: &str| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\ndescription: {desc}\n---\n")).unwrap();
        };
        write(&mine, "browser", "User override");
        write(&local, "browser", "Workspace override");
        write(&local, "computer-use", "Workspace desktop policy");
        let source = |dirs| Arc::new(DirSkillSource { dirs });
        let user_only = merge(&[builtin.clone(), source(vec![mine.clone()])], &cwd);
        assert_eq!(user_only[0].description, "User override");
        assert_eq!(user_only[1].name, "computer-use");
        let scoped = merge(&[builtin.clone(), source(vec![mine, local])], &cwd);
        assert_eq!(scoped[0].description, "Workspace override");
        assert_eq!(scoped[1].description, "Workspace desktop policy");

        // A tampered cache is not another skill source; next registry restores bundled content
        // without writing over actual user/project overrides.
        std::fs::write(&defaults[0].path, "unexpected edit").unwrap();
        assert_eq!(builtin.skills(&cwd).len(), 1);
        assert_eq!(BuiltinSkillSource::new(&home).skills(&cwd), defaults);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_cache_cannot_overwrite_user_files_or_add_a_skill() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(home.join(DIRECTORY)).unwrap();
        let original = outside.join("SKILL.md");
        std::fs::write(&original, "person's file").unwrap();
        std::os::unix::fs::symlink(&outside, home.join(DIRECTORY).join("browser")).unwrap();
        let skills = BuiltinSkillSource::new(&home).skills(tmp.path());
        assert_eq!(skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["computer-use"]);
        assert_eq!(std::fs::read_to_string(original).unwrap(), "person's file");
    }
}
