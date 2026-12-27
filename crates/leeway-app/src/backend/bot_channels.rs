//! Named local discussion and explicit one-bot channel tasks. A plain note never starts an agent.

use super::*;
use leeway_core::thread::{self, ChannelOrigin, State};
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
    #[serde(default)]
    operation_id: Option<String>,
    #[serde(default)]
    task_status: Option<String>,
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
    #[serde(default)]
    operation_id: Option<String>,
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
        id: new_session_id(),
        name: name.into(),
        description: description.into(),
        participants: vec![],
        messages: vec![],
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
        id: new_session_id(),
        author: "person".into(),
        target: draft.target,
        text: text.into(),
        t: now(),
        delivery: None,
        task_id: None,
        parent_id: draft.parent_id,
        operation_id: None,
        task_status: None,
    });
    Ok(channel.clone())
}

/// Reserve one immutable request and task id under the channel lock. Duplicate operations merely
/// return the original record, even if its dispatch outcome is uncertain. No retry is scheduled.
fn reserve(channels: &mut [Channel], store: &Projects, draft: ChannelPost) -> Res<(Channel, Option<String>)> {
    let operation = draft.operation_id.as_deref().ok_or("A channel task needs an operation ID.")?;
    if !(8..=80).contains(&operation.len()) || !operation.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("Invalid operation ID.".into());
    }
    let channel = channels.iter_mut().find(|c| c.id == draft.id).ok_or("Unknown channel.")?;
    let text = draft.text.trim();
    if let Some(m) = channel.messages.iter().find(|m| m.operation_id.as_deref() == Some(operation)) {
        if m.text != text || m.target != draft.target || m.parent_id != draft.parent_id {
            return Err("This operation already belongs to a different request.".into());
        }
        return Ok((channel.clone(), None));
    }
    let target = draft.target.as_deref().ok_or("Select a bot to assign this task.")?;
    if !channel.participants.iter().any(|id| id == target) || !local_bot(store, target) {
        return Err("The target must be a local channel member.".into());
    }
    let p = store.projects.iter().find(|p| p.id == target).ok_or("Unknown target.")?;
    let bot = bot::Bot::load(p).map_err(err)?;
    if bot.paused || bot.chat.is_none() {
        return Err("The bot must be active and have an existing chat.".into());
    }
    if text.is_empty() || text.len() > 8192 {
        return Err("Write a message of 1–8192 bytes.".into());
    }
    if draft
        .parent_id
        .as_ref()
        .is_some_and(|parent| !channel.messages.iter().any(|m| m.id == *parent && m.parent_id.is_none()))
    {
        return Err("Reply to an existing top-level message in this channel.".into());
    }
    let id = new_session_id();
    channel.messages.push(ChannelMessage {
        id: id.clone(),
        author: "person".into(),
        target: draft.target,
        text: text.into(),
        t: now(),
        delivery: Some("pending".into()),
        task_id: Some(new_session_id()),
        parent_id: draft.parent_id,
        operation_id: Some(operation.into()),
        task_status: None,
    });
    Ok((channel.clone(), Some(id)))
}

fn origin(channel: &Channel, message: &ChannelMessage) -> Option<ChannelOrigin> {
    message.operation_id.as_ref()?;
    Some(ChannelOrigin {
        channel: channel.id.clone(), root_message: message.parent_id.clone().unwrap_or_else(|| message.id.clone()),
        request_message: message.id.clone(), bot: message.target.clone()?, task: message.task_id.clone()?,
        submitted_text: format!("Channel task: your first final response will be posted in the originating channel thread. Do not include private memory or unrelated information.\n\n{}", message.text),
    })
}

/// Read only the dedicated task's typed origin/report, never its transcript. A matching result is
/// persisted as a single reply in the channel log when it is observed. A missing task is visible.
fn reconcile(channel: &mut Channel) -> bool {
    let mut reports = vec![];
    let mut changed = false;
    for message in &channel.messages {
        let Some(origin) = origin(channel, message) else { continue };
        let id = format!("channel-result-{}", origin.task);
        if channel.messages.iter().any(|m| m.id == id) {
            continue;
        }
        let Some(task) = Session::find_exact(&Session::root(), &origin.task) else { continue };
        let Ok(Some(report)) = thread::channel_report(&task) else { continue };
        if report.origin != origin || thread::channel_origin(&task).ok().flatten().as_ref() != Some(&origin) {
            continue;
        }
        reports.push(ChannelMessage {
            id,
            author: origin.bot,
            target: None,
            text: report.text,
            t: report.t,
            delivery: None,
            task_id: Some(origin.task),
            parent_id: Some(origin.root_message),
            operation_id: None,
            task_status: Some(report.state),
        });
        changed = true;
    }
    channel.messages.extend(reports);
    changed
}

fn with_status(mut channel: Channel) -> Channel {
    // Report projection is safe even if the channel reached its storage limit. The source report
    // remains durable in its dedicated session and is not duplicated when eventually reconciled.
    reconcile(&mut channel);
    let origins: Vec<_> = channel.messages.iter().map(|m| origin(&channel, m)).collect();
    for (message, linked) in channel.messages.iter_mut().zip(origins) {
        if message.operation_id.is_none() {
            continue;
        }
        let Some(id) = message.task_id.as_deref() else { continue };
        let Some(task) = Session::find_exact(&Session::root(), id) else {
            message.task_status = Some("uncertain · task unavailable".into());
            continue;
        };
        let Ok(meta) = task.load_meta() else {
            message.task_status = Some("uncertain".into());
            continue;
        };
        let expected = message.target.as_deref();
        if meta.project.as_deref() != expected
            || meta.thread_of.is_none()
            || thread::channel_origin(&task).ok().flatten() != linked
        {
            message.task_status = Some("uncertain · task link incomplete".into());
            continue;
        }
        message.task_status = Some(if thread::is_complete(&task, &meta) {
            "completed".into()
        } else {
            match State::of(&task, &meta) {
                State::Starting => "uncertain · not started".into(),
                State::Done if thread::channel_report(&task).ok().flatten().is_none() => {
                    "turn finished · no channel result".into()
                }
                State::Done => "turn finished".into(),
                state => state.as_str().into(),
            }
        });
    }
    channel
}

impl Backend {
    pub(super) fn list_bot_channels(&self) -> Res<Vec<Channel>> {
        let path = home().join("bot-channels.json");
        let mut channels = read(&path)?;
        if channels.iter_mut().any(reconcile) {
            // Merge against the latest store, under lock, never overwrite a concurrently posted note.
            if let Ok(saved) = update(&path, |rows| {
                for c in rows.iter_mut() {
                    reconcile(c);
                }
                Ok(rows.clone())
            }) {
                channels = saved;
            }
        }
        Ok(channels.into_iter().map(with_status).collect())
    }

    pub(super) fn create_bot_channel(&self, draft: ChannelDraft) -> Res<Channel> {
        update(&home().join("bot-channels.json"), |channels| create(channels, draft))
    }

    pub(super) fn update_bot_channel_participants(&self, draft: ParticipantsEdit) -> Res<Channel> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        update(&home().join("bot-channels.json"), |channels| update_participants(channels, &store, draft))
            .map(with_status)
    }

    pub(super) fn post_bot_channel_note(&self, draft: ChannelPost) -> Res<Channel> {
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let path = home().join("bot-channels.json");
        if !draft.send_as_task {
            return update(&path, |channels| post(channels, &store, draft)).map(with_status);
        }
        // Reserve exactly once before touching any session. The operation receipt survives crashes.
        let (channel, reserved) = update(&path, |channels| reserve(channels, &store, draft))?;
        let Some(id) = reserved else { return Ok(with_status(channel)) };
        let message = channel.messages.iter().find(|m| m.id == id).ok_or("Missing request.")?;
        let origin = origin(&channel, message).ok_or("Missing task origin.")?;
        let result = self.start_channel_task(&origin, &channel.name);
        // Any failure after reservation is conservative: the worker may have accepted the send.
        // No automatic retry even on an apparently new/unstarted session.
        update(&path, |channels| {
            let c = channels.iter_mut().find(|c| c.id == channel.id).ok_or("Unknown channel.")?;
            let m = c.messages.iter_mut().find(|m| m.id == id).ok_or("Unknown request.")?;
            m.delivery = Some(if result.is_ok() { "submitted" } else { "uncertain" }.into());
            Ok(c.clone())
        })
        .map(with_status)
        .map_err(|e| format!("Dispatch may have occurred; refresh before taking action: {e}"))
    }
    fn start_channel_task(&self, origin: &ChannelOrigin, channel_name: &str) -> Res<()> {
        // Re-check opt-in and current settings just before creating work. Local only.
        let rows = read(&home().join("bot-channels.json"))?;
        if !rows.iter().any(|c| c.id == origin.channel && c.participants.contains(&origin.bot)) {
            return Err("The bot is not a channel member.".into());
        }
        let store = Projects::load(&project::default_path()).map_err(err)?;
        let p = store
            .projects
            .iter()
            .find(|p| p.id == origin.bot && p.is_bot() && p.workdir.is_local())
            .ok_or("The target must be local.")?;
        let b = bot::Bot::load(p).map_err(err)?;
        if b.paused {
            return Err("The bot is paused.".into());
        }
        let chat = b.chat.ok_or("Open the bot's chat first.")?;
        if self.session_on_host(&chat).is_some() {
            return Err("Remote channel tasks are not supported.".into());
        }
        let root = Session::root();
        let parent = Session::find_exact(&root, &chat).ok_or("Open the bot's chat first.")?;
        let meta = parent.load_meta().map_err(err)?;
        if meta.project.as_deref() != Some(origin.bot.as_str()) || meta.thread_of.is_some() {
            return Err("Invalid target chat.".into());
        }
        let (mut config, dir) =
            crate::scheduler::project_config(&self.registry, Some(p), p.model.as_deref()).map_err(err)?;
        config.threads = false;
        config.workdir = Some(dir.clone());
        let task = Session::create_as(&root, &origin.task, &dir, &config, true).map_err(err)?;
        let title = format!(
            "Channel #{channel_name}: {}",
            leeway_core::title::fallback(
                origin.submitted_text.split_once("\n\n").map(|(_, text)| text).unwrap_or("Task")
            )
        );
        thread::adopt(&parent.dir, &meta, &task, &title, TitleSource::Person).map_err(err)?;
        thread::set_channel_origin(&task, origin).map_err(err)?;
        if !self.pool.deliver(&origin.task, Cmd::Send(origin.submitted_text.clone())).map_err(err)? {
            return Err("The task was created but delivery was not confirmed.".into());
        }
        Ok(())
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
        let room = Channel {
            id: "room".into(),
            name: "Research".into(),
            description: String::new(),
            participants: vec![],
            messages: vec![],
        };
        update(&path, |channels| {
            channels.push(room);
            Ok(())
        })
        .unwrap();
        let store = Projects::default();
        let note = ChannelPost {
            id: "room".into(),
            target: None,
            text: "Keep this".into(),
            send_as_task: false,
            parent_id: None,
            operation_id: None,
        };
        update(&path, |channels| post(channels, &store, note)).unwrap();
        let invalid = ChannelPost {
            id: "room".into(),
            target: Some("outsider".into()),
            text: "No".into(),
            send_as_task: false,
            parent_id: None,
            operation_id: None,
        };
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
            id: "room".into(),
            target: None,
            text: "Reply".into(),
            send_as_task: false,
            parent_id: Some("m1".into()),
            operation_id: None,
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
        assert!(create(
            &mut channels,
            ChannelDraft { name: "Research".into(), description: "Notes".into(), participants: vec!["unknown".into()] }
        )
        .is_err());
        assert!(channels.is_empty());
        let c = create(
            &mut channels,
            ChannelDraft { name: "Research".into(), description: "Notes".into(), participants: vec![] },
        )
        .unwrap();
        assert!(c.participants.is_empty());
        assert_eq!(c.description, "Notes");
        assert!(update_participants(
            &mut channels,
            &store,
            ParticipantsEdit { id: c.id, participants: vec!["unknown".into()] }
        )
        .is_err());
    }
}
