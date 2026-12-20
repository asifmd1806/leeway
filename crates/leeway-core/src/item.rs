//! The transcript: a provider-neutral list of items, stored as `transcript.json` in the session directory.
//!
//! The model may edit that file between calls. Each provider converts these items to its own wire format, so a
//! session can switch providers and the model edits one simple format whatever API it runs on.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One entry of the conversation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Item {
    /// The person's message (or the task statement), with optional images.
    User { content: Vec<Part> },
    /// Text the model wrote.
    Assistant { text: String },
    /// A tool call the model made. `arguments` is a JSON object encoded as a string, as the APIs send it.
    ToolCall { call_id: String, name: String, arguments: String },
    /// The result of a tool call.
    ToolResult { call_id: String, output: String },
    /// A note from the harness to the model (the status line, an interruption, a rejected edit...).
    Note { text: String },
    /// Opaque reasoning state that only the provider that produced it can read back (e.g. encrypted reasoning or
    /// signed thinking blocks). Other providers skip it.
    Reasoning { provider: String, data: Value },
}

/// A piece of a user message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Part {
    Text {
        text: String,
    },
    /// An image: either a file `path` (read when the request is sent) or base64 `data` with its `mime` type.
    Image {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mime: Option<String>,
    },
}

impl Item {
    pub fn user_text(text: impl Into<String>) -> Item {
        Item::User { content: vec![Part::Text { text: text.into() }] }
    }

    pub fn note(text: impl Into<String>) -> Item {
        Item::Note { text: text.into() }
    }

    /// A message from the person (or one the harness sends in their place, such as threads' reports), not the
    /// images the harness adds for the model after `artifact_read` or a screenshot (see [`crate::artifact::IMAGES_NOTE`]).
    pub fn is_message(&self) -> bool {
        match self {
            Item::User { content } => {
                !matches!(content.first(), Some(Part::Text { text }) if text.starts_with(crate::artifact::IMAGES_NOTE) || text.starts_with(crate::artifact::IMAGES_NOTE_OLD))
            }
            _ => false,
        }
    }

    /// Text of the item, for display and size estimates.
    pub fn text(&self) -> String {
        match self {
            Item::User { content } => content
                .iter()
                .filter_map(|p| match p {
                    Part::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Item::Assistant { text } | Item::Note { text } => text.clone(),
            Item::ToolCall { arguments, .. } => arguments.clone(),
            Item::ToolResult { output, .. } => output.clone(),
            Item::Reasoning { .. } => String::new(),
        }
    }
}

/// Tool calls in `items` that have no result yet, in order.
pub fn open_calls(items: &[Item]) -> Vec<String> {
    let answered: std::collections::HashSet<&str> = items
        .iter()
        .filter_map(|i| match i {
            Item::ToolResult { call_id, .. } => Some(call_id.as_str()),
            _ => None,
        })
        .collect();
    items
        .iter()
        .filter_map(|i| match i {
            Item::ToolCall { call_id, .. } if !answered.contains(call_id.as_str()) => Some(call_id.clone()),
            _ => None,
        })
        .collect()
}

/// Give every tool call without a result an error result, placed right after the run of calls and results it
/// belongs to, so the next request is valid. Returns how many results were added.
pub fn pair_calls(items: &mut Vec<Item>, text: &str) -> usize {
    let answered: std::collections::HashSet<String> = items
        .iter()
        .filter_map(|i| match i {
            Item::ToolResult { call_id, .. } => Some(call_id.clone()),
            _ => None,
        })
        .collect();
    let mut out = Vec::with_capacity(items.len());
    let mut pending: Vec<String> = Vec::new();
    let mut added = 0;
    let old = std::mem::take(items);
    let n = old.len();
    for (idx, it) in old.into_iter().enumerate() {
        let in_run = matches!(it, Item::ToolCall { .. } | Item::ToolResult { .. });
        if !pending.is_empty() && !in_run {
            for c in pending.drain(..) {
                out.push(Item::ToolResult { call_id: c, output: text.to_string() });
                added += 1;
            }
        }
        if let Item::ToolCall { call_id, .. } = &it {
            if !answered.contains(call_id) {
                pending.push(call_id.clone());
            }
        }
        out.push(it);
        if idx + 1 == n {
            for c in pending.drain(..) {
                out.push(Item::ToolResult { call_id: c, output: text.to_string() });
                added += 1;
            }
        }
    }
    *items = out;
    added
}

/// Replace every image part with a text marker. Returns how many were removed.
pub fn strip_images(items: &mut [Item]) -> usize {
    let mut removed = 0;
    for it in items.iter_mut() {
        if let Item::User { content } = it {
            for p in content.iter_mut() {
                if matches!(p, Part::Image { .. }) {
                    *p = Part::Text { text: "[image removed: the API rejected an image]".into() };
                    removed += 1;
                }
            }
        }
    }
    removed
}

/// Drop reasoning items. Returns how many were removed.
pub fn strip_reasoning(items: &mut Vec<Item>) -> usize {
    let before = items.len();
    items.retain(|i| !matches!(i, Item::Reasoning { .. }));
    before - items.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_shape_is_simple() {
        let it = Item::ToolCall { call_id: "c1".into(), name: "bash".into(), arguments: "{}".into() };
        let v = serde_json::to_value(&it).unwrap();
        assert_eq!(v["type"], "tool_call");
        let back: Item = serde_json::from_value(v).unwrap();
        assert_eq!(back, it);
        let img: Part = serde_json::from_str(r#"{"type":"image","path":"/x.png"}"#).unwrap();
        assert_eq!(img, Part::Image { path: Some("/x.png".into()), data: None, mime: None });
    }

    #[test]
    fn pairs_unanswered_calls() {
        let mut items = vec![
            Item::user_text("go"),
            Item::ToolCall { call_id: "a".into(), name: "bash".into(), arguments: "{}".into() },
            Item::ToolCall { call_id: "b".into(), name: "bash".into(), arguments: "{}".into() },
            Item::ToolResult { call_id: "a".into(), output: "ok".into() },
            Item::note("status"),
        ];
        assert_eq!(open_calls(&items), vec!["b".to_string()]);
        assert_eq!(pair_calls(&mut items, "none"), 1);
        assert!(matches!(&items[4], Item::ToolResult { call_id, .. } if call_id == "b"));
        assert!(open_calls(&items).is_empty());
        // trailing calls are closed too
        items.push(Item::ToolCall { call_id: "c".into(), name: "bash".into(), arguments: "{}".into() });
        assert_eq!(pair_calls(&mut items, "none"), 1);
        assert!(matches!(items.last(), Some(Item::ToolResult { call_id, .. }) if call_id == "c"));
    }
}
