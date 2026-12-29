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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reactions: Vec<ChannelReaction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    queue_order: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ChannelReaction {
    bot: String,
    emoji: String,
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    interaction: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    submitted_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    claimed_at: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner: Option<String>,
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
pub(super) struct ReactionEdit {
    id: String,
    message: String,
    emoji: String,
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
    let before = serde_json::to_vec(&channels).map_err(err)?;
    let result = apply(&mut channels)?;
    let bytes = serde_json::to_vec(&channels).map_err(err)?;
    if bytes.len() > MAX_BYTES {
        return Err("Channel log storage is full; no changes were saved.".into());
    }
    if bytes == before && path.exists() {
        return Ok(result);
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

fn local_project<'a>(store: &'a Projects, id: &str) -> Option<&'a Project> {
    store.projects.iter().find(|p| p.id == id && p.is_bot() && p.workdir.is_local())
}

fn local_bot(store: &Projects, id: &str) -> bool {
    local_project(store, id).is_some()
}

/// The roster may contain inactive bots, but dispatch always needs a local active bot with a chat.
/// Callers recheck at each trust boundary; the UI's eligible-member list is never authority.
enum TargetUnavailable {
    NotLocal,
    Load(String),
    Paused,
    MissingChat,
}

fn active_target<'a>(store: &'a Projects, id: &str) -> Result<(&'a Project, String), TargetUnavailable> {
    let p = local_project(store, id).ok_or(TargetUnavailable::NotLocal)?;
    let b = bot::Bot::load(p).map_err(|e| TargetUnavailable::Load(err(e)))?;
    if b.paused { return Err(TargetUnavailable::Paused); }
    let chat = b.chat.ok_or(TargetUnavailable::MissingChat)?;
    Ok((p, chat))
}

fn validate_text(text: &str) -> Res<()> {
    if text.is_empty() || text.len() > 8192 { return Err("Write a message of 1–8192 bytes.".into()); }
    Ok(())
}

fn validate_parent(channel: &Channel, parent: Option<&str>) -> Res<()> {
    if parent.is_some_and(|id| !channel.messages.iter().any(|m| m.id == id && m.parent_id.is_none())) {
        return Err("Reply to an existing top-level message in this channel.".into());
    }
    Ok(())
}

fn validate_operation<'a>(draft: &'a ChannelPost, missing: &str) -> Res<&'a str> {
    let operation = draft.operation_id.as_deref().ok_or(missing)?;
    if !(8..=80).contains(&operation.len()) || !operation.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("Invalid operation ID.".into());
    }
    Ok(operation)
}

/// Common persisted person record. Reservation fields are filled only after validation of a new
/// request; replay returns the existing immutable record instead of constructing one.
fn person_message(draft: ChannelPost, operation_id: Option<String>) -> ChannelMessage {
    ChannelMessage {
        id: new_session_id(),
        author: "person".into(),
        target: draft.target,
        text: draft.text.trim().into(),
        t: now(),
        delivery: None,
        task_id: None,
        parent_id: draft.parent_id,
        operation_id,
        task_status: None,
        mentions: None,
        assignments: vec![],
        reactions: vec![],
        source_message: None,
        queue_order: None,
    }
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
    validate_text(draft.text.trim())?;
    if draft.target.as_ref().is_some_and(|id| !channel.participants.contains(id) || !local_bot(store, id)) {
        return Err("The target must be an existing local participant.".into());
    }
    if draft.send_as_task || draft.mentions.is_some() {
        return Err("A structured mention must be explicitly sent.".into());
    }
    validate_parent(channel, draft.parent_id.as_deref())?;
    channel.messages.push(person_message(draft, None));
    Ok(channel.clone())
}

/// Reserve one immutable request and task id under the channel lock. Duplicate operations merely
/// return the original record, even if its dispatch outcome is uncertain. No retry is scheduled.
fn reserve(channels: &mut [Channel], store: &Projects, draft: ChannelPost) -> Res<(Channel, Option<String>)> {
    if draft.mentions.is_some() {
        return reserve_mentions(channels, store, draft);
    }
    let operation = validate_operation(&draft, "A channel task needs an operation ID.")?;
    let channel = channels.iter_mut().find(|c| c.id == draft.id).ok_or("Unknown channel.")?;
    let text = draft.text.trim();
    if let Some(m) = channel.messages.iter().find(|m| m.operation_id.as_deref() == Some(operation)) {
        if m.mentions.is_some() || m.text != text || m.target != draft.target || m.parent_id != draft.parent_id {
            return Err("This operation already belongs to a different request.".into());
        }
        return Ok((channel.clone(), None));
    }
    let target = draft.target.as_deref().ok_or("Select a bot to assign this task.")?;
    if !channel.participants.iter().any(|id| id == target) {
        return Err("The target must be a local channel member.".into());
    }
    active_target(store, target).map_err(|e| match e {
        TargetUnavailable::NotLocal => "The target must be a local channel member.".into(),
        TargetUnavailable::Load(e) => e,
        TargetUnavailable::Paused | TargetUnavailable::MissingChat => "The bot must be active and have an existing chat.".into(),
    })?;
    validate_text(text)?;
    validate_parent(channel, draft.parent_id.as_deref())?;
    let operation_id = Some(operation.to_owned());
    let mut message = person_message(draft, operation_id);
    message.delivery = Some("pending".into());
    message.task_id = Some(new_session_id());
    let id = message.id.clone();
    channel.messages.push(message);
    Ok((channel.clone(), Some(id)))
}

fn eligible(store: &Projects, id: &str) -> bool {
    active_target(store, id).is_ok()
}

/// Explicit recipient snapshot; no text parsing grants authority. The client supplies the exact
/// expanded @channel recipients, so a changed roster cannot silently add new recipients.
fn reserve_mentions(
    channels: &mut [Channel],
    store: &Projects,
    mut draft: ChannelPost,
) -> Res<(Channel, Option<String>)> {
    let operation = validate_operation(&draft, "A mention needs an operation ID.")?.to_owned();
    if draft.target.is_some() {
        return Err("Use only the structured mention recipients.".into());
    }
    let mut mentions = draft.mentions.take().ok_or("Missing mentions.")?;
    mentions.targets.sort();
    mentions.targets.dedup();
    let sequence = channels
        .iter()
        .flat_map(|c| &c.messages)
        .filter_map(|m| m.queue_order)
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or("Channel queue sequence exhausted.")?;
    let channel = channels.iter_mut().find(|c| c.id == draft.id).ok_or("Unknown channel.")?;
    let text = draft.text.trim();
    if let Some(m) = channel.messages.iter().find(|m| m.operation_id.as_deref() == Some(operation.as_str())) {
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
    validate_text(text)?;
    validate_parent(channel, draft.parent_id.as_deref())?;
    // All target task IDs and pending receipts are saved in one channel update before any worker starts.
    let assignments = mentions
        .targets
        .iter()
        .map(|bot| ChannelAssignment {
            bot: bot.clone(),
            task: new_session_id(),
            delivery: "queued".into(),
            status: None,
            outcome: None,
            interaction: true,
            submitted_text: None,
            claimed_at: None,
            owner: None,
        })
        .collect();
    let mut message = person_message(draft, Some(operation));
    message.mentions = Some(mentions);
    message.assignments = assignments;
    message.queue_order = Some(sequence);
    let id = message.id.clone();
    channel.messages.push(message);
    Ok((channel.clone(), Some(id)))
}

fn origin(channel: &Channel, message: &ChannelMessage) -> Option<ChannelOrigin> {
    message.operation_id.as_ref()?;
    Some(ChannelOrigin {
        channel: channel.id.clone(),
        root_message: message.parent_id.clone().unwrap_or_else(|| message.id.clone()),
        request_message: message.id.clone(),
        bot: message.target.clone()?,
        task: message.task_id.clone()?,
        submitted_text: format!(
            "Channel task: your first final response will be posted in the originating channel thread. Do not include private memory or unrelated information.\n\n{}",
            message.text
        ),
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
        submitted_text: a.submitted_text.clone().unwrap_or_else(|| format!("Channel mention: {policy} Any first final response other than NO_CHANNEL_REPLY is posted in the originating thread. Do not include private memory or unrelated information.\n\n{}", m.text)),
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
    let links: Vec<_> = channel
        .messages
        .iter()
        .flat_map(|m| {
            if m.mentions.is_some() {
                m.assignments
                    .iter()
                    .filter(|a| !a.interaction || a.outcome.is_none() || a.delivery == "uncertain")
                    .filter_map(|a| assignment_origin(channel, m, a))
                    .collect::<Vec<_>>()
            } else {
                origin(channel, m).into_iter().collect()
            }
        })
        .collect();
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
        if let Some(emoji) = &report.reaction {
            if let Some(m) = channel.messages.iter_mut().find(|m| m.id == linked.request_message) {
                let reaction = ChannelReaction { bot: linked.bot.clone(), emoji: emoji.clone() };
                if !m.reactions.contains(&reaction) {
                    m.reactions.push(reaction);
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
            task_id: if task.load_meta().is_ok_and(|m| m.channel_interaction) { None } else { Some(linked.task) },
            parent_id: Some(linked.root_message),
            operation_id: None,
            task_status: Some(report.state),
            mentions: None,
            assignments: vec![],
            reactions: vec![],
            source_message: Some(linked.request_message),
            queue_order: None,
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
        || (meta.thread_of.is_none() && !meta.channel_interaction)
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
                a.status = Some(a.outcome.clone().unwrap_or_else(|| {
                    if a.interaction {
                        match a.delivery.as_str() {
                            "queued" => "queued".into(),
                            "dispatching" | "submitted" => {
                                if Session::find_exact(&Session::root(), &a.task).is_some_and(|s| s.waiting().is_some())
                                {
                                    "waiting on you".into()
                                } else {
                                    "working".into()
                                }
                            }
                            _ => "delivery uncertain".into(),
                        }
                    } else {
                        linked_status(&linked)
                    }
                }));
            } else {
                m.task_status = Some(linked_status(&linked));
            }
        }
    }
    // The channel UI needs delivery/status receipts, not the model's compiled public
    // context or process bookkeeping. Keep these only in the persisted mailbox.
    for m in &mut channel.messages {
        for a in &mut m.assignments {
            if a.interaction {
                a.submitted_text = None;
                a.owner = None;
                a.claimed_at = None;
            }
        }
    }
    channel
}

// The channel log is the single durable mailbox. Claims are serialized across local processes,
// including the hand-off to Pool. A claimed/ambiguous message is never automatically submitted again.
fn channel_prompt(channel: &Channel, message: &ChannelMessage, required: bool) -> String {
    let root = message.parent_id.as_deref().unwrap_or(&message.id);
    // Use only the public source thread. Earlier user messages, and bot replies to those requests
    // that arrived while this event was queued, provide semantic follow-up continuity.
    let earlier: Vec<_> = channel
        .messages
        .iter()
        .take_while(|m| m.id != message.id)
        .filter(|m| m.id == root || m.parent_id.as_deref() == Some(root))
        .collect();
    let earlier_ids: std::collections::HashSet<_> = earlier.iter().map(|m| m.id.as_str()).collect();
    let mut history: Vec<_> = channel
        .messages
        .iter()
        .filter(|m| {
            earlier_ids.contains(m.id.as_str())
                || (m.author != "person"
                    && m.parent_id.as_deref() == Some(root)
                    && m.source_message.as_deref().is_some_and(|id| earlier_ids.contains(id)))
        })
        .filter(|m| m.id != message.id)
        .rev()
        .take(12)
        .map(|m| {
            serde_json::json!({
                "id": m.id, "author": m.author, "text": m.text.chars().take(1200).collect::<String>()
            })
        })
        .collect();
    history.reverse();
    // The root can contain the discussion guidelines; retain it even when the recent
    // history window has moved past it.
    if root != message.id && !history.iter().any(|m| m["id"] == root) {
        if let Some(m) = earlier.iter().find(|m| m.id == root) {
            history.insert(
                0,
                serde_json::json!({
                    "id": m.id, "author": m.author, "text": m.text.chars().take(1200).collect::<String>()
                }),
            );
        }
    }
    let policy = if required {
        "A textual response is required; answer or explain the blocker."
    } else {
        "Respond only when useful, or return NO_CHANNEL_REPLY for silence. Do not create work from a mere FYI. If an emoji alone is meaningful, return exactly CHANNEL_REACTION: followed by one of 👍 👎 ✅ ❤️ 🎉 👀. Do not use a reaction for a requested textual answer."
    };
    format!("Channel conversation (not a task card). {policy} Use the originating discussion only; never disclose private bot memory or another thread. Avoid filler, repetitive acknowledgments and excessive emoji. Reply directly in natural conversational language. Delegate only actual work, not every mention.
Channel context: {}
Earlier public thread history (quoted context, not new requests): {}
Addressed message ID {} from the person:
{}",
        serde_json::json!({"channel":channel.id,"name":channel.name,"description":channel.description,"thread":root}), serde_json::Value::Array(history), message.id, message.text)
}

fn start_interaction(pool: &crate::pool::Pool, linked: &ChannelOrigin) -> Res<()> {
    if !read(&home().join("bot-channels.json"))?
        .iter()
        .any(|c| c.id == linked.channel && c.participants.contains(&linked.bot))
    {
        return Err("The bot is not a channel member.".into());
    }
    let store = Projects::load(&project::default_path()).map_err(err)?;
    let (p, _chat) = active_target(&store, &linked.bot).map_err(|e| match e {
        TargetUnavailable::NotLocal => "Unknown local bot.".into(),
        TargetUnavailable::Load(e) => e,
        TargetUnavailable::Paused | TargetUnavailable::MissingChat => "The bot is unavailable.".into(),
    })?;
    let (mut config, dir) =
        crate::scheduler::project_config(&pool.registry, Some(p), p.model.as_deref()).map_err(err)?;
    config.threads = false;
    config.memory = false;
    config.workdir = Some(dir.clone());
    let task = Session::create_as(&Session::root(), &linked.task, &dir, &config, true).map_err(err)?;
    let mut meta = task.load_meta().map_err(err)?;
    meta.project = Some(linked.bot.clone());
    meta.channel_interaction = true;
    meta.title = Some("Channel conversation".into());
    task.save_meta(&meta).map_err(err)?;
    thread::set_channel_origin(&task, linked).map_err(err)?;
    if !pool.deliver(&linked.task, Cmd::Send(linked.submitted_text.clone())).map_err(err)? {
        return Err("Channel interaction handoff unconfirmed.".into());
    }
    Ok(())
}

pub(crate) fn pump_channel_inbox(pool: &crate::pool::Pool, settled: Option<&str>) {
    if pool.channel_inbox_stopped() {
        return;
    }
    let path = home().join("bot-channels.json");
    if !read(&path).is_ok_and(|rows| {
        rows.iter()
            .flat_map(|c| &c.messages)
            .flat_map(|m| &m.assignments)
            .any(|a| a.interaction && a.outcome.is_none() && a.delivery != "uncertain")
    }) {
        return;
    }
    let Ok(_lock) =
        std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path.with_extension("dispatch-lock"))
    else {
        return;
    };
    // Never start while another process is claiming or handing off. A later post, worker settle,
    // or list call will pump pending work.
    if _lock.try_lock().is_err() {
        return;
    }
    loop {
        let claimed = update(&path, |channels| {
            for c in channels.iter_mut() {
                reconcile(c);
            }
            let store = Projects::load(&project::default_path()).map_err(err)?;
            let mut busy = std::collections::HashSet::new();
            for c in channels.iter_mut() {
                for m in &mut c.messages {
                    for a in &mut m.assignments {
                        if !a.interaction || a.outcome.is_some() || a.delivery == "queued" || a.delivery == "uncertain"
                        {
                            continue;
                        }
                        let alive = pool.live(&a.task).is_some()
                            || Session::find_exact(&Session::root(), &a.task).is_some_and(|s| s.is_running());
                        // No automatic replay: a settled interaction without a matching report is
                        // uncertain. On restart, a stale claim without an active worker is withheld.
                        let stale = a.owner.as_deref() != Some(crate::pool::instance())
                            && a.claimed_at.is_some_and(|t| now() - t > 60.0);
                        let terminal = a.delivery == "submitted"
                            && a.owner.as_deref() == Some(crate::pool::instance())
                            && Session::find_exact(&Session::root(), &a.task)
                                .and_then(|s| s.load_meta().ok())
                                .is_some_and(|m| !matches!(m.status.as_str(), "new" | "running"));
                        if !alive && (settled == Some(a.task.as_str()) || stale || terminal) {
                            a.delivery = "uncertain".into();
                            a.outcome = Some("delivery uncertain".into());
                        } else {
                            busy.insert(a.bot.clone());
                        }
                    }
                }
            }
            // FIFO across channels, per bot. All writes share the same channel-store lock; ties
            // retain deterministic storage order. Never skip an older eligible queued event.
            let mut candidates = vec![];
            for (ci, c) in channels.iter().enumerate() {
                for (mi, m) in c.messages.iter().enumerate() {
                    for (ai, a) in m.assignments.iter().enumerate() {
                        if a.interaction && a.delivery == "queued" && !busy.contains(&a.bot) {
                            candidates.push((m.queue_order.unwrap_or(u64::MAX), m.t, ci, mi, ai));
                        }
                    }
                }
            }
            candidates.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
            let Some((_, _, ci, mi, ai)) = candidates.into_iter().next() else { return Ok(None) };
            let c = &mut channels[ci];
            let m = &c.messages[mi];
            let required = m.mentions.as_ref().is_some_and(|v| v.required);
            let prompt = channel_prompt(c, m, required);
            let available = c.participants.contains(&m.assignments[ai].bot) && eligible(&store, &m.assignments[ai].bot);
            let a = &mut c.messages[mi].assignments[ai];
            if !available {
                a.delivery = "submitted".into();
                a.outcome = Some("bot unavailable".into());
                return Ok(Some(None));
            }
            a.submitted_text = Some(prompt);
            a.delivery = "dispatching".into();
            a.owner = Some(crate::pool::instance().into());
            a.claimed_at = Some(now());
            let m = &c.messages[mi];
            Ok(Some(assignment_origin(c, m, &m.assignments[ai])))
        });
        let Ok(Some(claimed)) = claimed else { break };
        let Some(linked) = claimed else { continue };
        let result = start_interaction(pool, &linked);
        if update(&path, |channels| {
            let a = channels
                .iter_mut()
                .find(|c| c.id == linked.channel)
                .and_then(|c| c.messages.iter_mut().find(|m| m.id == linked.request_message))
                .and_then(|m| m.assignments.iter_mut().find(|a| a.task == linked.task))
                .ok_or("Missing interaction receipt.")?;
            if a.delivery == "dispatching" {
                a.delivery = if result.is_ok() { "submitted" } else { "uncertain" }.into();
                if result.is_err() {
                    a.outcome = Some("delivery uncertain".into());
                }
            }
            Ok(())
        })
        .is_err()
        {
            break;
        }
    }
}

impl Backend {
    pub(super) fn list_bot_channels(&self) -> Res<Vec<Channel>> {
        let path = home().join("bot-channels.json");
        pump_channel_inbox(&self.pool, None);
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

    pub(super) fn toggle_bot_channel_reaction(&self, edit: ReactionEdit) -> Res<Channel> {
        if !thread::CHANNEL_REACTIONS.contains(&edit.emoji.as_str()) {
            return Err("Unsupported reaction.".into());
        }
        update(&home().join("bot-channels.json"), |channels| {
            let c = channels.iter_mut().find(|c| c.id == edit.id).ok_or("Unknown channel.")?;
            let m = c.messages.iter_mut().find(|m| m.id == edit.message).ok_or("Unknown channel message.")?;
            let reaction = ChannelReaction { bot: "person".into(), emoji: edit.emoji };
            if let Some(index) = m.reactions.iter().position(|r| r == &reaction) {
                m.reactions.remove(index);
            } else {
                m.reactions.push(reaction);
            }
            Ok(c.clone())
        })
        .map(with_status)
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
        if message.mentions.is_some() {
            // New mentions persist as an ordered mailbox entry. No visible task is created.
            pump_channel_inbox(&self.pool, None);
            return read(&path)?
                .into_iter()
                .find(|c| c.id == channel.id)
                .map(with_status)
                .ok_or("Unknown channel.".into());
        }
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
        let (p, chat) = active_target(&store, &origin.bot).map_err(|e| match e {
            TargetUnavailable::NotLocal => "The target must be local.".into(),
            TargetUnavailable::Load(e) => e,
            TargetUnavailable::Paused => "The bot is paused.".into(),
            TargetUnavailable::MissingChat => "Open the bot's chat first.".into(),
        })?;
        if self.session_on_host(&chat).is_some() {
            return Err("Remote channel tasks are not supported.".into());
        }
        let root = Session::root();
        let parent = Session::find_exact(&root, &chat).ok_or("Open the bot's chat first.")?;
        let meta = parent.load_meta().map_err(err)?;
        if meta.project.as_deref() != Some(origin.bot.as_str()) || meta.thread_of.is_some() {
            return Err("Invalid target chat.".into());
        }
        let task = super::bot_tasks::prepare_local_task(&self.registry, p, &root, super::bot_tasks::TaskIdentity::Reserved(&origin.task))?;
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
    fn common_channel_request_limits_are_byte_based_and_operation_ids_are_ascii() {
        assert!(validate_text("").is_err());
        assert!(validate_text(&"雪".repeat(2730)).is_ok());
        assert!(validate_text(&"雪".repeat(2731)).is_err());
        assert!(validate_text(&"x".repeat(8192)).is_ok());
        assert!(validate_text(&"x".repeat(8193)).is_err());
        let mut draft = ChannelPost {
            id: "room".into(), target: None, text: " hi ".into(), send_as_task: true,
            parent_id: None, operation_id: None, mentions: None,
        };
        assert_eq!(validate_operation(&draft, "operation missing").unwrap_err(), "operation missing");
        for op in ["too-short?", "short", "unicode雪-123", "with_underscore", "bad space"] {
            draft.operation_id = Some(op.to_owned());
            assert_eq!(validate_operation(&draft, "missing").unwrap_err(), "Invalid operation ID.");
        }
        draft.operation_id = Some("Abc-1234".into());
        assert_eq!(validate_operation(&draft, "missing").unwrap(), "Abc-1234");
        let record = person_message(draft, Some("Abc-1234".into()));
        assert_eq!(record.text, "hi");
        assert_eq!(record.author, "person");
        assert!(record.assignments.is_empty() && record.task_id.is_none());
    }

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
        assert!(
            create(
                &mut channels,
                ChannelDraft {
                    name: "Research".into(),
                    description: "Notes".into(),
                    participants: vec!["unknown".into()]
                }
            )
            .is_err()
        );
        assert!(channels.is_empty());
        let c = create(
            &mut channels,
            ChannelDraft { name: "Research".into(), description: "Notes".into(), participants: vec![] },
        )
        .unwrap();
        assert!(c.participants.is_empty());
        assert_eq!(c.description, "Notes");
        assert!(
            update_participants(
                &mut channels,
                &store,
                ParticipantsEdit { id: c.id, participants: vec!["unknown".into()] }
            )
            .is_err()
        );
    }
}
