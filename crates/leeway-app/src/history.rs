//! Turn a session's transcript into the entries the chat view shows when a session is resumed.

use leeway_core::agent::COMPACTED_NOTE;
use leeway_core::item::{Item, Part};
use leeway_core::thread;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One entry of the chat view. The window decides which to show from its detail level (Normal, Thinking, Verbose):
/// `thinking` shows from Thinking on, `status` and notes marked `verbose` only in Verbose.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Entry {
    User { text: String },
    /// A message from the session that started this thread (see [`leeway_core::thread`]).
    FromParent { text: String },
    /// A report from one of the session's threads: its id, state and title, and what it said.
    Report { thread: String, state: String, title: String, text: String },
    Assistant { text: String },
    /// The model's readable reasoning (thinking text, or a summary of it), where the provider gave one.
    Thinking { text: String },
    Tool { name: String, args: Value, output: Option<String> },
    Note { text: String, verbose: bool },
    /// The status line written after a model turn (turn, context, cost).
    Status { text: String },
    /// Files that became artifacts here (see [`leeway_core::artifact`]), by id: the chat shows them as chips.
    Artifacts { ids: Vec<String> },
}

/// The ids of the artifacts a note or an `artifact_save` result names (see [`leeway_core::artifact::Entry::line`]).
pub fn artifact_ids(text: &str) -> Vec<String> {
    let id_of = |s: &str| {
        let id = s.split_whitespace().next().unwrap_or("");
        (id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_string())
    };
    if let Some(rest) = text.strip_prefix(leeway_core::artifact::KEPT_NOTE) {
        return rest.lines().filter_map(|l| l.strip_prefix("- ")).filter_map(id_of).collect();
    }
    // "Already an artifact" (a rename, or a file kept twice) shows no chip: one is there from when it was kept.
    text.strip_prefix("Saved artifact ").and_then(id_of).into_iter().collect()
}

/// Notes the harness writes for the model's eyes, shown only in the Verbose view. A compaction stays visible,
/// because it changes what the agent remembers.
pub fn verbose_note(text: &str) -> bool {
    text.starts_with("[harness]") && !text.starts_with(COMPACTED_NOTE)
}

/// The readable text of a reasoning item, for the providers that keep one: Anthropic and Vertex thinking blocks,
/// OpenAI reasoning summaries, and Bedrock reasoning text. Encrypted or redacted reasoning has none.
pub fn reasoning_text(data: &Value) -> Option<String> {
    let text = if let Some(t) = data.get("thinking").and_then(Value::as_str) {
        t.to_string()
    } else if let Some(parts) = data.get("summary").and_then(Value::as_array) {
        parts.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n\n")
    } else {
        data.pointer("/reasoningContent/reasoningText/text").and_then(Value::as_str)?.to_string()
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// The prefix of a status-line note (see `leeway_core::meter::Meter::status_line`).
const STATUS_PREFIX: &str = "[harness] turn ";

/// The first message carries the session's `<context>` block before the task; the chat shows only the task.
fn strip_context(text: &str) -> &str {
    if text.starts_with("<context>") {
        if let Some(i) = text.find("</context>") {
            return text[i + "</context>".len()..].trim_start();
        }
    }
    text
}

/// A message as the person sees it: theirs, or the parent session's in a thread.
fn user_entry(text: String) -> Entry {
    match text.strip_prefix(thread::FROM_PARENT) {
        Some(rest) => Entry::FromParent { text: rest.trim_start().to_string() },
        None => Entry::User { text },
    }
}

/// The reports in a message of `[thread report]` blocks.
pub fn reports(text: &str) -> Vec<Entry> {
    thread::parse_reports(text)
        .into_iter()
        .map(|(thread, state, title, text)| Entry::Report { thread, state, title, text: text.trim().to_string() })
        .collect()
}

/// The entries to show for `items`, and the last status line in them.
pub fn entries(items: &[Item]) -> (Vec<Entry>, Option<String>) {
    let mut out: Vec<Entry> = Vec::new();
    let mut calls: Vec<(String, usize)> = Vec::new();
    let mut status = None;
    for it in items {
        match it {
            Item::User { .. } if !it.is_message() => {
                out.push(Entry::Note { text: it.text(), verbose: true });
            }
            Item::User { content } => {
                let mut text = String::new();
                let mut images = 0;
                for p in content {
                    match p {
                        Part::Text { text: t } => {
                            if !text.is_empty() {
                                text.push('\n');
                            }
                            text.push_str(strip_context(t));
                        }
                        Part::Image { .. } => images += 1,
                    }
                }
                if images > 0 {
                    text.push_str(&format!("\n[{images} image(s) attached]"));
                }
                out.push(user_entry(text));
                if let Some(Entry::User { text }) = out.last() {
                    if text.starts_with(thread::REPORT_HEAD) {
                        let text = text.clone();
                        out.pop();
                        out.extend(reports(&text));
                    }
                }
            }
            Item::Assistant { text } => out.push(Entry::Assistant { text: text.clone() }),
            Item::ToolCall { call_id, name, arguments } => {
                let args = serde_json::from_str(arguments).unwrap_or_else(|_| Value::String(arguments.clone()));
                calls.push((call_id.clone(), out.len()));
                out.push(Entry::Tool { name: name.clone(), args, output: None });
            }
            Item::ToolResult { call_id, output } => {
                if let Some(&(_, idx)) = calls.iter().rev().find(|(c, _)| c == call_id) {
                    if let Some(Entry::Tool { output: o, .. }) = out.get_mut(idx) {
                        // The line naming the full output file is for the model; the person sees the output.
                        *o = Some(leeway_core::util::strip_output_header(output).to_string());
                    }
                    if let Some(Entry::Tool { name, output: Some(o), .. }) = out.get(idx) {
                        if name == leeway_core::artifact::SAVE {
                            let ids = artifact_ids(o);
                            if !ids.is_empty() {
                                out.push(Entry::Artifacts { ids });
                            }
                        }
                    }
                }
            }
            Item::Note { text } => {
                if text.starts_with(STATUS_PREFIX) {
                    status = Some(text.clone());
                    out.push(Entry::Status { text: text.clone() });
                } else {
                    out.push(Entry::Note { text: text.clone(), verbose: verbose_note(text) });
                    let ids = artifact_ids(text);
                    if !ids.is_empty() {
                        out.push(Entry::Artifacts { ids });
                    }
                }
            }
            Item::Reasoning { data, .. } => {
                if let Some(text) = reasoning_text(data) {
                    out.push(Entry::Thinking { text });
                }
            }
        }
    }
    (out, status)
}

/// Where to cut `items` to fork the conversation at a reply: just after the turn that ends with the reply whose
/// [`leeway_core::hooks::reply_key`] is `key`, before the next message. `turn` (0 for the first message's turn) picks
/// between replies with the same text; a reply no longer in the transcript (compaction folded it into a summary)
/// gives None.
pub fn fork_point(items: &[Item], turn: usize, key: &str) -> Option<usize> {
    let mut seen_users = 0usize;
    let mut hits: Vec<(usize, usize)> = vec![]; // (item index, turn)
    for (i, it) in items.iter().enumerate() {
        match it {
            Item::User { .. } if it.is_message() => seen_users += 1,
            Item::Assistant { text } if leeway_core::hooks::reply_key(text) == key => {
                hits.push((i, seen_users.saturating_sub(1)));
            }
            _ => {}
        }
    }
    let (at, _) = hits.iter().rev().find(|(_, t)| *t == turn).or_else(|| hits.last()).copied()?;
    Some(items[at + 1..].iter().position(|i| i.is_message()).map_or(items.len(), |p| at + 1 + p))
}

/// Where to cut `items` to fork the conversation just before the person's message number `message` (from 0): the
/// index of that message's item. `text` is the message as the window shows it; the message at that number is used when
/// its text matches, else the last message whose text does (compaction folds earlier messages away, which moves the
/// numbers), else the message at that number when nothing was folded away (a `/skill` message is kept expanded, so its
/// text differs). None when the message isn't there.
pub fn message_point(items: &[Item], message: usize, text: &str) -> Option<usize> {
    let want = shown_text(text);
    let users: Vec<(usize, String)> = items
        .iter()
        .enumerate()
        .filter(|(_, i)| i.is_message())
        .map(|(i, it)| (i, shown_text(&leeway_core::session::message_text(it))))
        .collect();
    if let Some((i, _)) = users.get(message).filter(|(_, t)| *t == want) {
        return Some(*i);
    }
    if let Some((i, _)) = users.iter().rev().find(|(_, t)| *t == want) {
        return Some(*i);
    }
    let folded = items.iter().any(|i| match i {
        Item::Note { text } => text.starts_with(COMPACTED_NOTE),
        Item::User { .. } => i.text().starts_with(leeway_core::compaction::SUMMARY_HEADER),
        _ => false,
    });
    (!folded).then(|| users.get(message).map(|(i, _)| *i)).flatten()
}

/// A message's text for comparing: trimmed, without the line the chat adds for attached images.
fn shown_text(text: &str) -> String {
    let t = text.trim();
    let t = match t.rsplit_once('\n') {
        Some((head, last)) if last.starts_with('[') && last.ends_with(" image(s) attached]") => head.trim_end(),
        _ => t,
    };
    t.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_artifacts_show_after_their_note_and_saves() {
        use leeway_core::artifact::{IMAGES_NOTE, KEPT_NOTE, SAVE};
        let kept = format!("{KEPT_NOTE} the person can see (rename one with artifact_save and a title):\n- 0123456789ab [image] shot.png (2 KB, 2x3)\n- not-an-id x");
        assert_eq!(artifact_ids(&kept), vec!["0123456789ab"]);
        assert_eq!(artifact_ids("Saved artifact abcdef012345 [video] demo (1 MB)"), vec!["abcdef012345"]);
        assert!(artifact_ids("Already an artifact abcdef012345 [video] demo (1 MB)").is_empty());
        assert!(artifact_ids("Saved artifact nope").is_empty());
        let items = vec![
            Item::user_text("Take a screenshot"),
            Item::ToolCall { call_id: "c1".into(), name: SAVE.into(), arguments: r#"{"path":"a.png"}"#.into() },
            Item::ToolResult { call_id: "c1".into(), output: "[full output: /s/x, 9 bytes]\nSaved artifact abcdef012345 [image] a.png (2 KB)".into() },
            Item::note(&kept),
            Item::user_text(format!("{IMAGES_NOTE}:")),
            Item::Assistant { text: "Done.".into() },
        ];
        let (e, _) = entries(&items);
        let kinds: Vec<&str> = e
            .iter()
            .map(|x| match x {
                Entry::User { .. } => "user",
                Entry::Tool { .. } => "tool",
                Entry::Artifacts { .. } => "artifacts",
                Entry::Note { verbose: true, .. } => "verbose note",
                Entry::Note { .. } => "note",
                Entry::Assistant { .. } => "assistant",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["user", "tool", "artifacts", "verbose note", "artifacts", "verbose note", "assistant"]);
        // The images shown to the model are not a message of the person's: the reply after them ends turn 0.
        let key = leeway_core::hooks::reply_key("Done.");
        assert_eq!(fork_point(&items, 0, &key), Some(items.len()));
    }

    #[test]
    fn transcript_becomes_chat_entries() {
        let items = vec![
            Item::user_text("<context>\n<environment>x</environment>\n</context>\n\nFix the build"),
            Item::Assistant { text: "Looking.".into() },
            Item::ToolCall { call_id: "c1".into(), name: "bash".into(), arguments: r#"{"command":"ls"}"#.into() },
            Item::ToolResult { call_id: "c1".into(), output: "[full output: /s/log/outputs/t001_c1.txt, 11 bytes]\nCargo.toml".into() },
            Item::note("[harness] turn 1 | context 10 tokens"),
            Item::note("[harness] loaded your edited transcript.json"),
            Item::note(format!("{COMPACTED_NOTE} into a summary (9 -> 3 items).")),
        ];
        let (e, status) = entries(&items);
        assert_eq!(e[0], Entry::User { text: "Fix the build".into() });
        assert_eq!(
            e[2],
            Entry::Tool { name: "bash".into(), args: serde_json::json!({"command": "ls"}), output: Some("Cargo.toml".into()) }
        );
        assert_eq!(e[3], Entry::Status { text: "[harness] turn 1 | context 10 tokens".into() });
        assert!(matches!(&e[4], Entry::Note { verbose: true, .. }));
        assert!(matches!(&e[5], Entry::Note { verbose: false, .. }));
        assert_eq!(e.len(), 6);
        assert_eq!(status.as_deref(), Some("[harness] turn 1 | context 10 tokens"));
    }

    #[test]
    fn message_points_follow_the_message() {
        let items = vec![
            Item::user_text("<context>\n<environment>x</environment>\n</context>\n\nSame"),
            Item::Assistant { text: "A.".into() },
            Item::user_text("Other"),
            Item::Assistant { text: "B.".into() },
            Item::user_text("Same"),
            Item::Assistant { text: "C.".into() },
        ];
        assert_eq!(message_point(&items, 0, "Same"), Some(0));
        assert_eq!(message_point(&items, 2, " Same\n"), Some(4));
        assert_eq!(message_point(&items, 1, "Other"), Some(2));
        // The number moved (folded messages): the last with that text.
        assert_eq!(message_point(&items, 5, "Other"), Some(2));
        // Text that differs (an expanded /skill message): the number, when nothing was folded away.
        assert_eq!(message_point(&items, 1, "/review"), Some(2));
        let mut folded = items.clone();
        folded.insert(1, Item::user_text(format!("{}\n\nEarlier work.", leeway_core::compaction::SUMMARY_HEADER)));
        assert_eq!(message_point(&folded, 2, "/review"), None);
        assert_eq!(message_point(&items, 9, "Gone"), None);
    }

    #[test]
    fn fork_points_follow_the_reply() {
        use leeway_core::hooks::reply_key;
        let items = vec![
            Item::user_text("one"),
            Item::Assistant { text: "Same.".into() },
            Item::note("[harness] turn 1"),
            Item::user_text("two"),
            Item::Assistant { text: "Looking.".into() },
            Item::ToolCall { call_id: "c".into(), name: "bash".into(), arguments: "{}".into() },
            Item::ToolResult { call_id: "c".into(), output: "x".into() },
            Item::Assistant { text: "Same.".into() },
            Item::user_text("three"),
            Item::Assistant { text: "Last.".into() },
        ];
        // the turn picks between equal replies; the cut is just before the next message
        assert_eq!(fork_point(&items, 0, &reply_key("Same.")), Some(3));
        assert_eq!(fork_point(&items, 1, &reply_key("Same.")), Some(8));
        // a turn number that no longer fits (after compaction) falls back to the latest such reply
        assert_eq!(fork_point(&items, 7, &reply_key("Same.")), Some(8));
        assert_eq!(fork_point(&items, 2, &reply_key("Last.")), Some(10));
        assert_eq!(fork_point(&items, 0, &reply_key("Gone.")), None);
    }

    #[test]
    fn readable_reasoning_becomes_thinking() {
        use serde_json::json;
        let r = |provider: &str, data: Value| Item::Reasoning { provider: provider.into(), data };
        let items = vec![
            r("anthropic", json!({"type": "thinking", "thinking": " Check the lockfile. ", "signature": "s"})),
            r("anthropic", json!({"type": "redacted_thinking", "data": "xyz"})),
            r("openai", json!({"type": "reasoning", "summary": [{"type": "summary_text", "text": "First"}, {"text": "Second"}]})),
            r("openai", json!({"type": "reasoning", "summary": [], "encrypted_content": "e"})),
            r("bedrock", json!({"reasoningContent": {"reasoningText": {"text": "hmm", "signature": "sig"}}})),
        ];
        let (e, _) = entries(&items);
        assert_eq!(
            e,
            vec![
                Entry::Thinking { text: "Check the lockfile.".into() },
                Entry::Thinking { text: "First\n\nSecond".into() },
                Entry::Thinking { text: "hmm".into() },
            ]
        );
    }
}
