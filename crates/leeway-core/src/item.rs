//! The transcript: a provider-neutral list of items, stored as `transcript.json` in the session directory.
//!
//! The model may edit that file between calls. Each provider converts these items to its own wire format, so a
//! session can switch providers and the model edits one simple format whatever API it runs on.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// An observed tool outcome. Legacy results without this metadata have an unknown outcome;
/// their text alone is not proof of success. Blocked includes a hook/sandbox stopping an
/// attempted call (the diagnostic output explains whether it ran in part).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    Succeeded,
    Failed,
    Blocked,
    Declined,
    Cancelled,
    NotRun,
    #[default]
    Unknown,
}

impl ToolStatus {
    pub fn succeeded(self) -> bool {
        self == Self::Succeeded
    }
}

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
    ToolResult {
        call_id: String,
        output: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outcome: Option<ToolStatus>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_s: Option<f64>,
    },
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

/// The model may edit transcript.json. Status and timing are observations of this harness, not
/// claims the editor may invent. Retain metadata only for an unchanged previously observed call
/// and result; consume matches once to avoid duplicating a verified receipt. Unmatched/modified
/// results are unknown. This is an in-process integrity guard, not a local disk security boundary.
pub fn preserve_tool_observations(previous: &[Item], edited: &mut [Item]) {
    use std::collections::{HashMap, VecDeque};
    type Key<'a> = (&'a str, &'a str, &'a str, &'a str);
    type Observation = (Option<ToolStatus>, Option<f64>);
    let mut requested = HashMap::new();
    let mut observed: HashMap<Key<'_>, VecDeque<Observation>> = HashMap::new();
    for item in previous {
        match item {
            Item::ToolCall { call_id, name, arguments } => {
                requested.insert(call_id.as_str(), (name.as_str(), arguments.as_str()));
            }
            Item::ToolResult { call_id, output, outcome, duration_s } => {
                if let Some((name, arguments)) = requested.remove(call_id.as_str()) {
                    observed.entry((call_id, name, arguments, output)).or_default().push_back((*outcome, *duration_s));
                }
            }
            _ => {}
        }
    }
    let mut requested = HashMap::new();
    for item in edited {
        match item {
            Item::ToolCall { call_id, name, arguments } => {
                requested.insert(call_id.as_str(), (name.as_str(), arguments.as_str()));
            }
            Item::ToolResult { call_id, output, outcome, duration_s } => {
                let known = requested.remove(call_id.as_str()).and_then(|(name, arguments)| {
                    observed
                        .get_mut(&(call_id.as_str(), name, arguments, output.as_str()))
                        .and_then(VecDeque::pop_front)
                });
                (*outcome, *duration_s) = known.unwrap_or((None, None));
            }
            _ => {}
        }
    }
}

/// Locate unanswered tool-call occurrences in transcript order. A provider can reuse a call id on a later
/// model response; a prior result is not evidence that the later occurrence ran. If an id recurs before
/// its previous occurrence has a result, that previous occurrence is still unanswered.
fn unanswered_calls(items: &[Item]) -> Vec<usize> {
    use std::collections::HashMap;
    let mut pending = HashMap::<&str, usize>::new();
    let mut missing = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        match item {
            Item::ToolCall { call_id, .. } => {
                if let Some(previous) = pending.insert(call_id.as_str(), idx) {
                    missing.push(previous);
                }
            }
            Item::ToolResult { call_id, .. } => {
                pending.remove(call_id.as_str());
            }
            _ => {}
        }
    }
    missing.extend(pending.into_values());
    missing.sort_unstable();
    missing
}

/// Tool calls in `items` that have no result yet, in order.
pub fn open_calls(items: &[Item]) -> Vec<String> {
    unanswered_calls(items)
        .into_iter()
        .filter_map(|idx| match &items[idx] {
            Item::ToolCall { call_id, .. } => Some(call_id.clone()),
            _ => None,
        })
        .collect()
}

/// Give every unanswered call occurrence an error result, after the run of calls and results or before a
/// repeated id starts its next response. Returns how many results were added.
pub fn pair_calls(items: &mut Vec<Item>, text: &str) -> usize {
    let missing: std::collections::HashSet<usize> = unanswered_calls(items).into_iter().collect();
    let mut out = Vec::with_capacity(items.len());
    let mut pending: Vec<String> = Vec::new();
    let mut added = 0;
    let old = std::mem::take(items);
    let n = old.len();
    let flush = |pending: &mut Vec<String>, out: &mut Vec<Item>, added: &mut usize| {
        for c in pending.drain(..) {
            out.push(Item::ToolResult {
                call_id: c,
                output: text.to_string(),
                outcome: Some(ToolStatus::Unknown),
                duration_s: None,
            });
            *added += 1;
        }
    };
    for (idx, it) in old.into_iter().enumerate() {
        let in_run = matches!(it, Item::ToolCall { .. } | Item::ToolResult { .. });
        let repeated = matches!(&it, Item::ToolCall { call_id, .. } if pending.contains(call_id));
        if !pending.is_empty() && (!in_run || repeated) {
            flush(&mut pending, &mut out, &mut added);
        }
        if let Item::ToolCall { call_id, .. } = &it {
            if missing.contains(&idx) {
                pending.push(call_id.clone());
            }
        }
        out.push(it);
        if idx + 1 == n {
            flush(&mut pending, &mut out, &mut added);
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
    fn reused_call_ids_track_unanswered_occurrences_not_old_results() {
        let call = || Item::ToolCall { call_id: "call_0".into(), name: "bash".into(), arguments: "{}".into() };
        let result = || Item::ToolResult {
            call_id: "call_0".into(),
            output: "completed".into(),
            outcome: Some(ToolStatus::Succeeded),
            duration_s: None,
        };
        let mut items = vec![call(), result(), call()];
        assert_eq!(open_calls(&items), ["call_0"]);
        assert_eq!(pair_calls(&mut items, "unavailable"), 1);
        assert!(matches!(&items[3], Item::ToolResult { outcome: Some(ToolStatus::Unknown), .. }));
        assert!(open_calls(&items).is_empty());
        let mut missing_earlier = vec![call(), call(), result()];
        assert_eq!(pair_calls(&mut missing_earlier, "unavailable"), 1);
        assert!(matches!(&missing_earlier[1], Item::ToolResult { outcome: Some(ToolStatus::Unknown), .. }));
        assert!(matches!(&missing_earlier[3], Item::ToolResult { outcome: Some(ToolStatus::Succeeded), .. }));
        assert!(open_calls(&missing_earlier).is_empty());
    }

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
    fn transcript_edits_cannot_fabricate_observed_status() {
        let call = Item::ToolCall { call_id: "a".into(), name: "bash".into(), arguments: "{}".into() };
        let result = Item::ToolResult {
            call_id: "a".into(),
            output: "failed".into(),
            outcome: Some(ToolStatus::Failed),
            duration_s: Some(0.1),
        };
        let previous = vec![call.clone(), result.clone()];
        let fake = Item::ToolResult {
            call_id: "a".into(),
            output: "failed".into(),
            outcome: Some(ToolStatus::Succeeded),
            duration_s: Some(1.0),
        };
        let mut edited = vec![call.clone(), fake.clone(), call.clone(), fake];
        preserve_tool_observations(&previous, &mut edited);
        assert_eq!(edited[1], result);
        assert!(matches!(edited[3], Item::ToolResult { outcome: None, duration_s: None, .. }));
        let changed = Item::ToolResult {
            call_id: "a".into(),
            output: "succeeded".into(),
            outcome: Some(ToolStatus::Succeeded),
            duration_s: Some(1.0),
        };
        let mut edited = vec![call, changed];
        preserve_tool_observations(&previous, &mut edited);
        assert!(matches!(edited[1], Item::ToolResult { outcome: None, duration_s: None, .. }));
    }

    #[test]
    fn pairs_unanswered_calls() {
        let mut items = vec![
            Item::user_text("go"),
            Item::ToolCall { call_id: "a".into(), name: "bash".into(), arguments: "{}".into() },
            Item::ToolCall { call_id: "b".into(), name: "bash".into(), arguments: "{}".into() },
            Item::ToolResult { call_id: "a".into(), output: "ok".into(), outcome: None, duration_s: None },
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
