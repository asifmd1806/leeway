//! Session titles. A session starts with its first line as a stand-in title ([`fallback`]); after the first reply,
//! the app can ask the model once for a short title that says what the session is about ([`generate`]). A title the
//! person types wins over both and is never replaced (see [`TitleSource`]).

use crate::item::{Item, Part};
use crate::provider::{Provider, ProviderError, Request, Usage};
use serde::{Deserialize, Serialize};

/// Where a session's title came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleSource {
    /// The first line of the first message: a stand-in until the model names the session.
    #[default]
    Task,
    /// Written by the model after the first reply (or tried: a call that gave nothing usable keeps the stand-in).
    Model,
    /// Typed by the person. Never replaced.
    Person,
}

impl TitleSource {
    pub fn is_task(&self) -> bool {
        *self == TitleSource::Task
    }
}

pub const TITLE_PROMPT: &str =
    "Below is the start of a session between a person and a coding agent. Write a title for \
the session: what it is about, in 2 to 6 words, in sentence case, in the language the person wrote in, without \
quotes or a full stop (for example \"Fix flaky login test\" or \"Add CSV export to reports\"). Reply with the title \
only.";

/// The longest title kept, in characters.
pub const MAX_CHARS: usize = 80;

/// The stand-in title for a session whose first message is `task`: its first non-empty line, spaces tidied, cut at a
/// word near 60 characters.
pub fn fallback(task: &str) -> String {
    let line = task.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    shorten(&line, 60)
}

/// `s` cut to at most `max` characters, at a word boundary when there is one in the second half, with "…" added.
fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max).collect();
    let at = cut.rfind(' ').filter(|&i| cut[..i].chars().count() > max / 2).unwrap_or(cut.len());
    format!("{}…", cut[..at].trim_end_matches([' ', ',', ';', ':', '-']))
}

/// Tidy a title the person typed: one line, spaces collapsed, at most [`MAX_CHARS`]. None if nothing is left.
pub fn tidy(title: &str) -> Option<String> {
    let t = title.split_whitespace().collect::<Vec<_>>().join(" ");
    (!t.is_empty()).then(|| shorten(&t, MAX_CHARS))
}

/// Clean the model's answer into a title, or None when it gave nothing usable.
pub fn clean(answer: &str) -> Option<String> {
    let line = answer.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = line.strip_prefix("Title:").or_else(|| line.strip_prefix("title:")).unwrap_or(line).trim();
    let line = line.trim_matches(|c| matches!(c, '"' | '\'' | '`' | '“' | '”' | '*' | '#')).trim();
    let line = line.trim_end_matches('.').trim();
    if line.is_empty() || line.eq_ignore_ascii_case("none") {
        return None;
    }
    tidy(line)
}

/// The text of a user item, without the `<context>` block the first message carries.
fn user_text(content: &[Part]) -> String {
    let mut out = String::new();
    for p in content {
        if let Part::Text { text } = p {
            let t = match (text.starts_with("<context>"), text.find("</context>")) {
                (true, Some(i)) => text[i + "</context>".len()..].trim_start(),
                _ => text.as_str(),
            };
            out.push_str(t);
        }
    }
    out
}

/// The start of the session, as the model is shown it: the person's first messages and the agent's replies, without
/// tool calls, about `max` characters in all.
pub fn excerpt(items: &[Item], max: usize) -> String {
    let mut out = String::new();
    for it in items {
        let (who, text) = match it {
            Item::User { content } => ("Person", user_text(content)),
            Item::Assistant { text } => ("Agent", text.clone()),
            _ => continue,
        };
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let left = max.saturating_sub(out.chars().count());
        if left < 40 {
            break;
        }
        let body: String = text.chars().take(left.min(2_000)).collect();
        out.push_str(&format!("{who}: {body}\n\n"));
    }
    out.trim_end().to_string()
}

/// Ask the model for a title. Returns it (if usable) and the call's usage, so the caller can count its cost.
pub fn generate(
    provider: &dyn Provider,
    config: &crate::Config,
    items: &[Item],
    session_id: &str,
) -> Result<(Option<String>, Usage), ProviderError> {
    let start = excerpt(items, 6_000);
    if start.is_empty() {
        return Ok((None, Usage::default()));
    }
    let ask = vec![Item::user_text(format!("{TITLE_PROMPT}\n\n<session_start>\n{start}\n</session_start>"))];
    let mut cfg = config.clone();
    cfg.stream = false;
    cfg.max_output_tokens = Some(cfg.max_output_tokens.map_or(1024, |m| m.min(1024)));
    let req = Request {
        system: "You write short titles for coding sessions.",
        items: &ask,
        tools: &[],
        config: &cfg,
        session_id,
    };
    let resp = provider.complete(&req)?;
    let text: String = resp
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Assistant { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok((clean(&text), resp.usage))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stand_in_is_the_first_line_cut_at_a_word() {
        assert_eq!(fallback("\n  Fix   the build\nmore"), "Fix the build");
        let long = "Please look at why the integration tests time out on the release branch every other night";
        let f = fallback(long);
        assert!(f.ends_with('…') && f.chars().count() <= 61, "{f}");
        assert_eq!(f, "Please look at why the integration tests time out on the…");
        assert_eq!(fallback(""), "");
    }

    #[test]
    fn answers_are_cleaned() {
        assert_eq!(clean("\n\"Fix flaky login test.\"\nbecause…"), Some("Fix flaky login test".into()));
        assert_eq!(clean("Title: **Add CSV export**"), Some("Add CSV export".into()));
        assert_eq!(clean("NONE"), None);
        assert_eq!(clean("  "), None);
        assert!(clean(&"word ".repeat(40)).unwrap().chars().count() <= MAX_CHARS + 1);
        assert_eq!(tidy("  My   title \n"), Some("My title".into()));
        assert_eq!(tidy(" \n "), None);
    }

    #[test]
    fn the_excerpt_leaves_out_context_and_tools() {
        let items = vec![
            Item::user_text("<context>\n<environment>big</environment>\n</context>\n\nFix the build"),
            Item::ToolCall { call_id: "c".into(), name: "bash".into(), arguments: "{}".into() },
            Item::ToolResult { call_id: "c".into(), output: "lots of output".into() },
            Item::Assistant { text: "Fixed the import.".into() },
        ];
        assert_eq!(excerpt(&items, 6_000), "Person: Fix the build\n\nAgent: Fixed the import.");
    }

    #[test]
    fn a_call_returns_the_title_and_its_usage() {
        use crate::testing::{reply, ScriptedProvider};
        let p = ScriptedProvider::new(vec![reply("Fix the build")]);
        let items = vec![Item::user_text("the build is red, fix it"), Item::Assistant { text: "Fixed.".into() }];
        let (t, usage) = generate(&p, &crate::Config::default(), &items, "s").unwrap();
        assert_eq!(t.as_deref(), Some("Fix the build"));
        assert_eq!(usage.output_tokens, 100);
        assert!(p.requests()[0][0].text().contains("the build is red"));
        assert_eq!(generate(&p, &crate::Config::default(), &[], "s").unwrap().0, None);
    }
}
