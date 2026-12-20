//! Optional compaction: the model writes a summary of the older part of the transcript, and the summary replaces it.
//!
//! Off by default, because the model already manages its context by editing its transcript. Turn it on with
//! `"compaction": {}` in config.json (the defaults below apply), or compact once by hand with `/compact`.
//!
//! A context cap (`max_context_tokens` in config.json, or Settings › Session › Max context, kept with the spend
//! limits) turns it on for every session, compaction config or not: a session compacts before a call would take its
//! context past [`CAP_SHARE`] of the cap, and the summary and the part kept verbatim are sized to fit under it.
//!
//! What is kept: the first message (the context block and the task, verbatim), then the summary, then the most recent
//! items (up to `keep_recent_chars` characters, starting at a point that does not split a tool call from its result).

use crate::item::{Item, Part};
use crate::provider::{Provider, ProviderError, Request, Usage};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompactionConfig {
    /// Compact when the last request's context reached this many tokens. None: `ratio` of `context_window`.
    pub threshold_tokens: Option<u64>,
    /// Share of `context_window` that triggers compaction when `threshold_tokens` is not set.
    pub ratio: f64,
    /// About how much of the end of the transcript stays verbatim, in characters.
    pub keep_recent_chars: usize,
    /// Instructions for the summary; None = [`SUMMARY_PROMPT`].
    pub prompt: Option<String>,
}

impl Default for CompactionConfig {
    fn default() -> Self {
        CompactionConfig { threshold_tokens: None, ratio: 0.8, keep_recent_chars: 40_000, prompt: None }
    }
}

impl CompactionConfig {
    /// The token count that triggers compaction, if one can be worked out.
    pub fn threshold(&self, context_window: Option<u64>) -> Option<u64> {
        self.threshold_tokens.or_else(|| context_window.map(|w| (w as f64 * self.ratio.clamp(0.05, 1.0)) as u64))
    }
}

/// The share of the context cap at which a capped session compacts, leaving room for the reply and for the error of
/// estimating a request's size before it is sent.
pub const CAP_SHARE: f64 = 0.9;

/// The context cap in force: the lowest of the config's `max_context_tokens` and `limit` (the person's, from the
/// spend book), never above the model's window. None: no cap.
pub fn cap(config: &crate::Config, limit: Option<u64>) -> Option<u64> {
    let cap = [config.max_context_tokens, limit].into_iter().flatten().filter(|c| *c > 0).min()?;
    Some(config.context_window.filter(|w| *w > 0).map_or(cap, |w| cap.min(w)))
}

/// The context size, in tokens, at which the next call compacts first: automatic compaction's threshold when it is
/// on, and [`CAP_SHARE`] of `cap` when one is set; the lower wins. None: never.
pub fn compact_at(config: &crate::Config, cap: Option<u64>) -> Option<u64> {
    let auto = config.compaction.as_ref().and_then(|cc| cc.threshold(config.context_window));
    let capped = cap.map(|c| (c as f64 * CAP_SHARE) as u64);
    [auto, capped].into_iter().flatten().min()
}

pub const SUMMARY_PROMPT: &str = "You are summarizing the earlier part of an agent's working session so the agent \
can continue without it. Write a dense, factual summary: what the task is, what has been done and found (files, \
commands, results, decisions and their reasons), what failed and why, what the person asked for along the way, and \
what remains to do. Keep exact paths, names, numbers and error messages. Do not invent anything. Plain text, no \
preamble.";

/// Header of the summary message the compacted transcript gets.
pub const SUMMARY_HEADER: &str = "[harness] The earlier part of this session was compacted. Summary of it:";

/// Index where the kept tail starts, or None when there is nothing old enough to compact.
pub fn split_point(items: &[Item], keep_recent_chars: usize) -> Option<usize> {
    let safe = |i: usize| -> bool {
        // A tail may not start with a tool result, nor between a run of tool calls and their results.
        !matches!(items[i], Item::ToolResult { .. })
            && !matches!(items.get(i.wrapping_sub(1)), Some(Item::ToolCall { .. }))
    };
    let sizes: Vec<usize> = items.iter().map(|i| i.text().chars().count() + 20).collect();
    let mut tail = 0usize;
    let mut best = None;
    for i in (2..items.len()).rev() {
        tail += sizes[i];
        if tail > keep_recent_chars && best.is_some() {
            break;
        }
        if safe(i) {
            best = Some(i);
        }
    }
    // Nothing between the first message and the tail: no point.
    best.filter(|&s| s > 1)
}

/// The older items as plain text for the summary request. Long tool output is shortened.
pub fn render(items: &[Item], max_chars: usize) -> String {
    let mut out = String::new();
    for it in items {
        let line = match it {
            Item::User { content } => {
                let text: Vec<String> = content
                    .iter()
                    .map(|p| match p {
                        Part::Text { text } => text.clone(),
                        Part::Image { path, .. } => format!("[image {}]", path.as_deref().unwrap_or("")),
                    })
                    .collect();
                format!("USER:\n{}", text.join("\n"))
            }
            Item::Assistant { text } => format!("ASSISTANT:\n{text}"),
            Item::ToolCall { name, arguments, .. } => format!("TOOL CALL {name}: {arguments}"),
            Item::ToolResult { output, .. } => {
                format!("TOOL RESULT:\n{}", crate::util::truncate_tool_output(output, 3000))
            }
            Item::Note { text } => format!("HARNESS NOTE: {text}"),
            Item::Reasoning { .. } => continue,
        };
        out.push_str(&line);
        out.push_str("\n\n");
    }
    if out.chars().count() > max_chars {
        out = crate::util::truncate_middle(&out, max_chars, None);
    }
    out
}

/// What a compaction did.
#[derive(Clone, Debug)]
pub struct Compacted {
    pub items: Vec<Item>,
    pub before: usize,
    pub after: usize,
    pub usage: Usage,
    /// The summary the model wrote.
    pub summary: String,
}

/// Ask `provider` for a summary of the older items and build the compacted transcript. Returns None when there is
/// nothing to compact. Under a context `cap` (tokens), the part kept verbatim is at most about a quarter of it and
/// what the summary request sends about three quarters, so neither the request nor the result passes it.
/// `instructions` (from `PreCompact` hooks) are added to the request for the summary.
pub fn compact(
    provider: &dyn Provider,
    config: &crate::Config,
    items: &[Item],
    session_id: &str,
    cap: Option<u64>,
    instructions: &[String],
) -> Result<Option<Compacted>, ProviderError> {
    let cc = config.compaction.clone().unwrap_or_default();
    // About four characters to a token: a quarter of the cap is `cap` characters, three quarters `3 * cap`.
    let keep = cap.map_or(cc.keep_recent_chars, |c| cc.keep_recent_chars.min(c as usize));
    let Some(split) = split_point(items, keep) else { return Ok(None) };
    let older = render(&items[1..split], cap.map_or(400_000, |c| 400_000.min(3 * c as usize)));
    let extra: String = instructions
        .iter()
        .filter(|i| !i.trim().is_empty())
        .map(|i| format!("\n\nAlso follow these instructions for the summary:\n{}", i.trim()))
        .collect();
    let ask = vec![Item::user_text(format!(
        "{}{extra}\n\n<session_so_far>\n{older}\n</session_so_far>",
        cc.prompt.as_deref().unwrap_or(SUMMARY_PROMPT)
    ))];
    // The summary call needs no tools and no streaming; keep the person's model and limits.
    let mut cfg = config.clone();
    cfg.stream = false;
    let req = Request {
        system: "You write precise summaries of agent sessions.",
        items: &ask,
        tools: &[],
        config: &cfg,
        session_id,
    };
    let resp = provider.complete(&req)?;
    let summary: String = resp
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Assistant { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    if summary.trim().is_empty() {
        return Err(ProviderError::Other("the summary came back empty; nothing was compacted".into()));
    }
    let mut out = vec![items[0].clone(), Item::user_text(format!("{SUMMARY_HEADER}\n\n{}", summary.trim()))];
    out.extend_from_slice(&items[split..]);
    Ok(Some(Compacted {
        before: items.len(),
        after: out.len(),
        items: out,
        usage: resp.usage,
        summary: summary.trim().to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(id: &str) -> Item {
        Item::ToolCall { call_id: id.into(), name: "bash".into(), arguments: "{}".into() }
    }
    fn result(id: &str, n: usize) -> Item {
        Item::ToolResult { call_id: id.into(), output: "x".repeat(n) }
    }

    #[test]
    fn split_keeps_calls_with_results() {
        let items = vec![
            Item::user_text("task"),
            call("a"),
            result("a", 500),
            Item::Assistant { text: "next".into() },
            call("b"),
            result("b", 500),
            call("c"),
            result("c", 10),
        ];
        let s = split_point(&items, 100).unwrap();
        assert_eq!(s, 6, "the tail starts at the last call, not at its result");
        let s = split_point(&items, 1200).unwrap();
        assert_eq!(s, 3);
        assert!(split_point(&items[..3], 10).is_none(), "nothing between the task and the tail");
    }

    #[test]
    fn threshold_from_ratio() {
        let c = CompactionConfig::default();
        assert_eq!(c.threshold(Some(1000)), Some(800));
        assert_eq!(c.threshold(None), None);
        let c = CompactionConfig { threshold_tokens: Some(5), ..Default::default() };
        assert_eq!(c.threshold(Some(1000)), Some(5));
    }

    #[test]
    fn the_cap_compacts_below_it_and_never_above_the_window() {
        let mut cfg = crate::Config { max_context_tokens: Some(100_000), ..Default::default() };
        assert_eq!(compact_at(&cfg, None), None, "no cap and no compaction: never");
        assert_eq!(cap(&cfg, None), Some(100_000));
        assert_eq!(cap(&cfg, Some(64_000)), Some(64_000), "the lower cap wins");
        assert_eq!(compact_at(&cfg, cap(&cfg, None)), Some(90_000));
        cfg.context_window = Some(32_000);
        assert_eq!(cap(&cfg, None), Some(32_000), "the model's window is the upper bound");
        cfg.compaction = Some(CompactionConfig { ratio: 0.5, ..Default::default() });
        assert_eq!(compact_at(&cfg, cap(&cfg, None)), Some(16_000), "automatic compaction's lower threshold wins");
        let none = crate::Config::default();
        assert_eq!(cap(&none, Some(0)), None);
    }

    #[test]
    fn a_capped_compaction_keeps_less() {
        let provider = crate::testing::ScriptedProvider::new(vec![crate::testing::reply("summary")]);
        let items = vec![
            Item::user_text("task"),
            call("a"),
            result("a", 20_000),
            Item::user_text("next"),
            call("b"),
            result("b", 20_000),
            Item::user_text("last"),
            call("c"),
            result("c", 100),
        ];
        let cfg = crate::Config::default();
        // Uncapped, 40,000 characters stay verbatim: b's result and everything after it.
        let out = compact(&provider, &cfg, &items, "s", None, &[]).unwrap().unwrap();
        assert_eq!(&out.items[2..], &items[3..]);
        // Capped at 8,000 tokens, only about 8,000 characters stay: from the last message on.
        let provider = crate::testing::ScriptedProvider::new(vec![crate::testing::reply("summary")]);
        let out = compact(&provider, &cfg, &items, "s", Some(8_000), &[]).unwrap().unwrap();
        assert_eq!(&out.items[2..], &items[6..]);
    }

    #[test]
    fn compacts_with_a_summary() {
        let provider = crate::testing::ScriptedProvider::new(vec![crate::testing::reply("did a, then b")]);
        let items = vec![
            Item::user_text("task"),
            call("a"),
            result("a", 5000),
            Item::user_text("now c"),
            call("c"),
            result("c", 10),
        ];
        let cfg = crate::Config::default();
        let out = compact(&provider, &cfg, &items, "s", None, &[]).unwrap().unwrap();
        assert_eq!(out.before, 6);
        assert_eq!(out.items[0], items[0]);
        assert!(out.items[1].text().contains("did a, then b"));
        assert_eq!(&out.items[2..], &items[3..]);
    }
}
