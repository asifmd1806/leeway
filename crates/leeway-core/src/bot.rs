//! Bots: standing workers you talk to, each with a purpose. A bot is a project of kind `bot` in `projects.json`, so its
//! chats, memory, artifacts, workbench, MCP servers and computer are a project's. What a bot adds is kept beside the
//! project, in `~/.leeway/projects/ID/bot.json`:
//!
//! ```json
//! {
//!   "picture": {"kind": "letter", "tone": 1},
//!   "purpose": "Keeps an eye on our competitors' pricing and launches, and writes me a Monday summary."
//! }
//! ```
//!
//! A bot's working folder is its home folder, `~/leeway-bots/NAME` unless another is picked; it is made when the bot
//! is. Bots run on this computer for now.

use crate::project::{Draft, Edit, Folder, Kind, Project, Projects};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::PathBuf;

/// How many tones a letter picture can have: the app's greys, darkest first.
pub const TONES: u8 = 3;

/// A bot's picture: the first letter of its name on one of the app's tones.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Picture {
    Letter {
        #[serde(default)]
        tone: u8,
    },
}

impl Default for Picture {
    fn default() -> Picture {
        Picture::Letter { tone: 0 }
    }
}

/// What a bot keeps beside its project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Bot {
    #[serde(default)]
    pub picture: Picture,
    /// What the bot is for, in the person's words.
    #[serde(default)]
    pub purpose: String,
    /// Keys written by a newer Leeway, kept as they are.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Bot {
    /// `~/.leeway/projects/ID/bot.json`; None for a project whose id isn't a plain name.
    pub fn path(p: &Project) -> Option<PathBuf> {
        p.data_dir().map(|d| d.join("bot.json"))
    }

    /// A bot's file; a missing one is a bot with nothing set yet.
    pub fn load(p: &Project) -> anyhow::Result<Bot> {
        let Some(path) = Bot::path(p) else { return Ok(Bot::default()) };
        match std::fs::read_to_string(&path) {
            Ok(s) => serde_json::from_str(&s).map_err(|e| anyhow::anyhow!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Bot::default()),
            Err(e) => Err(anyhow::anyhow!("{}: {e}", path.display())),
        }
    }

    /// Write the bot's file whole, through a temporary file.
    pub fn save(&self, p: &Project) -> anyhow::Result<()> {
        let path = Bot::path(p).ok_or_else(|| anyhow::anyhow!("{:?} isn't a bot Leeway made", p.id))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }
}

/// What a person enters for a new bot.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct BotDraft {
    pub name: String,
    pub purpose: String,
    #[serde(default)]
    pub picture: Option<Picture>,
    /// Its home folder; left out: `~/leeway-bots/NAME`.
    #[serde(default)]
    pub workdir: Option<Folder>,
    /// The workbench its chats use; None or blank: none.
    #[serde(default)]
    pub workbench: Option<String>,
    /// The model its chats start on, as `provider/model`; None or blank: the one in the person's settings.
    #[serde(default)]
    pub model: Option<String>,
}

/// The home folder a bot gets when none is picked: `~/leeway-bots/NAME`, its name in lower case with dashes.
pub fn default_home(name: &str) -> PathBuf {
    let mut slug = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    let base = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(leeway_host::home_dir);
    base.join("leeway-bots").join(if slug.is_empty() { "bot" } else { slug })
}

/// `~` and `~/...` as the person's home folder; any other path as it is.
fn expand_home(path: &str) -> PathBuf {
    let base = || std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(leeway_host::home_dir);
    match path.strip_prefix('~') {
        Some("") => base(),
        Some(rest) if rest.starts_with('/') => base().join(rest.trim_start_matches('/')),
        _ => PathBuf::from(path),
    }
}

/// A purpose as kept: trimmed, not blank, at most 1000 characters.
pub fn checked_purpose(purpose: &str) -> anyhow::Result<String> {
    let p = purpose.trim();
    if p.is_empty() {
        anyhow::bail!("say what the bot is for");
    }
    if p.chars().count() > 1000 {
        anyhow::bail!("the purpose is longer than 1000 characters");
    }
    Ok(p.to_string())
}

fn checked_picture(p: Option<Picture>) -> anyhow::Result<Picture> {
    match p.unwrap_or_default() {
        Picture::Letter { tone } if tone >= TONES => anyhow::bail!("a picture's tone is 0 to {}", TONES - 1),
        p => Ok(p),
    }
}

/// Add a bot to `store`: its project (kind `bot`) and its `bot.json`. Its home folder is made if it isn't there.
pub fn create(store: &mut Projects, draft: BotDraft) -> anyhow::Result<(Project, Bot)> {
    let purpose = checked_purpose(&draft.purpose)?;
    let picture = checked_picture(draft.picture)?;
    store.checked_name(&draft.name, None)?;
    let workdir = match draft.workdir {
        None => Folder::local(default_home(&draft.name)),
        Some(Folder::Ssh { .. }) => anyhow::bail!("bots run on this computer for now"),
        Some(f) => f,
    };
    let workdir = match workdir {
        Folder::Local { path } => Folder::Local { path: expand_home(path.to_string_lossy().trim()) },
        f => f,
    };
    if let Folder::Local { path } = &workdir {
        let path = path.clone();
        if !path.is_absolute() {
            anyhow::bail!("{} is not an absolute path", path.display());
        }
        std::fs::create_dir_all(&path).map_err(|e| anyhow::anyhow!("can't make {}: {e}", path.display()))?;
    }
    let mut p = store.create(Draft { name: draft.name, kind: Kind::Bot, workdir: Some(workdir), workbench: draft.workbench, ..Draft::default() })?;
    if let Some(m) = draft.model.filter(|m| !m.trim().is_empty()) {
        match store.update(&p.id, Edit { model: Some(Some(m)), ..Edit::default() }) {
            Ok(q) => p = q,
            Err(e) => {
                let _ = store.remove(&p.id);
                return Err(e);
            }
        }
    }
    let bot = Bot { picture, purpose, extra: Map::new() };
    if let Err(e) = bot.save(&p) {
        let _ = store.remove(&p.id);
        return Err(e);
    }
    Ok((p, bot))
}

/// A bot by id or name; an error for a plain project.
pub fn find<'a>(store: &'a Projects, id_or_name: &str) -> anyhow::Result<&'a Project> {
    let want = id_or_name.trim();
    store
        .projects
        .iter()
        .filter(|p| p.is_bot())
        .find(|p| p.id == want || p.name.eq_ignore_ascii_case(want))
        .ok_or_else(|| anyhow::anyhow!("no bot {want:?}"))
}

/// Take a bot off the list and delete its `bot.json`. Its home folder, memory and chats stay.
pub fn remove(store: &mut Projects, id_or_name: &str) -> anyhow::Result<Project> {
    let id = find(store, id_or_name)?.id.clone();
    let p = store.remove(&id)?;
    forget(&p);
    Ok(p)
}

/// Delete a removed bot's `bot.json`, if it had one.
pub fn forget(p: &Project) {
    if let Some(path) = Bot::path(p) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_folder_is_named_after_the_bot() {
        assert!(default_home("Release Notes!").ends_with("leeway-bots/release-notes"));
        assert!(default_home("  ").ends_with("leeway-bots/bot"));
        assert!(default_home("Ünïcode 2").ends_with("leeway-bots/n-code-2"));
        assert!(expand_home("~/bots/a").ends_with("bots/a") && expand_home("~/bots/a").is_absolute());
        assert_eq!(expand_home("/srv/a"), PathBuf::from("/srv/a"));
        assert_eq!(expand_home("~other/a"), PathBuf::from("~other/a"));
    }

    #[test]
    fn purpose_and_picture_are_checked() {
        assert!(checked_purpose("  ").is_err());
        assert_eq!(checked_purpose(" Reads papers ").unwrap(), "Reads papers");
        assert!(checked_purpose(&"x".repeat(1001)).is_err());
        assert!(checked_picture(Some(Picture::Letter { tone: TONES })).is_err());
        assert_eq!(checked_picture(None).unwrap(), Picture::Letter { tone: 0 });
    }

    #[test]
    fn a_bots_file_reads_back_and_keeps_unknown_keys() {
        let b: Bot = serde_json::from_str(r#"{"picture":{"kind":"letter","tone":2},"purpose":"p","later":1}"#).unwrap();
        assert_eq!(b.picture, Picture::Letter { tone: 2 });
        let back = serde_json::to_value(&b).unwrap();
        assert_eq!(back["later"], 1);
        assert_eq!(back["picture"]["kind"], "letter");
    }
}
