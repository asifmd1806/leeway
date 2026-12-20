//! An edit on disk: a Cutlass project folder under the project's `edits/` folder. Opening one reads its draft and
//! undo history into a [`Session`] and holds the folder, so no other program writes it meanwhile; saving writes the
//! session's draft and history back, as Cutlass's own app does.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use cutlass_model::linkage_from_biz;
use cutlass_session::Session;
use cutlass_store::{Folder, Hold};

/// Where a project keeps its edits, one folder each.
pub fn edits_dir(project: &Path) -> PathBuf {
    project.join("edits")
}

/// One edit in a project's `edits/` folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    /// The edit's name.
    pub name: String,
    /// Its folder.
    pub path: PathBuf,
    /// How long it runs, in microseconds.
    pub duration_us: i64,
}

/// The project's edits, the most recently saved first.
pub fn list(project: &Path) -> Vec<Listed> {
    cutlass_store::list_projects(&edits_dir(project))
        .into_iter()
        .map(|p| Listed { name: p.name, path: p.path, duration_us: p.duration.0 })
        .collect()
}

/// Make a new, empty edit called `name` in the project's `edits/` folder: 1920×1080 at 30 frames a second, with one
/// empty main track. Its folder is named after it. Answers the folder.
pub fn create(project: &Path, name: &str) -> Result<PathBuf> {
    let name = name.trim();
    if name.is_empty() {
        return Err(anyhow!("name the edit"));
    }
    let root = edits_dir(project);
    if list(project).iter().any(|e| e.name.eq_ignore_ascii_case(name)) {
        return Err(anyhow!("an edit called \"{name}\" already exists"));
    }
    let made = cutlass_store::create_project(&root)
        .map_err(|e| anyhow!("{e}"))
        .with_context(|| format!("making an edit under {}", root.display()))?;
    let slug = slug(name);
    let mut path = root.join(&slug);
    let mut n = 2;
    while path.exists() {
        path = root.join(format!("{slug}-{n}"));
        n += 1;
    }
    // A new folder holds nothing that points into it, so it can move.
    std::fs::rename(&made, &path).with_context(|| format!("naming the edit's folder {}", path.display()))?;
    cutlass_store::rename_project(&path, name).map_err(|e| anyhow!("{e}"))?;
    Ok(path)
}

/// A folder name for an edit called `name`: letters and digits, the rest as dashes.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        "edit".into()
    } else {
        out
    }
}

/// The edit `asked` names in the project: by its folder's name, else its own name, any case. With nothing asked,
/// the project's only edit.
pub fn find(project: &Path, asked: Option<&str>) -> Result<PathBuf> {
    let edits = list(project);
    let Some(asked) = asked.map(str::trim).filter(|a| !a.is_empty()) else {
        return match edits.as_slice() {
            [one] => Ok(one.path.clone()),
            [] => Err(anyhow!("this project has no edit yet; studio_edit_new makes one")),
            _ => Err(anyhow!("this project has {} edits; name one: {}", edits.len(), names(&edits))),
        };
    };
    let folder = |e: &Listed| e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(e) = edits.iter().find(|e| folder(e) == asked) {
        return Ok(e.path.clone());
    }
    let named: Vec<&Listed> =
        edits.iter().filter(|e| e.name.eq_ignore_ascii_case(asked) || folder(e).eq_ignore_ascii_case(asked)).collect();
    match named.as_slice() {
        [one] => Ok(one.path.clone()),
        [] if edits.is_empty() => Err(anyhow!("this project has no edit yet; studio_edit_new makes one")),
        [] => Err(anyhow!("no edit is called \"{asked}\"; the edits are {}", names(&edits))),
        several => Err(anyhow!(
            "{} edits are called \"{asked}\"; name one by its folder: {}",
            several.len(),
            several.iter().map(|e| folder(e)).collect::<Vec<_>>().join(", ")
        )),
    }
}

fn names(edits: &[Listed]) -> String {
    edits.iter().map(|e| format!("\"{}\"", e.name)).collect::<Vec<_>>().join(", ")
}

/// An open edit: its folder on disk, held, and the revision it was last saved at.
pub struct Open {
    pub path: PathBuf,
    folder: Folder,
    _hold: Hold,
    pub saved: u64,
}

impl Open {
    /// Read the edit in `path`, with its undo history, and hold its folder. `face` is the font set captions with no
    /// font of their own are given.
    pub fn read(path: &Path, face: &str) -> Result<(Open, Session)> {
        let opened = cutlass_store::open(path)
            .map_err(|e| anyhow!("{e}"))
            .with_context(|| format!("opening the edit in {}", path.display()))?;
        let hold = cutlass_store::hold(path)
            .map_err(|e| anyhow!("{e}"))
            .with_context(|| format!("opening the edit in {}", path.display()))?;
        let folder = opened.folder;
        let has_pairs = folder.draft.relationships.iter().any(|r| r.kind == "linkage" && !r.id_to_id.is_empty());
        let linkage = linkage_from_biz(folder.biz_config.as_ref(), folder.draft.id.as_str(), has_pairs);
        let mut draft = folder.draft.clone();
        cutlass_editor::fill_caption_faces(&mut draft, face);
        let mut session = Session::open_project(draft).starting_at(opening_revision());
        session.set_linkage(linkage);
        cutlass_editor::read_back_history(path, &folder.project.main_timeline_id, &mut session);
        let saved = session.revision();
        Ok((Open { path: path.to_path_buf(), folder, _hold: hold, saved }, session))
    }

    /// Write `session`'s draft and undo history to the folder, when it moved since the last save.
    pub fn save(&mut self, session: &Session) -> Result<()> {
        if session.revision() == self.saved {
            return Ok(());
        }
        let draft = session.draft().clone();
        let main = self.folder.project.main_timeline_id.clone();
        let name = draft.name.clone();
        self.folder.draft = draft.clone();
        if let Some(t) = self.folder.timelines.get_mut(&main) {
            *t = draft;
        }
        if let Some(entry) = self.folder.project.timelines.iter_mut().find(|e| e.id == main) {
            entry.name.clone_from(&name);
        }
        for dock in &mut self.folder.layout.dock_items {
            if let Some(i) = dock.timeline_ids.iter().position(|id| id == &main) {
                if let Some(slot) = dock.timeline_names.get_mut(i) {
                    slot.clone_from(&name);
                }
            }
        }
        self.folder.set_linkage(session.linkage());
        cutlass_editor::write_with_history(&self.folder, &self.path, &session.history_to_save())
            .map_err(|e| anyhow!("{e}"))
            .with_context(|| format!("saving the edit in {}", self.path.display()))?;
        self.saved = session.revision();
        Ok(())
    }
}

/// Where an opened session's revisions start: a number no earlier opening of the same edit is likely to have used,
/// so an `expected_revision` from before a reopening is refused rather than matched by chance.
fn opening_revision() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    const FLOOR: u64 = 1_000_000_000;
    const SPAN: u64 = 1_000_000_000;
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    hasher.write_u128(now);
    hasher.write_u32(std::process::id());
    FLOOR + hasher.finish() % SPAN
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_keep_letters_and_digits() {
        assert_eq!(slug("Launch video v2!"), "launch-video-v2");
        assert_eq!(slug("  "), "edit");
    }

    #[test]
    fn edits_are_made_listed_and_found_by_name() {
        let dir = tempfile::tempdir().unwrap();
        assert!(find(dir.path(), None).is_err());
        let a = create(dir.path(), "Launch video").unwrap();
        assert_eq!(a, dir.path().join("edits/launch-video"));
        assert_eq!(find(dir.path(), None).unwrap(), a);
        let b = create(dir.path(), "Teaser").unwrap();
        assert!(find(dir.path(), None).is_err());
        assert_eq!(find(dir.path(), Some("launch video")).unwrap(), a);
        assert_eq!(find(dir.path(), Some("teaser")).unwrap(), b);
        assert!(create(dir.path(), "teaser").is_err());
        let (open, session) = Open::read(&a, "").unwrap();
        assert_eq!(session.draft().name, "Launch video");
        assert_eq!(open.saved, session.revision());
    }
}
