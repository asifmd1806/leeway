//! Bookmarked replies, kept in `~/.leeway/bookmarks.json` so every window (and a later version) sees the same list.
//! A bookmark keeps the reply's text with it, so it can still be read and copied when its session has moved on, been
//! compacted or gone.

use leeway_core::hooks::reply_key;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// The longest reply kept whole in a bookmark; longer ones are cut, with a note.
pub const MAX_TEXT: usize = 100_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    pub id: String,
    pub session_id: String,
    /// Which of the session's turns the reply ends: 0 for the first message's.
    pub turn: usize,
    /// [`reply_key`] of the reply, to find it in the session again.
    pub reply_key: String,
    /// The reply, as Markdown.
    pub text: String,
    /// The start of the message the reply answers.
    #[serde(default)]
    pub message: String,
    pub created: f64,
    /// The SSH host the session runs on, for a chat kept there; none for a chat on this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// Keys written by a newer Leeway, kept as they are.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Bookmarks {
    #[serde(default)]
    pub bookmarks: Vec<Bookmark>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Where bookmarks are kept: `~/.leeway/bookmarks.json`.
pub fn default_path() -> PathBuf {
    leeway_core::config::home().join("bookmarks.json")
}

impl Bookmarks {
    /// Read `path`; a missing file is no bookmarks.
    pub fn load(path: &Path) -> anyhow::Result<Bookmarks> {
        match std::fs::read_to_string(path) {
            Ok(s) => serde_json::from_str(&s).map_err(|e| anyhow::anyhow!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Bookmarks::default()),
            Err(e) => Err(anyhow::anyhow!("{}: {e}", path.display())),
        }
    }

    /// Write `path` whole, through a temporary file so a crash never leaves half a file.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Bookmark a reply. A reply bookmarked already keeps its bookmark, which is returned.
    pub fn add(&mut self, session_id: &str, turn: usize, text: &str, message: &str) -> anyhow::Result<Bookmark> {
        let session_id = session_id.trim();
        anyhow::ensure!(!session_id.is_empty(), "the reply's session has no id yet");
        anyhow::ensure!(!text.trim().is_empty(), "the reply is empty");
        let key = reply_key(text);
        if let Some(b) = self.bookmarks.iter().find(|b| b.session_id == session_id && b.reply_key == key) {
            return Ok(b.clone());
        }
        let text = if text.chars().count() > MAX_TEXT {
            let mut t: String = text.chars().take(MAX_TEXT).collect();
            t.push_str("\n\n…(cut here: the whole reply is in the session)");
            t
        } else {
            text.to_string()
        };
        let b = Bookmark {
            id: format!("b-{}", leeway_core::util::new_session_id()),
            session_id: session_id.to_string(),
            turn,
            reply_key: key,
            text,
            message: message.trim().chars().take(300).collect(),
            created: leeway_core::util::now(),
            host: None,
            extra: Map::new(),
        };
        self.bookmarks.push(b.clone());
        Ok(b)
    }

    /// Take a bookmark off. Returns whether there was one with this id.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.bookmarks.len();
        self.bookmarks.retain(|b| b.id != id);
        self.bookmarks.len() < before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_find_remove_and_keep_unknown_keys() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("bookmarks.json");
        let mut b = Bookmarks::load(&path).unwrap();
        let one = b.add("s1", 0, "**Done.**", "fix the build\nplease").unwrap();
        assert_eq!(one.reply_key, reply_key("**Done.**"));
        assert_eq!(one.message, "fix the build\nplease");
        assert_eq!(b.add("s1", 0, "**Done.**", "again").unwrap().id, one.id, "the same reply keeps one bookmark");
        assert!(b.add("", 0, "x", "").is_err());
        assert!(b.add("s1", 1, "  ", "").is_err());
        b.add("s2", 3, "Other.", "").unwrap();
        b.save(&path).unwrap();
        let mut raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        raw["bookmarks"][0]["color"] = "red".into();
        std::fs::write(&path, raw.to_string()).unwrap();
        let mut again = Bookmarks::load(&path).unwrap();
        assert_eq!(again.bookmarks.len(), 2);
        assert_eq!(again.bookmarks[0].extra["color"], "red");
        assert!(again.remove(&one.id));
        assert!(!again.remove(&one.id));
        let long = "x".repeat(MAX_TEXT + 10);
        assert!(again.add("s3", 0, &long, "").unwrap().text.ends_with("(cut here: the whole reply is in the session)"));
    }
}
