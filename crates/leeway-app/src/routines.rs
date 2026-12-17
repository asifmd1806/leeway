//! The tool a bot's chat suggests a routine with (see [`crate::schedules`]): `suggest_routine`. The bot doesn't add
//! routines itself. The call is checked (a name, instructions and a cadence that parses) and the window draws it in
//! the chat as a Suggested routine card with Add and Dismiss; Add makes the routine, Dismiss is kept in the bot's
//! `bot.json` so the card stays dismissed.

use crate::schedules::{self, Recurrence, Schedules};
use leeway_core::item::Item;
use leeway_core::session::Session;
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::sync::Arc;

pub const SUGGEST: &str = "suggest_routine";

/// The tool, for a bot's chat (not its threads): a session whose config names a bot persona and may start threads.
pub fn tool_for(config: &leeway_core::Config) -> Option<Arc<dyn Tool>> {
    (config.bot.is_some() && config.threads).then(|| config.project.clone()).flatten().map(|bot| Arc::new(Suggest { bot }) as Arc<dyn Tool>)
}

struct Suggest {
    /// The bot's project id.
    bot: String,
}

/// The routine a call suggests, checked: its name, instructions, cadence and end, if it has one (Unix seconds).
pub fn checked(args: &Value) -> Result<(String, String, Recurrence, Option<f64>), String> {
    let text = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let name = text("name").split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > 100 {
        return Err("give the routine a short name (up to 100 characters)".into());
    }
    let instructions = text("instructions");
    if instructions.is_empty() {
        return Err("write the instructions each run starts with".into());
    }
    let when: Recurrence = serde_json::from_value(args.get("when").cloned().unwrap_or(Value::Null))
        .map_err(|e| format!("`when` isn't a cadence: {e}"))?;
    let when = when.normalized().map_err(|e| format!("{e:#}"))?;
    let ends = match text("ends") {
        e if e.is_empty() => None,
        e => Some(schedules::parse_end(&e, &jiff::tz::TimeZone::system()).map_err(|e| format!("`ends`: {e:#}"))?),
    };
    Ok((name, instructions, when, ends))
}

/// The routines `items` (a bot chat's transcript) suggested and showed to the person, newest first, each once: the
/// name and instructions as the call gave them (the window's key for a dismissal is made from them) and the cadence.
pub fn suggested(items: &[Item]) -> Vec<Value> {
    let shown: std::collections::HashSet<&str> = items
        .iter()
        .filter_map(|it| match it {
            Item::ToolResult { call_id, output } if leeway_core::util::strip_output_header(output).starts_with(SHOWN) => Some(call_id.as_str()),
            _ => None,
        })
        .collect();
    let mut out: Vec<Value> = vec![];
    let mut seen = std::collections::HashSet::new();
    for it in items.iter().rev() {
        let Item::ToolCall { call_id, name, arguments } = it else { continue };
        if name != SUGGEST || !shown.contains(call_id.as_str()) {
            continue;
        }
        let Ok(args) = serde_json::from_str::<Value>(arguments) else { continue };
        let Ok((_, _, when, _)) = checked(&args) else { continue };
        let text = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let (name, instructions, ends) = (text("name"), text("instructions"), text("ends"));
        if seen.insert(format!("{name}\n{instructions}")) {
            let mut r = json!({"name": name, "instructions": instructions, "when": when});
            if !ends.trim().is_empty() {
                r["ends"] = json!(ends.trim());
            }
            out.push(r);
        }
    }
    out
}

/// How a suggestion that was shown to the person starts its result.
const SHOWN: &str = "Shown to the person as a suggested routine";

impl Tool for Suggest {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: SUGGEST.into(),
            description: "Suggest a routine: work you do on a schedule without being asked, each run a thread of this \
                chat that reports here. The person sees it as a card with Add and Dismiss, and it runs only once they \
                press Add, so don't ask again in words. Suggest one when the person wants something done regularly. \
                Give it an end when the work is for a while only (until a launch, through a trip, for two weeks). \
                Times are on this computer's clock."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string", "description": "A short name, like \"Monday competitor summary\"."},
                    "instructions": {"type": "string", "description": "What each run does, written to stand alone: sources, what to look for, and what to report."},
                    "when": {
                        "type": "object",
                        "description": "The cadence. Daily: {\"every\":\"daily\",\"times\":[\"09:00\"]}. Weekly: {\"every\":\"weekly\",\"days\":[\"mon\"],\"times\":[\"09:00\"]}. Monthly: {\"every\":\"monthly\",\"days\":[1],\"times\":[\"09:00\"]}. Hourly: {\"every\":\"hourly\",\"minute\":0}. Every N minutes (5 or more): {\"every\":\"interval\",\"minutes\":360}.",
                        "properties": {
                            "every": {"type": "string", "enum": ["hourly", "daily", "weekly", "monthly", "interval"]},
                            "times": {"type": "array", "items": {"type": "string"}, "description": "HH:MM, 24-hour."},
                            "days": {"type": "array", "items": {}, "description": "Weekly: mon to sun. Monthly: 1 to 31."},
                            "minute": {"type": "integer"},
                            "minutes": {"type": "integer"}
                        },
                        "required": ["every"]
                    },
                    "ends": {"type": "string", "description": "When it stops running, YYYY-MM-DDTHH:MM on this computer's clock, like \"2026-12-31T18:00\" (a date alone is the end of that day). Leave it out to run until it's removed."}
                },
                "required": ["name", "instructions", "when"]
            }),
        }
    }

    /// It only shows a card; nothing changes until the person presses Add, so Auto-approve needn't check it.
    fn reads_only(&self, _args: &Value) -> bool {
        true
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        if Session::open(ctx.session_dir).and_then(|s| s.load_meta()).is_ok_and(|m| m.thread_of.is_some()) {
            return Err("only the bot's chat suggests routines; say in your report what should repeat".into());
        }
        let (name, _, when, ends) = checked(args)?;
        if ends.is_some_and(|e| e <= leeway_core::util::now()) {
            return Err("that end time has passed; pick a later one".into());
        }
        let all = Schedules::load(&schedules::default_path()).map_err(|e| format!("{e:#}"))?;
        if all.schedules.iter().any(|s| s.bot.as_deref() == Some(self.bot.as_str()) && s.name.eq_ignore_ascii_case(&name)) {
            return Err(format!("there is already a routine named {name:?}; the person can change it under your Scheduled"));
        }
        let tz = jiff::tz::TimeZone::system();
        let until = ends.map(|e| format!(", until {}", schedules::local_label(e, &tz))).unwrap_or_default();
        Ok(format!("{SHOWN}, \"{name}\", {}{until}. It runs once they press Add.", when.describe()))
    }
}
