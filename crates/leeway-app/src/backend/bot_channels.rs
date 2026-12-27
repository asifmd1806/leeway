//! Named local coordination logs. These are not agent chats: messages are authored by the person and
//! an explicit person-authorized task dispatch can target one local participant. Notes alone wake no bot.

use super::*;
use leeway_core::util::{new_session_id, now};

const MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Channel {
    id: String,
    name: String,
    participants: Vec<String>,
    messages: Vec<ChannelMessage>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ChannelMessage {
    id: String,
    author: String,
    target: Option<String>,
    text: String,
    t: f64,
    #[serde(default)]
    delivery: Option<String>,
    #[serde(default)]
    task_id: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct ChannelDraft {
    name: String,
    participants: Vec<String>,
}

#[derive(Deserialize)]
pub(super) struct ChannelPost {
    id: String,
    target: Option<String>,
    text: String,
    #[serde(default)]
    send_as_task: bool,
}

fn read(path: &Path) -> Res<Vec<Channel>> {
    match std::fs::read(path) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(err),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(err(e)),
    }
}

// Use a process-independent lock and atomic replacement, so a desktop and local web server don't
// overwrite each other's changes. Parse errors are surfaced, never treated as an empty database.
fn update<T>(path: &Path, apply: impl FnOnce(&mut Vec<Channel>) -> Res<T>) -> Res<T> {
    use std::io::Write;
    let parent = path.parent().ok_or("missing channel data directory")?;
    std::fs::create_dir_all(parent).map_err(err)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))
        .map_err(err)?;
    lock.lock().map_err(err)?;
    let mut channels = read(path)?;
    let result = apply(&mut channels)?;
    let bytes = serde_json::to_vec(&channels).map_err(err)?;
    if bytes.len() > MAX_BYTES {
        return Err("Channel log storage is full; no changes were saved.".into());
    }
    let tmp = path.with_extension(format!("{}.tmp", new_session_id()));
    let saved = (|| -> Res<()> {
        let mut file = std::fs::OpenOptions::new().create_new(true).write(true).open(&tmp).map_err(err)?;
        file.write_all(&bytes).map_err(err)?;
        file.sync_all().map_err(err)?;
        drop(file);
        std::fs::rename(&tmp, path).map_err(err)?;
        Ok(())
    })();
    if saved.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    saved?;
    #[cfg(unix)]
    std::fs::File::open(parent).and_then(|dir| dir.sync_all()).map_err(err)?;
    Ok(result)
}

fn local_bot(store: &Projects, id: &str) -> bool {
    store.projects.iter().any(|p| p.id == id && p.is_bot() && p.workdir.is_local())
}

fn create(channels: &mut Vec<Channel>, store: &Projects, draft: ChannelDraft) -> Res<Channel> {
    let name = draft.name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err("Use a channel name of 1–80 characters.".into());
    }
    if channels.iter().any(|c| c.name.eq_ignore_ascii_case(name)) {
        return Err("A channel with that name already exists.".into());
    }
    let mut participants = draft.participants;
    participants.sort();
    participants.dedup();
    if participants.is_empty() || participants.iter().any(|id| !local_bot(store, id)) {
        return Err("Select at least one existing local bot. Remote bots are not supported.".into());
    }
    let channel = Channel { id: new_session_id(), name: name.into(), participants, messages: vec![] };
    channels.push(channel.clone());
    Ok(channel)
}

fn post(channels: &mut [Channel], store: &Projects, draft: ChannelPost) -> Res<Channel> {
    let channel = channels.iter_mut().find(|c| c.id == draft.id).ok_or("Unknown channel.")?;
    let text = draft.text.trim();
    if text.is_empty() || text.len() > 8192 {
        return Err("Write a message of 1–8192 bytes.".into());
    }
    if draft.target.as_ref().is_some_and(|id| !channel.participants.contains(id) || !local_bot(store, id)) {
        return Err("The target must be an existing local participant.".into());
    }
    if draft.send_as_task && draft.target.is_none() {
        return Err("Select a single target to send a task.".into());
    }
    channel.messages.push(ChannelMessage {
        id: new_session_id(), author: "person".into(), target: draft.target, text: text.into(), t: now(),
        delivery: draft.send_as_task.then(|| "pending".into()), task_id: None,
    });
    Ok(channel.clone())
}

impl Backend {
    pub(super) fn list_bot_channels(&self) -> Res<Vec<Channel>> {
        read(&home().join("bot-channels.json"))
    }

    pub(super) fn create_bot_channel(&self, draft: ChannelDraft) -> Res<Channel> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        update(&home().join("bot-channels.json"), |channels| create(channels, &store, draft))
    }

    pub(super) fn post_bot_channel_note(&self, draft: ChannelPost) -> Res<Channel> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        // Validate the existing local chat before recording intent. Never bootstrap a different bot,
        // route via a remote host, impersonate a peer, or retry dispatch automatically.
        let chat = if draft.send_as_task {
            let id = draft.target.as_deref().ok_or("Select a target.")?;
            let p = store.projects.iter().find(|p| p.id == id && p.is_bot() && p.workdir.is_local())
                .ok_or("The target is not a local bot.")?;
            let bot = bot::Bot::load(p).map_err(err)?;
            if bot.paused {
                return Err("The target bot is paused.".into());
            }
            let chat = bot.chat.ok_or("Open the target bot's chat first.")?;
            let session = Session::find_exact(&Session::root(), &chat).ok_or("Open the target bot's chat first.")?;
            let meta = session.load_meta().map_err(err)?;
            if meta.project.as_deref() != Some(id) || meta.thread_of.is_some() || self.session_on_host(&chat).is_some() {
                return Err("The target has no valid local chat.".into());
            }
            Some(chat)
        } else {
            None
        };
        let path = home().join("bot-channels.json");
        let channel = update(&path, |channels| post(channels, &store, draft))?;
        let Some(chat) = chat else { return Ok(channel) };
        let message = channel.messages.last().ok_or("No message recorded.")?;
        // The pending record survives a crash. A failed add_task may already have created a
        // task, so failure is uncertain, not a reason to replay. Only this person's text is sent.
        let result = self.add_task(&chat, &message.text);
        update(&path, |channels| {
            let channel = channels.iter_mut().find(|c| c.id == channel.id).ok_or("Unknown channel.")?;
            let saved = channel.messages.iter_mut().find(|m| m.id == message.id).ok_or("Unknown message.")?;
            match result {
                Ok(id) => { saved.delivery = Some("submitted".into()); saved.task_id = Some(id); }
                Err(_) => saved.delivery = Some("uncertain".into()),
            }
            Ok(channel.clone())
        }).map_err(|e| format!("Task dispatch may have occurred. Refresh and check the bot task list before retrying: {e}"))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn notes_round_trip_and_failed_mutation_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rooms.json");
        let room = Channel { id: "room".into(), name: "Research".into(), participants: vec![], messages: vec![] };
        update(&path, |channels| { channels.push(room); Ok(()) }).unwrap();
        let store = Projects::default();
        let note = ChannelPost { id: "room".into(), target: None, text: "Keep this".into(), send_as_task: false };
        update(&path, |channels| post(channels, &store, note)).unwrap();
        let invalid = ChannelPost { id: "room".into(), target: Some("outsider".into()), text: "No".into(), send_as_task: false };
        assert!(update(&path, |channels| post(channels, &store, invalid)).is_err());
        let saved = read(&path).unwrap();
        assert_eq!(saved[0].messages.len(), 1);
        assert_eq!(saved[0].messages[0].author, "person");
        assert_eq!(saved[0].messages[0].text, "Keep this");
    }

    #[test]
    fn corrupt_log_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rooms.json");
        std::fs::write(&path, "corrupt").unwrap();
        assert!(update(&path, |_| Ok(())).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "corrupt");
    }

    #[test]
    fn unknown_or_empty_roster_rejected() {
        let store = Projects::default();
        let mut channels = vec![];
        for participants in [vec![], vec!["unknown".into()]] {
            assert!(create(&mut channels, &store, ChannelDraft { name: "Research".into(), participants }).is_err());
        }
        assert!(channels.is_empty());
    }
}
