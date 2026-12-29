//! Bots: standing workers you talk to, each with a purpose. A bot is a project of kind `bot` in `projects.json`, so its
//! chats, memory, artifacts, workbench, MCP servers and computer are a project's. What a bot adds is kept beside the
//! project, in `~/.leeway/projects/ID/bot.json`:
//!
//! ```json
//! {
//!   "picture": {"kind": "letter", "tone": 1},
//!   "purpose": "Keeps an eye on our competitors' pricing and launches, and writes me a Monday summary.",
//!   "chat": "SESSION_ID"
//! }
//! ```
//!
//! A bot's working folder is its home folder, `~/leeway-bots/NAME` unless another is picked; it is made when the bot
//! is. A bot runs on the computer it was made on, for good: this one, or an SSH host. A bot on a host has its own copy
//! there, a bot of the host's (made by the app through the host's relay), where its chat, threads, memory and runs
//! live; this computer keeps the bot's entry and its settings, and hands the host copy its settings and the other
//! bots' names and purposes (`roster`). The host never runs the bot's routines by itself: this computer says when
//! one is due and has the host run it.
//!
//! **One chat.** A bot has one conversation, its `chat`: the app makes it when the bot is made (or first opened) and
//! starts it with [`intro`], so the bot greets the person before they write. Longer work goes to threads of that chat;
//! compaction keeps the one conversation going. A bot's routines (schedules with its id, in the app's schedules
//! file) run as threads of its chat too, and report there. Every session of the bot's project gets [`prompt_block`] in its system
//! prompt: who the bot is, its purpose, how to work, and the other bots.

use crate::project::{Draft, Edit, Folder, Kind, Project, Projects};
use crate::util::flatten_whitespace;
use leeway_prompts::context;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::PathBuf;

/// How many tones a letter picture can have: the app's greys, darkest first.
pub const TONES: u8 = 3;

/// The most an image picture may take, as a data URL (the window makes it a small square first).
pub const IMAGE_MAX: usize = 300_000;

/// The built-in icons a bot's picture can be, by name (the window draws each).
pub const AVATAR_ICONS: &[&str] = &[
    "avatar-atlas",
    "avatar-lumen",
    "avatar-ember",
    "avatar-sprout",
    "avatar-orbit",
    "avatar-echo",
    "avatar-prism",
    "avatar-bolt",
    "avatar-architect",
    "avatar-engineer",
    "avatar-scientist",
    "avatar-medic",
    "avatar-gardener",
    "avatar-chef",
    "avatar-musician",
    "avatar-artist",
    "avatar-teacher",
    "avatar-librarian",
    "avatar-accountant",
    "avatar-analyst",
    "avatar-detective",
    "avatar-journalist",
    "avatar-photographer",
    "avatar-astronomer",
    "avatar-diver",
    "avatar-aviator",
    "avatar-sailor",
    "avatar-mountaineer",
    "avatar-cyclist",
    "avatar-runner",
    "avatar-yogi",
    "avatar-explorer",
    "avatar-mechanic",
    "avatar-carpenter",
    "avatar-blacksmith",
    "avatar-potter",
    "avatar-tailor",
    "avatar-electrician",
    "avatar-farmer",
    "avatar-beekeeper",
    "avatar-navigator",
    "avatar-translator",
    "avatar-diplomat",
    "avatar-judge",
    "avatar-historian",
    "avatar-cartographer",
    "avatar-curator",
    "avatar-designer",
    "avatar-game-master",
    "avatar-animator",
    "avatar-producer",
    "avatar-director",
    "avatar-sound-engineer",
    "avatar-magician",
    "avatar-puppeteer",
    "avatar-dancer",
    "avatar-ranger",
    "avatar-meteorologist",
    "avatar-geologist",
    "avatar-roboticist",
    "avatar-chemist",
    "avatar-mathematician",
    "avatar-archaeologist",
    "avatar-botanist",
];

pub const ICONS: &[&str] = &["bot", "search", "book", "code", "chart", "shield", "mail", "calendar"];

/// A bot's picture: the first letter of its name on one of the app's tones, one of the built-in icons, or an image
/// you picked, kept as a `data:image/...;base64,` URL.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Picture {
    Letter {
        #[serde(default)]
        tone: u8,
    },
    Icon {
        name: String,
    },
    Image {
        data: String,
    },
}

/// A bot's one permission setting, for its chat, threads and routine runs alike.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permissions {
    /// Only destructive calls ask (Auto-approve).
    #[default]
    AllowSafe,
    /// Every call runs without asking (Approve all).
    AlwaysAllow,
}

impl Permissions {
    pub fn mode(self) -> crate::permission::Mode {
        match self {
            Permissions::AllowSafe => crate::permission::Mode::Auto,
            Permissions::AlwaysAllow => crate::permission::Mode::Bypass,
        }
    }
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
    /// The id of the bot's one chat, once made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    /// Suggested routines the person dismissed in the chat, by the key the app gives each suggestion (newest last).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dismissed: Vec<String>,
    #[serde(default)]
    pub permissions: Permissions,
    /// Paused: its routines don't run (each due run is recorded as skipped).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
    /// The primary bot: the one the person talks to for all of them. Once there is a bot, exactly one is (see
    /// [`settle_primary`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub primary: bool,
    /// The speech-to-speech model its voice mode uses, as `provider/model`; None: the one in Settings > Voice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_model: Option<String>,
    /// The other bots, as the app that made this bot's host copy knows them; None: the bots on this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roster: Option<Vec<Peer>>,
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

/// The first message of a bot's chat (`prompts/bots/intro.md`), sent by the app, not the person: the window shows the
/// bot's reply only.
pub fn intro() -> String {
    leeway_prompts::render("bots/intro.md", ())
}

/// Another bot, as a bot's roster names it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    pub name: String,
    #[serde(default)]
    pub purpose: String,
}

/// Who a session of a bot's project works for, read from the bot's files when the session opens (see
/// [`crate::project::Project::apply`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Persona {
    pub name: String,
    pub purpose: String,
    /// The other bots, as (name, purpose).
    pub others: Vec<(String, String)>,
    /// Those of `others` on another computer, by name: work for them goes through the app (see [`crate::bot_mail`]).
    pub elsewhere: Vec<String>,
    /// The primary bot: the person brings it anything (see [`Bot::primary`]).
    pub primary: bool,
}

/// The persona of bot `p`, with the other bots in `store`.
pub fn persona(p: &Project, store: &Projects) -> Persona {
    let b = Bot::load(p).unwrap_or_default();
    let primary = b.primary;
    let here = |o: &Project| o.is_bot() && o.id != p.id && o.workdir.machine() == p.workdir.machine();
    if let Some(roster) = b.roster {
        // A host copy: the bots it can send work to are the other copies on its host.
        let others: Vec<(String, String)> =
            roster.into_iter().filter(|o| o.name != p.name).map(|o| (o.name, o.purpose)).collect();
        let elsewhere = others
            .iter()
            .filter(|(name, _)| !store.projects.iter().any(|o| here(o) && &o.name == name))
            .map(|(name, _)| name.clone())
            .collect();
        return Persona { name: p.name.clone(), purpose: b.purpose, others, elsewhere, primary };
    }
    let purpose = b.purpose;
    let bots: Vec<&Project> = store.projects.iter().filter(|o| o.is_bot() && o.id != p.id).collect();
    let others = bots.iter().map(|o| (o.name.clone(), Bot::load(o).map(|b| b.purpose).unwrap_or_default())).collect();
    let elsewhere = bots.iter().filter(|o| !here(o)).map(|o| o.name.clone()).collect();
    Persona { name: p.name.clone(), purpose, others, elsewhere, primary }
}

/// The tool a bot's chat sends another bot work with (the app's).
pub const MESSAGE_BOT: &str = "message_bot";

/// What a bot's sessions add to their system prompt (`prompts/bots/bot.md`). A thread of the bot's chat gets a short
/// version (`prompts/bots/thread.md`): it does one piece of the bot's work and reports to the chat.
pub fn prompt_block(b: &Persona, thread: bool) -> String {
    let purpose = flatten_whitespace(&b.purpose);
    if thread {
        return format!("\n{}\n", leeway_prompts::render("bots/thread.md", context! { name => &b.name, purpose }));
    }
    let others: Vec<leeway_prompts::Value> = b
        .others
        .iter()
        .map(|(name, purpose)| context! { name, purpose => flatten_whitespace(purpose), away => b.elsewhere.contains(name) })
        .collect();
    let text = leeway_prompts::render(
        "bots/bot.md",
        context! {
            name => &b.name,
            purpose,
            others,
            primary => b.primary,
            message_bot => MESSAGE_BOT,
            start_thread => crate::thread::START,
        },
    );
    format!("\n{text}\n")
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

/// A bot's name as a folder name: lower case, with dashes.
pub fn slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "bot".into()
    } else {
        slug.into()
    }
}

/// The home folder a bot gets when none is picked: `~/leeway-bots/NAME`, its name in lower case with dashes.
pub fn default_home(name: &str) -> PathBuf {
    let base = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(leeway_host::home_dir);
    base.join("leeway-bots").join(slug(name))
}

/// `~` and `~/...` as the person's home folder; any other path as it is.
pub(crate) fn expand_home(path: &str) -> PathBuf {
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
        Picture::Icon { name } if !ICONS.contains(&name.as_str()) && !AVATAR_ICONS.contains(&name.as_str()) => {
            anyhow::bail!("there's no icon called {name:?}")
        }
        Picture::Image { data } => {
            let kind =
                ["png", "jpeg", "webp", "gif"].iter().any(|k| data.starts_with(&format!("data:image/{k};base64,")));
            if !kind {
                anyhow::bail!("a picture is a PNG, JPEG, WebP or GIF image");
            }
            if data.len() > IMAGE_MAX {
                anyhow::bail!("the picture is too big ({} KB at most)", IMAGE_MAX / 1000);
            }
            Ok(Picture::Image { data })
        }
        p => Ok(p),
    }
}

/// What the bot's Settings change; what is left out stays as it is.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct BotEdit {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub purpose: Option<String>,
    #[serde(default)]
    pub picture: Option<Picture>,
    #[serde(default)]
    pub permissions: Option<Permissions>,
    #[serde(default)]
    pub paused: Option<bool>,
    /// The model its chats start on, as `provider/model`; Some(None) or blank: the one in the person's settings.
    #[serde(default, deserialize_with = "crate::project::present")]
    pub model: Option<Option<String>>,
    /// The model its voice mode uses, as `provider/model`; Some(None) or blank: the one in Settings > Voice.
    #[serde(default, deserialize_with = "crate::project::present")]
    pub voice_model: Option<Option<String>>,
    /// The other bots, for a host copy (see [`Bot::roster`]).
    #[serde(default)]
    pub roster: Option<Vec<Peer>>,
    /// Make it the primary bot (the others stop being it). The primary bot stops being it only when another is made
    /// primary; a host copy follows its bot.
    #[serde(default)]
    pub primary: Option<bool>,
}

/// Change bot `id_or_name` in `store` and its `bot.json`. Everything is checked before anything is written.
pub fn edit(store: &mut Projects, id_or_name: &str, e: BotEdit) -> anyhow::Result<(Project, Bot)> {
    let p = find(store, id_or_name)?.clone();
    let mut bot = Bot::load(&p)?;
    if let Some(purpose) = &e.purpose {
        bot.purpose = checked_purpose(purpose)?;
    }
    if let Some(picture) = e.picture {
        bot.picture = checked_picture(Some(picture))?;
    }
    if let Some(perm) = e.permissions {
        bot.permissions = perm;
    }
    if let Some(paused) = e.paused {
        bot.paused = paused;
    }
    if let Some(voice_model) = e.voice_model {
        bot.voice_model = voice_model.map(|m| m.trim().to_string()).filter(|m| m.contains('/'));
    }
    if let Some(roster) = e.roster {
        bot.roster = Some(roster);
    }
    if let Some(primary) = e.primary {
        if bot.primary && !primary && bot.roster.is_none() {
            anyhow::bail!("{} is the primary bot: make another bot primary instead", p.name);
        }
        bot.primary = primary;
    }
    let model = e.model.map(|m| m.filter(|m| !m.trim().is_empty()));
    let p = if e.name.is_some() || model.is_some() {
        store.update(&p.id, Edit { name: e.name, model, ..Edit::default() })?
    } else {
        p
    };
    bot.save(&p)?;
    if e.primary == Some(true) {
        for o in store.projects.iter().filter(|o| o.is_bot() && o.id != p.id) {
            if let Ok(mut ob) = Bot::load(o) {
                if ob.primary {
                    ob.primary = false;
                    ob.save(o)?;
                }
            }
        }
    }
    Ok((p, bot))
}

/// Add a bot to `store`: its project (kind `bot`) and its `bot.json`. Its home folder is made if it isn't there.
pub fn create(store: &mut Projects, draft: BotDraft) -> anyhow::Result<(Project, Bot)> {
    let purpose = checked_purpose(&draft.purpose)?;
    let picture = checked_picture(draft.picture)?;
    store.checked_name(&draft.name, None)?;
    let workdir = match draft.workdir {
        None => Folder::local(default_home(&draft.name)),
        // A folder on a host is made there, by the host's copy of the bot.
        Some(Folder::Ssh { host, path }) => {
            let path = path.trim();
            let path = if path.is_empty() { format!("~/leeway-bots/{}", slug(&draft.name)) } else { path.to_string() };
            Folder::Ssh { host, path }
        }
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
    let mut p = store.create(Draft {
        name: draft.name,
        kind: Kind::Bot,
        workdir: Some(workdir),
        workbench: draft.workbench,
        ..Draft::default()
    })?;
    if let Some(m) = draft.model.filter(|m| !m.trim().is_empty()) {
        match store.update(&p.id, Edit { model: Some(Some(m)), ..Edit::default() }) {
            Ok(q) => p = q,
            Err(e) => {
                let _ = store.remove(&p.id);
                return Err(e);
            }
        }
    }
    let bot = Bot { picture, purpose, ..Bot::default() };
    if let Err(e) = bot.save(&p) {
        let _ = store.remove(&p.id);
        return Err(e);
    }
    // The first bot is the primary one.
    settle_primary(store)?;
    let bot = Bot::load(&p)?;
    Ok((p, bot))
}

/// Keep exactly one primary bot among the bots made on this computer (a host copy has a roster and follows its bot):
/// with none, the first one made becomes it; with more than one, the first stays it. Returns its id; None with no
/// bots.
pub fn settle_primary(store: &Projects) -> anyhow::Result<Option<String>> {
    let mut bots = Vec::new();
    for p in store.projects.iter().filter(|p| p.is_bot()) {
        // A bot whose file can't be read is left as it is.
        let Ok(b) = Bot::load(p) else { continue };
        if b.roster.is_none() {
            bots.push((p, b));
        }
    }
    let keep = bots.iter().position(|(_, b)| b.primary).unwrap_or(0);
    for (i, (p, b)) in bots.iter_mut().enumerate() {
        if b.primary != (i == keep) {
            b.primary = i == keep;
            b.save(p)?;
        }
    }
    Ok(bots.get(keep).map(|(p, _)| p.id.clone()))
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

/// Take a bot off the list and delete its `bot.json`. Its home folder, memory and chats stay. When it was the primary
/// bot, the first of the others made becomes it.
pub fn remove(store: &mut Projects, id_or_name: &str) -> anyhow::Result<Project> {
    let id = find(store, id_or_name)?.id.clone();
    let p = store.remove(&id)?;
    forget(&p);
    settle_primary(store)?;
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
    fn every_bot_chat_and_task_gets_scope_rules_beside_its_editable_purpose() {
        let purpose = "Review and test application code.";
        for primary in [false, true] {
            let persona = Persona {
                name: "Engineer".into(),
                purpose: purpose.into(),
                others: vec![("Designer".into(), "Design interfaces.".into())],
                primary,
                ..Persona::default()
            };
            for thread in [false, true] {
                let text = prompt_block(&persona, thread);
                assert!(text.contains(purpose));
                assert_eq!(text.matches("Your purpose defines your usual focus.").count(), 1);
                assert!(text.contains("politely flag the mismatch"));
                assert!(text.contains("person explicitly directs you"));
                assert!(text.contains("not permission to change your standing purpose"));
                assert!(text.contains("another bot delegates work outside your focus"));
                assert!(text.contains("never a false completion"));
                if thread {
                    assert!(!text.contains(MESSAGE_BOT), "tasks must not be told to use bot messaging");
                } else {
                    assert!(text.contains("Designer"));
                    assert!(text.contains(MESSAGE_BOT));
                    if primary {
                        assert!(text.contains("explain any gap in coverage"));
                    }
                }
            }
            assert_eq!(persona.purpose, purpose, "user purpose remains unchanged");
        }
    }

    #[test]
    fn a_bot_without_peers_does_not_invent_a_referral_tool() {
        let persona = Persona { name: "Solo".into(), purpose: "Research.".into(), ..Persona::default() };
        let text = prompt_block(&persona, false);
        assert!(text.contains("Suggest a suitable bot if you know one"));
        assert!(text.contains("tools that are actually available"));
        assert!(!text.contains(MESSAGE_BOT));
    }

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
        let png = Picture::Image { data: "data:image/png;base64,iVBORw0KGgo=".into() };
        assert_eq!(checked_picture(Some(png.clone())).unwrap(), png);
        assert!(checked_picture(Some(Picture::Image { data: "data:text/html;base64,PGI+".into() })).is_err());
        let big = format!("data:image/png;base64,{}", "A".repeat(IMAGE_MAX));
        assert!(checked_picture(Some(Picture::Image { data: big })).is_err());
        let icon = Picture::Icon { name: "search".into() };
        assert_eq!(checked_picture(Some(icon.clone())).unwrap(), icon);
        assert!(checked_picture(Some(Picture::Icon { name: "nope".into() })).is_err());
        for name in AVATAR_ICONS {
            let picture = Picture::Icon { name: (*name).into() };
            assert_eq!(checked_picture(Some(picture.clone())).unwrap(), picture);
            let saved = serde_json::to_string(&picture).unwrap();
            assert_eq!(serde_json::from_str::<Picture>(&saved).unwrap(), picture);
        }
        let back: Picture = serde_json::from_value(serde_json::json!({"kind": "icon", "name": "mail"})).unwrap();
        assert_eq!(back, Picture::Icon { name: "mail".into() });
    }

    #[test]
    fn permissions_and_pause_read_back() {
        let b: Bot = serde_json::from_str(r#"{"purpose":"p"}"#).unwrap();
        assert_eq!(b.permissions, Permissions::AllowSafe);
        assert_eq!(b.permissions.mode(), crate::permission::Mode::Auto);
        assert!(!b.paused);
        let b: Bot = serde_json::from_str(r#"{"purpose":"p","permissions":"always_allow","paused":true}"#).unwrap();
        assert_eq!(b.permissions.mode(), crate::permission::Mode::Bypass);
        assert!(b.paused);
        assert!(serde_json::to_value(Bot::default()).unwrap().get("paused").is_none());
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
