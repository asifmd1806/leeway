//! Named local channels and threaded discussion, authored by the person. No channel post starts an agent.
//! Retain earlier task metadata for compatibility, but new dispatch is deferred.

use super::*;
use leeway_core::util::{new_session_id, now};

const MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Channel {
    id: String,
    name: String,
    #[serde(default)]
    description: String,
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
    #[serde(default)]
    parent_id: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct ChannelDraft {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    participants: Vec<String>,
}

#[derive(Deserialize)]
pub(super) struct ChannelPost {
    id: String,
    target: Option<String>,
    text: String,
    #[serde(default)]
    send_as_task: bool,
    #[serde(default)]
    parent_id: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct ParticipantsEdit {
    id: String,
    participants: Vec<String>,
}

fn update_participants(channels: &mut [Channel], store: &Projects, draft: ParticipantsEdit) -> Res<Channel> {
    let channel = channels.iter_mut().find(|c| c.id == draft.id).ok_or("Unknown channel.")?;
    let mut participants = draft.participants;
    participants.sort();
    participants.dedup();
    if participants.iter().any(|id| !local_bot(store, id)) {
        return Err("Only existing local bots can join a channel.".into());
    }
    channel.participants = participants;
    Ok(channel.clone())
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

fn create(channels: &mut Vec<Channel>, draft: ChannelDraft) -> Res<Channel> {
    let name = draft.name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err("Use a channel name of 1–80 characters.".into());
    }
    if channels.iter().any(|c| c.name.eq_ignore_ascii_case(name)) {
        return Err("A channel with that name already exists.".into());
    }
    if !draft.participants.is_empty() {
        return Err("Create the channel first, then manage participants from its details.".into());
    }
    let description = draft.description.trim();
    if description.chars().count() > 500 {
        return Err("Use a description of at most 500 characters.".into());
    }
    let channel = Channel {
        id: new_session_id(), name: name.into(), description: description.into(),
        participants: vec![], messages: vec![],
    };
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
    if draft.send_as_task {
        return Err("Channel task dispatch is not enabled; post a discussion message instead.".into());
    }
    if let Some(parent) = draft.parent_id.as_deref() {
        if !channel.messages.iter().any(|m| m.id == parent && m.parent_id.is_none()) {
            return Err("Reply to an existing top-level message in this channel.".into());
        }
    }
    channel.messages.push(ChannelMessage {
        id: new_session_id(), author: "person".into(), target: draft.target, text: text.into(), t: now(),
        delivery: None, task_id: None, parent_id: draft.parent_id,
    });
    Ok(channel.clone())
}

impl Backend {
    pub(super) fn list_bot_channels(&self) -> Res<Vec<Channel>> {
        read(&home().join("bot-channels.json"))
    }

    pub(super) fn create_bot_channel(&self, draft: ChannelDraft) -> Res<Channel> {
        update(&home().join("bot-channels.json"), |channels| create(channels, draft))
    }

    pub(super) fn update_bot_channel_participants(&self, draft: ParticipantsEdit) -> Res<Channel> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        update(&home().join("bot-channels.json"), |channels| update_participants(channels, &store, draft))
    }

    pub(super) fn post_bot_channel_note(&self, draft: ChannelPost) -> Res<Channel> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        update(&home().join("bot-channels.json"), |channels| post(channels, &store, draft))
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
        let room = Channel { id: "room".into(), name: "Research".into(), description: String::new(), participants: vec![], messages: vec![] };
        update(&path, |channels| { channels.push(room); Ok(()) }).unwrap();
        let store = Projects::default();
        let note = ChannelPost { id: "room".into(), target: None, text: "Keep this".into(), send_as_task: false, parent_id: None };
        update(&path, |channels| post(channels, &store, note)).unwrap();
        let invalid = ChannelPost { id: "room".into(), target: Some("outsider".into()), text: "No".into(), send_as_task: false, parent_id: None };
        assert!(update(&path, |channels| post(channels, &store, invalid)).is_err());
        let saved = read(&path).unwrap();
        assert_eq!(saved[0].messages.len(), 1);
        assert_eq!(saved[0].messages[0].author, "person");
        assert_eq!(saved[0].messages[0].text, "Keep this");
    }

    #[test]
    fn legacy_task_records_survive_thread_posting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rooms.json");
        std::fs::write(&path, r#"[{"id":"room","name":"Research","participants":["bot"],"messages":[{"id":"m1","author":"person","target":"bot","text":"Earlier task","t":1.0,"delivery":"submitted","task_id":"task1"}]}]"#).unwrap();
        let store = Projects::default();
        let old = read(&path).unwrap();
        assert!(old[0].messages[0].parent_id.is_none());
        assert!(old[0].description.is_empty());
        let reply = ChannelPost {
            id: "room".into(), target: None, text: "Reply".into(), send_as_task: false,
            parent_id: Some("m1".into()),
        };
        update(&path, |channels| post(channels, &store, reply)).unwrap();
        let saved = read(&path).unwrap();
        assert_eq!(saved[0].messages[0].task_id.as_deref(), Some("task1"));
        assert_eq!(saved[0].messages[0].delivery.as_deref(), Some("submitted"));
        assert_eq!(saved[0].messages[1].parent_id.as_deref(), Some("m1"));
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
    fn unknown_roster_rejected_but_empty_allowed() {
        let store = Projects::default();
        let mut channels = vec![];
        assert!(create(&mut channels, ChannelDraft { name: "Research".into(), description: "Notes".into(), participants: vec!["unknown".into()] }).is_err());
        assert!(channels.is_empty());
        let c = create(&mut channels, ChannelDraft { name: "Research".into(), description: "Notes".into(), participants: vec![] }).unwrap();
        assert!(c.participants.is_empty());
        assert_eq!(c.description, "Notes");
        assert!(update_participants(&mut channels, &store, ParticipantsEdit { id: c.id, participants: vec!["unknown".into()] }).is_err());
    }
}
