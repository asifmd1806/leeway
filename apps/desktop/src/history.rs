//! Turn a session's transcript into the entries the chat view shows when a session is resumed.

use leeway_core::item::{Item, Part};
use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Entry {
    User { text: String },
    Assistant { text: String },
    Tool { name: String, args: Value, output: Option<String> },
    Note { text: String },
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

/// The entries to show for `items`, and the last status line in them.
pub fn entries(items: &[Item]) -> (Vec<Entry>, Option<String>) {
    let mut out: Vec<Entry> = Vec::new();
    let mut calls: Vec<(String, usize)> = Vec::new();
    let mut status = None;
    for it in items {
        match it {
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
                out.push(Entry::User { text });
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
                        *o = Some(output.clone());
                    }
                }
            }
            Item::Note { text } => {
                if text.starts_with(STATUS_PREFIX) {
                    status = Some(text.clone());
                } else {
                    out.push(Entry::Note { text: text.clone() });
                }
            }
            Item::Reasoning { .. } => {}
        }
    }
    (out, status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_becomes_chat_entries() {
        let items = vec![
            Item::user_text("<context>\n<environment>x</environment>\n</context>\n\nFix the build"),
            Item::Assistant { text: "Looking.".into() },
            Item::ToolCall { call_id: "c1".into(), name: "bash".into(), arguments: r#"{"command":"ls"}"#.into() },
            Item::ToolResult { call_id: "c1".into(), output: "Cargo.toml".into() },
            Item::note("[harness] turn 1 | context 10 tokens"),
            Item::note("[harness] loaded your edited transcript.json"),
        ];
        let (e, status) = entries(&items);
        assert_eq!(e[0], Entry::User { text: "Fix the build".into() });
        assert_eq!(
            e[2],
            Entry::Tool { name: "bash".into(), args: serde_json::json!({"command": "ls"}), output: Some("Cargo.toml".into()) }
        );
        assert_eq!(e.len(), 4);
        assert_eq!(status.as_deref(), Some("[harness] turn 1 | context 10 tokens"));
    }
}
