//! Typed JSON snapshot IO for existing local stores. Keep each caller's policy and locking explicit: this
//! helper does not acquire transaction locks and does not merge simultaneous read-modify-write operations.

use serde::{de::DeserializeOwned, Serialize};
use std::path::Path;

/// Some historically created stores accept an empty/whitespace-only file as the default. Others treat it
/// as malformed data. A missing file always means the type's default; all other read/parse errors propagate.
#[derive(Clone, Copy)]
pub enum EmptyFile {
    Reject,
    Default,
}

pub fn load<T: DeserializeOwned + Default>(path: &Path, empty: EmptyFile) -> anyhow::Result<T> {
    let err = |e: &dyn std::fmt::Display| anyhow::anyhow!("{}: {e}", path.display());
    match std::fs::read_to_string(path) {
        Ok(s) if matches!(empty, EmptyFile::Default) && s.trim().is_empty() => Ok(T::default()),
        Ok(s) => serde_json::from_str(&s).map_err(|e| err(&e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(err(&e)),
    }
}

/// Pretty-print and durably replace an ordinary state snapshot while retaining its existing permissions.
/// The caller owns any transaction lock. This is not a credential writer (use Private policy for those).
pub fn save<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let bytes = serde_json::to_vec_pretty(value)?;
    crate::persistence::write(path, &bytes, crate::persistence::Policy::Preserve)?;
    Ok(())
}
