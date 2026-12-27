//! Named local discussion and explicit inline channel mentions. A plain note never starts an agent.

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mentions: Option<MentionRequest>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    assignments: Vec<ChannelAssignment>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct MentionRequest {
    targets: Vec<String>,
    channel: bool,
    required: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ChannelAssignment {
    bot: String,
    task: String,
    delivery: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    outcome: Option<String>,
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
    #[serde(default)]
    mentions: Option<MentionRequest>,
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
    if draft.send_as_task || draft.mentions.is_some() {
        return Err("A structured mention must be explicitly sent.".into());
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
        mentions: None,
        assignments: vec![],
    });
    Ok(channel.clone())
}

/// Reserve one immutable request and task id under the channel lock. Duplicate operations merely
/// return the original record, even if its dispatch outcome is uncertain. No retry is scheduled.
fn reserve(channels: &mut [Channel], store: &Projects, draft: ChannelPost) -> Res<(Channel, Option<String>)> {
    if draft.mentions.is_some() {
        return reserve_mentions(channels, store, draft);
    }
    let operation = draft.operation_id.as_deref().ok_or("A channel task needs an operation ID.")?;
    if !(8..=80).contains(&operation.len()) || !operation.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("Invalid operation ID.".into());
    }
    let channel = channels.iter_mut().find(|c| c.id == draft.id).ok_or("Unknown channel.")?;
    let text = draft.text.trim();
    if let Some(m) = channel.messages.iter().find(|m| m.operation_id.as_deref() == Some(operation)) {
        if m.mentions.is_some() || m.text != text || m.target != draft.target || m.parent_id != draft.parent_id {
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
        mentions: None,
        assignments: vec![],
    });
    Ok((channel.clone(), Some(id)))
}

fn eligible(store: &Projects, id: &str) -> bool {
    let Some(p) = store.projects.iter().find(|p| p.id == id && p.is_bot() && p.workdir.is_local()) else {
        return false;
    };
    let Ok(b) = bot::Bot::load(p) else { return false };
    !b.paused && b.chat.is_some()
}

/// Explicit recipient snapshot; no text parsing grants authority. The client supplies the exact
/// expanded @channel recipients, so a changed roster cannot silently add new recipients.
fn reserve_mentions(
    channels: &mut [Channel],
    store: &Projects,
    mut draft: ChannelPost,
) -> Res<(Channel, Option<String>)> {
    let operation = draft.operation_id.as_deref().ok_or("A mention needs an operation ID.")?;
    if !(8..=80).contains(&operation.len()) || !operation.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("Invalid operation ID.".into());
    }
    if draft.target.is_some() {
        return Err("Use only the structured mention recipients.".into());
    }
    let mut mentions = draft.mentions.take().ok_or("Missing mentions.")?;
    mentions.targets.sort();
    mentions.targets.dedup();
    let channel = channels.iter_mut().find(|c| c.id == draft.id).ok_or("Unknown channel.")?;
    let text = draft.text.trim();
    if let Some(m) = channel.messages.iter().find(|m| m.operation_id.as_deref() == Some(operation)) {
        if m.text != text || m.parent_id != draft.parent_id || m.mentions.as_ref() != Some(&mentions) {
            return Err("This operation already belongs to a different request.".into());
        }
        return Ok((channel.clone(), None));
    }
    if mentions.targets.is_empty() {
        return Err("Choose at least one eligible channel member.".into());
    }
    let mut active: Vec<String> = channel.participants.iter().filter(|id| eligible(store, id)).cloned().collect();
    active.sort();
    active.dedup();
    if mentions.targets.iter().any(|id| !active.contains(id))
        || (mentions.channel && (mentions.targets != active || !text.contains("@channel")))
    {
        return Err(
            "Channel membership changed or a selected member is unavailable. Refresh and select mentions again.".into(),
        );
    }
    if !mentions.channel {
        // The structured selection grants authority, but each selected recipient must also be
        // represented in the actual visible message. A renamed member requires reselection.
        for target in &mentions.targets {
            let p = store.projects.iter().find(|p| p.id == *target).ok_or("Unknown member.")?;
            let token = format!("@{}", p.name);
            if !text.match_indices(&token).any(|(start, found)| {
                let end = start + found.len();
                (start == 0 || text[..start].chars().next_back().is_some_and(char::is_whitespace))
                    && (end == text.len()
                        || text[end..].chars().next().is_some_and(|c| c.is_whitespace() || ",.;:!?)".contains(c)))
            }) {
                return Err(
                    "Every selected member must have a visible mention in the message. Select the mention again."
                        .into(),
                );
            }
        }
    }
    if text.is_empty() || text.len() > 8192 {
        return Err("Write a message of 1–8192 bytes.".into());
    }
    if draft.parent_id.as_ref().is_some_and(|id| !channel.messages.iter().any(|m| m.id == *id && m.parent_id.is_none()))
    {
        return Err("Reply to an existing top-level message in this channel.".into());
    }
    // All target task IDs and pending receipts are saved in one channel update before any worker starts.
    let assignments = mentions
        .targets
        .iter()
        .map(|bot| ChannelAssignment {
            bot: bot.clone(),
            task: new_session_id(),
            delivery: "pending".into(),
            status: None,
            outcome: None,
        })
        .collect();
    let id = new_session_id();
    channel.messages.push(ChannelMessage {
        id: id.clone(),
        author: "person".into(),
        target: None,
        text: text.into(),
        t: now(),
        delivery: None,
        task_id: None,
        parent_id: draft.parent_id,
        operation_id: Some(operation.into()),
        task_status: None,
        mentions: Some(mentions),
        assignments,
    });
    Ok((channel.clone(), Some(id)))
}

fn origin(channel: &Channel, message: &ChannelMessage) -> Option<ChannelOrigin> {
    message.operation_id.as_ref()?;
    Some(ChannelOrigin {
        channel: channel.id.clone(), root_message: message.parent_id.clone().unwrap_or_else(|| message.id.clone()),
        request_message: message.id.clone(), bot: message.target.clone()?, task: message.task_id.clone()?,
        submitted_text: format!("Channel task: your first final response will be posted in the originating channel thread. Do not include private memory or unrelated information.\n\n{}", message.text),
        response_required: None,
    })
}

fn assignment_origin(channel: &Channel, m: &ChannelMessage, a: &ChannelAssignment) -> Option<ChannelOrigin> {
    let required = m.mentions.as_ref()?.required;
    let policy = if required {
        "The sender requires a response. Answer their message directly; if you cannot, explain why."
    } else {
        "A response is optional. If you have no useful contribution or are not being asked to act, return exactly NO_CHANNEL_REPLY and take no unrelated action."
    };
    Some(ChannelOrigin {
        channel: channel.id.clone(), root_message: m.parent_id.clone().unwrap_or_else(|| m.id.clone()),
        request_message: m.id.clone(), bot: a.bot.clone(), task: a.task.clone(), response_required: Some(required),
        submitted_text: format!("Channel mention: {policy} Any first final response other than NO_CHANNEL_REPLY is posted in the originating thread. Do not include private memory or unrelated information.\n\n{}", m.text),
    })
}

fn origins(channel: &Channel, m: &ChannelMessage) -> Vec<ChannelOrigin> {
    if m.mentions.is_some() {
        m.assignments.iter().filter_map(|a| assignment_origin(channel, m, a)).collect()
    } else {
        origin(channel, m).into_iter().collect()
    }
}

/// Read only each typed, matching result. Non-publication outcomes are persisted as status on the
/// request, not as invented bot-authored messages.
fn reconcile(channel: &mut Channel) -> bool {
    let links: Vec<_> = channel.messages.iter().flat_map(|m| origins(channel, m)).collect();
    let mut changed = false;
    for linked in links {
        let Some(task) = Session::find_exact(&Session::root(), &linked.task) else { continue };
        let Ok(Some(report)) = thread::channel_report(&task) else { continue };
        if report.origin != linked || thread::channel_origin(&task).ok().flatten().as_ref() != Some(&linked) {
            continue;
        }
        if linked.response_required.is_some() {
            if let Some(a) = channel
                .messages
                .iter_mut()
                .find(|m| m.id == linked.request_message)
                .and_then(|m| m.assignments.iter_mut().find(|a| a.task == linked.task))
            {
                if a.outcome.as_deref() != Some(&report.state) || a.delivery != "submitted" {
                    a.outcome = Some(report.state.clone());
                    a.delivery = "submitted".into();
                    changed = true;
                }
            }
        }
        let id = format!("channel-result-{}", linked.task);
        if !report.publish || channel.messages.iter().any(|m| m.id == id) {
            continue;
        }
        channel.messages.push(ChannelMessage {
            id,
            author: linked.bot,
            target: None,
            text: report.text,
            t: report.t,
            delivery: None,
            task_id: Some(linked.task),
            parent_id: Some(linked.root_message),
            operation_id: None,
            task_status: Some(report.state),
            mentions: None,
            assignments: vec![],
        });
        changed = true;
    }
    changed
}

fn linked_status(linked: &ChannelOrigin) -> String {
    let Some(task) = Session::find_exact(&Session::root(), &linked.task) else {
        return "uncertain · task unavailable".into();
    };
    let Ok(meta) = task.load_meta() else { return "uncertain".into() };
    if meta.project.as_deref() != Some(linked.bot.as_str())
        || meta.thread_of.is_none()
        || thread::channel_origin(&task).ok().flatten().as_ref() != Some(linked)
    {
        return "uncertain · task link incomplete".into();
    }
    if thread::is_complete(&task, &meta) {
        return "completed".into();
    }
    match State::of(&task, &meta) {
        State::Starting => "uncertain · not started".into(),
        State::Done => match thread::channel_report(&task).ok().flatten() {
            Some(report) if !report.publish => report.state,
            Some(_) => "turn finished".into(),
            None => "turn finished · no channel result".into(),
        },
        state => state.as_str().into(),
    }
}

fn with_status(mut channel: Channel) -> Channel {
    reconcile(&mut channel);
    let links: Vec<_> = channel.messages.iter().map(|m| origins(&channel, m)).collect();
    for (m, links) in channel.messages.iter_mut().zip(links) {
        for linked in links {
            if let Some(a) = m.assignments.iter_mut().find(|a| a.task == linked.task) {
                a.status = Some(a.outcome.clone().unwrap_or_else(|| linked_status(&linked)));
            } else {
                m.task_status = Some(linked_status(&linked));
            }
        }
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
        let links = origins(&channel, message);
        if links.is_empty() {
            return Err("Missing task origins.".into());
        }
        // A reservation is never dispatched again. Each normal task runs independently in the pool;
        // its individual handoff state is durably written before moving to the next target.
        for linked in links {
            let result = self.start_channel_task(&linked, &channel.name);
            update(&path, |channels| {
                let c = channels.iter_mut().find(|c| c.id == channel.id).ok_or("Unknown channel.")?;
                let m = c.messages.iter_mut().find(|m| m.id == id).ok_or("Unknown request.")?;
                let outcome = if result.is_ok() { "submitted" } else { "uncertain" };
                if let Some(a) = m.assignments.iter_mut().find(|a| a.task == linked.task) {
                    a.delivery = outcome.into();
                } else {
                    m.delivery = Some(outcome.into());
                }
                Ok(())
            })
            .map_err(|e| format!("Dispatch may have occurred; refresh before taking action: {e}"))?;
        }
        read(&path)?.into_iter().find(|c| c.id == channel.id).map(with_status).ok_or("Unknown channel.".into())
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
            mentions: None,
        };
        update(&path, |channels| post(channels, &store, note)).unwrap();
        let invalid = ChannelPost {
            id: "room".into(),
            target: Some("outsider".into()),
            text: "No".into(),
            send_as_task: false,
            parent_id: None,
            operation_id: None,
            mentions: None,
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
            mentions: None,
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
