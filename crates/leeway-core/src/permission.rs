//! Permission modes: what happens before a tool call runs.
//!
//! * [`Mode::Auto`]: only destructive steps are put to the person (or, with nobody there, stop). Reading, building,
//!   testing and the session's own bookkeeping run at once; a command that plainly destroys something (see
//!   [`crate::shell_check`]) asks without a check; anything else gets one short model call that asks only when the
//!   call destroys something or can't be taken back.
//! * [`Mode::Bypass`]: every tool call runs without asking.
//! * [`Mode::Ask`]: every call that may change something is put to the person first; reads and the session's own
//!   bookkeeping still run.
//!
//! The agent asks the registry's [`Gate`] (see [`crate::plugin::Registry::set_gate`]) for the mode and, when a call
//! needs the person, asks the gate to put it to them. Without a gate every call runs, as in headless CLI runs.
//! Hooks still run first and can block a call in any mode.

use crate::item::Item;
use crate::provider::{Provider, ProviderError, Usage};
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    /// Only destructive tool calls go to the person.
    #[default]
    Auto,
    /// Run every tool call without asking.
    Bypass,
    /// Ask the person before every call that may change something.
    Ask,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Mode::Auto),
            "bypass" => Some(Mode::Bypass),
            "ask" => Some(Mode::Ask),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Auto => "auto",
            Mode::Bypass => "bypass",
            Mode::Ask => "ask",
        }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            Mode::Auto => 0,
            Mode::Bypass => 1,
            Mode::Ask => 2,
        }
    }

    pub fn from_u8(n: u8) -> Mode {
        match n {
            1 => Mode::Bypass,
            2 => Mode::Ask,
            _ => Mode::Auto,
        }
    }

    /// How the mode reads in a list or a prompt.
    pub fn label(self) -> &'static str {
        match self {
            Mode::Auto => "Auto: asks only before destructive steps",
            Mode::Bypass => "Approve all: runs every tool call without asking",
            Mode::Ask => "Ask: asks before every change",
        }
    }
}

/// Where tool calls that need the person go: the app's approval card, an editor, or a scheduled run that stops.
pub trait Gate: Send + Sync {
    /// The mode to follow for the next tool call.
    fn mode(&self) -> Mode;
    /// Put `tool` with `args` to the person. `reason` is the check's reason in the Auto mode (None in Ask).
    /// Return `Some(reason)` to block the call (the reason is shown to the model), or None to run it.
    fn ask(&self, tool: &str, args: &Value, reason: Option<&str>) -> Option<String>;

    /// A display observation of why the gate refused. Existing gates only return a reason, so
    /// conservatively call it blocked rather than inventing a person's explicit decline. The app
    /// and schedule gates know whether the person actually declined, stopped, or could not be asked.
    /// The reason and allow/refuse behavior are unchanged.
    fn ask_status(&self, tool: &str, args: &Value, reason: Option<&str>) -> Option<(crate::item::ToolStatus, String)> {
        self.ask(tool, args, reason).map(|why| (crate::item::ToolStatus::Blocked, why))
    }

    /// Include the actual model tool-call ID when available. Gates that do not present a live
    /// chat can keep their existing behavior; the app uses the ID to bind approvals to the exact
    /// call when multiple same-name calls are queued or a session is reopened.
    fn ask_call_status(
        &self,
        tool: &str,
        args: &Value,
        reason: Option<&str>,
        _call_id: Option<&str>,
    ) -> Option<(crate::item::ToolStatus, String)> {
        self.ask_status(tool, args, reason)
    }
}

/// The Auto mode's verdict on one tool call.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    pub safe: bool,
    pub reason: String,
}

/// What a reason starts with when the check couldn't judge the call (no answer, an unclear one, or an error), so the
/// app can say so instead of presenting it as the check's own verdict.
pub const COULDNT_CHECK: &str = "Couldn't check: ";

/// The most the check's answer may use. The answer itself is one short line, but a model that reasons first spends
/// its reasoning from the same budget: with too little room it stops before writing anything.
pub const CHECK_OUTPUT_TOKENS: u64 = 4096;

/// The answer without the reasoning some models write inline (`<think>...</think>`).
fn strip_thinking(answer: &str) -> String {
    let mut out = String::new();
    let mut rest = answer;
    while let Some(i) = rest.find("<think>") {
        out.push_str(&rest[..i]);
        match rest[i..].find("</think>") {
            Some(j) => rest = &rest[i + j + "</think>".len()..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// Clean the judge's answer. Anything but a clear SAFE counts as ASK.
pub fn parse_verdict(answer: &str) -> Verdict {
    let answer = strip_thinking(answer);
    let line = answer.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.is_empty() {
        return Verdict { safe: false, reason: format!("{COULDNT_CHECK}the model sent back an empty answer") };
    }
    let mut line = line.trim_matches(|c| matches!(c, '*' | '`' | '"' | '#' | ' '));
    for label in ["verdict", "answer", "decision"] {
        if let Some(after) =
            line.get(..label.len()).filter(|h| h.eq_ignore_ascii_case(label)).map(|_| &line[label.len()..])
        {
            if after.starts_with([':', '*']) {
                line = after.trim_start_matches([':', '*', ' ']);
            }
        }
    }
    let (word, rest) = match line.find([':', '-', '.', ' ']) {
        Some(i) => (&line[..i], line[i + 1..].trim_start_matches([':', '-', '.', ' '])),
        None => (line, ""),
    };
    let word = word.trim_matches(|c: char| c == '*' || c == '`' || c.is_whitespace());
    let safe = word.eq_ignore_ascii_case("safe");
    if !safe && !word.eq_ignore_ascii_case("ask") {
        let said: String = line.chars().take(80).collect();
        return Verdict { safe: false, reason: format!("{COULDNT_CHECK}the answer wasn't SAFE or ASK (\"{said}\")") };
    }
    let mut reason: String = rest.trim().trim_matches(|c| matches!(c, '*' | '`')).chars().take(200).collect();
    if reason.is_empty() {
        reason = if safe { "looks safe".into() } else { "no reason given".into() };
    }
    Verdict { safe, reason }
}

/// The session's first messages from the person (what the session is for; the very first can be the context
/// block), shortened.
fn first_request(items: &[Item]) -> String {
    let text = items
        .iter()
        .filter(|i| matches!(i, Item::User { .. }))
        .take(2)
        .map(|i| i.text())
        .collect::<Vec<_>>()
        .join("\n\n");
    let tail: Vec<char> = text.chars().collect();
    tail[tail.len().saturating_sub(3000)..].iter().collect()
}

/// Judge one tool call in the Auto mode with a short model call. Returns the verdict and the call's usage.
pub fn judge(
    provider: &dyn Provider,
    config: &crate::Config,
    items: &[Item],
    cwd: &Path,
    tool: &str,
    args: &Value,
    session_id: &str,
) -> Result<(Verdict, Usage), ProviderError> {
    let recent = crate::compaction::render(&items[crate::helper_call::tail_start(items, 8_000)..], 10_000);
    let call: String = serde_json::to_string(args).unwrap_or_default().chars().take(4000).collect();
    let text = leeway_prompts::render(
        "helpers/permission-check.md.jinja",
        leeway_prompts::context! {
            cwd => cwd.display().to_string(),
            first_request => first_request(items),
            recent,
            tool,
            call,
        },
    );
    let system = leeway_prompts::render("helpers/permission-check-system.md.jinja", ());
    let reply = crate::helper_call::complete(provider, config, &system, text, CHECK_OUTPUT_TOKENS, session_id)?;
    let answer = reply.text;
    let verdict = match &reply.incomplete {
        Some(_) if strip_thinking(&answer).trim().is_empty() => Verdict {
            safe: false,
            reason: format!("{COULDNT_CHECK}the model ran out of output tokens before answering"),
        },
        _ => parse_verdict(&answer),
    };
    Ok((verdict, reply.usage))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_parse_and_round_trip() {
        for m in [Mode::Auto, Mode::Bypass, Mode::Ask] {
            assert_eq!(Mode::parse(m.as_str()), Some(m));
            assert_eq!(Mode::from_u8(m.as_u8()), m);
        }
        assert_eq!(Mode::parse("allow"), None);
    }

    #[test]
    fn only_a_clear_safe_is_safe() {
        assert_eq!(parse_verdict("SAFE: reads a file"), Verdict { safe: true, reason: "reads a file".into() });
        assert!(parse_verdict("**Safe** - runs the tests").safe);
        assert!(!parse_verdict("ASK: deletes the build folder").safe);
        assert!(!parse_verdict("I think it's probably fine").safe);
        assert!(!parse_verdict("").safe);
    }

    #[test]
    fn reasoning_and_labels_around_the_answer_are_read_through() {
        let v = parse_verdict(
            "<think>It writes notes.md in the working folder.</think>\nSAFE: edits a file the request asked for",
        );
        assert_eq!(v, Verdict { safe: true, reason: "edits a file the request asked for".into() });
        assert!(parse_verdict("**Verdict:** SAFE - edits the README").safe);
        assert!(parse_verdict("Answer: safe").safe);
        assert_eq!(parse_verdict("ASK").reason, "no reason given");
    }

    #[test]
    fn an_answer_the_check_cant_use_says_so() {
        for answer in ["", "  \n", "<think>still thinking", "I think it's probably fine", "Answers vary"] {
            let v = parse_verdict(answer);
            assert!(!v.safe, "{answer}");
            assert!(v.reason.starts_with(COULDNT_CHECK), "{answer}: {}", v.reason);
        }
        assert_eq!(parse_verdict("").reason, "Couldn't check: the model sent back an empty answer");
    }

    #[test]
    fn the_check_leaves_room_for_a_model_that_reasons_first() {
        use crate::testing::{reply, ScriptedProvider};
        let items = vec![Item::user_text("Add a line to notes.md")];
        let args = serde_json::json!({"command": "echo hi >> notes.md"});
        let p = ScriptedProvider::new(vec![reply("SAFE: appends to a file in the working folder")]);
        let (v, _) = judge(&p, &crate::Config::default(), &items, Path::new("/w"), "bash", &args, "s").unwrap();
        assert!(v.safe);
        assert_eq!(p.configs.lock().unwrap()[0].max_output_tokens, Some(CHECK_OUTPUT_TOKENS));
        // A smaller limit the person set stays.
        let cfg = crate::Config { max_output_tokens: Some(1000), ..Default::default() };
        let p = ScriptedProvider::new(vec![reply("SAFE: ok")]);
        judge(&p, &cfg, &items, Path::new("/w"), "bash", &args, "s").unwrap();
        assert_eq!(p.configs.lock().unwrap()[0].max_output_tokens, Some(1000));

        // Cut off before any text: the reason says the model ran out of room, not that the call looked risky.
        let cut = Ok(crate::provider::Response {
            items: vec![Item::Reasoning { provider: "openai".into(), data: serde_json::json!({}) }],
            usage: Default::default(),
            incomplete: Some("max_output_tokens".into()),
        });
        let p = ScriptedProvider::new(vec![cut]);
        let (v, _) = judge(&p, &crate::Config::default(), &items, Path::new("/w"), "bash", &args, "s").unwrap();
        assert!(!v.safe);
        assert_eq!(v.reason, "Couldn't check: the model ran out of output tokens before answering");
    }

    #[test]
    fn the_judge_reads_the_call() {
        use crate::testing::{reply, ScriptedProvider};
        let p = ScriptedProvider::new(vec![reply("ASK: removes files outside the request")]);
        let items = vec![Item::user_text("Tidy the README")];
        let (v, _) = judge(
            &p,
            &crate::Config::default(),
            &items,
            Path::new("/w"),
            "bash",
            &serde_json::json!({"command": "rm -rf ~"}),
            "s",
        )
        .unwrap();
        assert!(!v.safe);
        assert_eq!(v.reason, "removes files outside the request");
    }
    #[test]
    fn judge_does_not_treat_tool_calls_or_reasoning_as_permission_and_propagates_error() {
        use crate::provider::Response;
        use crate::testing::ScriptedProvider;
        let usage = Usage { input_tokens: 17, output_tokens: 9, ..Default::default() };
        let p = ScriptedProvider::new(vec![
            Ok(Response {
                items: vec![
                    Item::Reasoning { provider: "test".into(), data: serde_json::json!({"text": "SAFE"}) },
                    Item::ToolCall { call_id: "c".into(), name: "SAFE".into(), arguments: "{}".into() },
                ],
                usage,
                incomplete: Some("max_output_tokens".into()),
            }),
            Ok(Response {
                items: vec![Item::Assistant { text: "ASK: 不安全".into() }, Item::Assistant { text: "SAFE".into() }],
                usage,
                incomplete: None,
            }),
            Err(ProviderError::Network("offline".into())),
        ]);
        let cfg = crate::Config { stream: true, max_output_tokens: Some(9_000), ..Default::default() };
        let args = serde_json::json!({"command": "echo hi"});
        let check = || judge(&p, &cfg, &[], Path::new("/w"), "bash", &args, "check-session");
        let (verdict, counted) = check().unwrap();
        assert!(!verdict.safe && verdict.reason.contains("ran out of output tokens"));
        assert_eq!(counted, usage);
        let (verdict, counted) = check().unwrap();
        assert!(!verdict.safe);
        assert_eq!(verdict.reason, "不安全");
        assert_eq!(counted, usage);
        assert!(matches!(check(), Err(ProviderError::Network(s)) if s == "offline"));
        assert!(p
            .configs
            .lock()
            .unwrap()
            .iter()
            .all(|c| !c.stream && c.max_output_tokens == Some(CHECK_OUTPUT_TOKENS)));
        assert_eq!(p.requests().len(), 3);
    }
}
