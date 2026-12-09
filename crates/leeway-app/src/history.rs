//! Turn a session's transcript into the entries the chat view shows when a session is resumed.

use leeway_core::agent::COMPACTED_NOTE;
use leeway_core::item::{Item, Part};
use serde::Serialize;
use serde_json::Value;

/// One entry of the chat view. The window decides which to show from its detail level (Normal, Thinking, Verbose):
/// `thinking` shows from Thinking on, `status` and notes marked `verbose` only in Verbose.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Entry {
    User { text: String },
    Assistant { text: String },
    /// The model's readable reasoning (thinking text, or a summary of it), where the provider gave one.
    Thinking { text: String },
    Tool { name: String, args: Value, output: Option<String> },
    Note { text: String, verbose: bool },
    /// The status line written after a model turn (turn, context, cost).
    Status { text: String },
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
                    out.push(Entry::Status { text: text.clone() });
                } else {
                    out.push(Entry::Note { text: text.clone(), verbose: verbose_note(text) });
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
