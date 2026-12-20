//! A media file played the way Studio plays an edit, for the files the app's web view can't play (ProRes, MKV and
//! the like): an edit of its own that holds only that file, in the system's temporary folder, drawn and heard through
//! the same engine and the same CPU or GPU choice as an edit.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{anyhow, Context, Result};
use serde_json::json;

use crate::engine::{self, Ask, Options, Reply};

/// The edit that plays `file`, made the first time it is asked for. A file that changed gets a new one.
pub fn edit_for(file: &Path, options: &Options) -> Result<PathBuf> {
    static MAKING: Mutex<()> = Mutex::new(());
    let file = file.canonicalize().with_context(|| format!("{} isn't there", file.display()))?;
    let meta = std::fs::metadata(&file)?;
    if !meta.is_file() {
        return Err(anyhow!("{} is not a file", file.display()));
    }
    let mut key = std::collections::hash_map::DefaultHasher::new();
    (&file, meta.len(), meta.modified().ok()).hash(&mut key);
    let project = std::env::temp_dir().join("leeway-studio-previews").join(format!("{:016x}", key.finish()));
    let _making = MAKING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(made) = crate::edit::list(&project).into_iter().next() {
        return Ok(made.path);
    }
    let _ = std::fs::remove_dir_all(&project);
    let made = make(&project, &file, options);
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&project);
    }
    made
}

fn make(project: &Path, file: &Path, options: &Options) -> Result<PathBuf> {
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Preview".into());
    let edit = crate::edit::create(project, &name)?;
    let facts = crate::facts(file)?;
    let revision = |edit: &Path| -> Result<u64> {
        match engine::panel(edit, Ask::State, options.clone()).map_err(|e| anyhow!(e))? {
            Reply::State(s) => s["revision"].as_u64().ok_or_else(|| anyhow!("the preview has no revision")),
            _ => Err(anyhow!("the preview did not answer")),
        }
    };
    let added = Ask::Change {
        revision: revision(&edit)?,
        change: crate::panel::Change::Add { path: file.to_string_lossy().into_owned(), at: None, lane: None },
    };
    engine::panel(&edit, added, options.clone()).map_err(|e| anyhow!(e))?;
    // The picture fills the frame at its own size.
    if facts.picture && facts.width > 0 && facts.height > 0 {
        let (width, height) = (facts.width.min(7680), facts.height.min(7680));
        let apply = json!({"expected_revision": revision(&edit)?, "requests": [{"op": "set_canvas_size", "width": width, "height": height, "ratio": "original"}]});
        let answer = engine::call(&edit, "draft.apply", &apply.to_string(), options.clone());
        if answer.is_error {
            return Err(anyhow!("{}", answer.text));
        }
    }
    Ok(edit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_has_no_preview() {
        let dir = tempfile::tempdir().unwrap();
        let options = Options { settings: dir.path().join("settings.json"), ..Options::default() };
        assert!(edit_for(&dir.path().join("nothing.mkv"), &options).is_err());
    }
}
