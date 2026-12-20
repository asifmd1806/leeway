//! The tools a bot's chat has for its routines (see [`crate::schedules`]).
//!
//! `suggest_routine`: the bot doesn't add routines itself. The call is checked (a name, instructions and a cadence
//! that parses) and the window draws it in the chat as a Suggested routine card with Add and Dismiss; Add makes the
//! routine, Dismiss is kept in the bot's `bot.json` so the card stays dismissed.
//!
//! `remove_routine`: removes one of the bot's routines by its name, as deleting it on the Scheduled page does. Its
//! past runs stay in the chat. It can't be undone, so the person is asked first in every permission mode but
//! Approve all (see [`Tool::asks_first`]).

use crate::schedules::{self, Recurrence, Schedule, Schedules};
use leeway_core::item::Item;
use leeway_core::session::Session;
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::sync::Arc;

pub const SUGGEST: &str = "suggest_routine";
pub const REMOVE: &str = "remove_routine";

/// Tells the window the routines changed, so the Scheduled page and the bot's Routines follow.
pub type Changed = Arc<dyn Fn() + Send + Sync>;

/// The tools, for a bot's chat (not its threads): a session whose config names a bot persona and may start threads.
pub fn tools_for(config: &leeway_core::Config, changed: Changed) -> Vec<Arc<dyn Tool>> {
    let Some(bot) = (config.bot.is_some() && config.threads).then(|| config.project.clone()).flatten() else {
        return vec![];
    };
    vec![Arc::new(Suggest { bot: bot.clone() }), Arc::new(Remove { bot, path: schedules::default_path(), changed })]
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
            Item::ToolResult { call_id, output }
                if leeway_core::util::strip_output_header(output).starts_with(SHOWN) =>
            {
                Some(call_id.as_str())
            }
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
        if all
            .schedules
            .iter()
            .any(|s| s.bot.as_deref() == Some(self.bot.as_str()) && s.name.eq_ignore_ascii_case(&name))
        {
            return Err(format!(
                "there is already a routine named {name:?}; the person can change it under your Scheduled"
            ));
        }
        let tz = jiff::tz::TimeZone::system();
        let until = ends.map(|e| format!(", until {}", schedules::local_label(e, &tz))).unwrap_or_default();
        Ok(format!("{SHOWN}, \"{name}\", {}{until}. It runs once they press Add.", when.describe()))
    }
}

/// Removes one of the bot's routines.
struct Remove {
    /// The bot's project id.
    bot: String,
    /// The schedules file.
    path: std::path::PathBuf,
    changed: Changed,
}

impl Remove {
    fn name(args: &Value) -> String {
        args.get("name").and_then(Value::as_str).unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The bot's routine named `name` (ignoring case), or why there is none: the names it has.
    fn find(&self, all: &Schedules, name: &str) -> Result<Schedule, String> {
        let mine: Vec<&Schedule> =
            all.schedules.iter().filter(|s| s.bot.as_deref() == Some(self.bot.as_str())).collect();
        if let Some(s) = mine.iter().find(|s| s.name.eq_ignore_ascii_case(name)) {
            return Ok((*s).clone());
        }
        let names: Vec<String> = mine.iter().map(|s| format!("{:?}", s.name)).collect();
        Err(match names.len() {
            0 => "you have no routines".to_string(),
            _ => format!("you have no routine named {name:?}; yours are {}", names.join(", ")),
        })
    }

    /// Whether the bot is an SSH host's copy (see [`leeway_core::bot::Bot::roster`]).
    fn host_copy(&self) -> bool {
        leeway_core::project::Projects::load(&leeway_core::project::default_path())
            .ok()
            .and_then(|store| store.get(&self.bot).cloned())
            .and_then(|p| leeway_core::bot::Bot::load(&p).ok())
            .is_some_and(|b| b.roster.is_some())
    }

    /// The routine this call names, while it's there.
    fn target(&self, args: &Value) -> Option<Schedule> {
        let all = Schedules::load(&self.path).ok()?;
        self.find(&all, &Self::name(args)).ok()
    }
}

impl Tool for Remove {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: REMOVE.into(),
            description: "Remove one of your routines, by its name, when the person wants it gone. It stops running \
                for good; its past runs stay in this chat. The app asks the person to confirm before it's removed. To \
                stop it for a while instead, say they can pause it under your Scheduled."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string", "description": "The routine's name, as the person sees it under your Scheduled."}
                },
                "required": ["name"]
            }),
        }
    }

    /// A name that isn't one of the bot's routines changes nothing: the call only says which names there are.
    fn reads_only(&self, args: &Value) -> bool {
        self.target(args).is_none()
    }

    /// Removing can't be undone, so the person confirms it whatever the Auto mode's check would say.
    fn asks_first(&self, args: &Value, _workdir: &std::path::Path) -> Option<String> {
        let s = self.target(args)?;
        Some(format!("Removes the routine \"{}\" ({}). It won't run again.", s.name, s.when.describe()))
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        if Session::open(ctx.session_dir).and_then(|s| s.load_meta()).is_ok_and(|m| m.thread_of.is_some()) {
            return Err("only the bot's chat removes routines; say in your report which one should go".into());
        }
        let name = Self::name(args);
        if name.is_empty() {
            return Err("give the name of the routine to remove".into());
        }
        let gone = Schedules::update(&self.path, |all| {
            let id = self.find(all, &name).map_err(anyhow::Error::msg)?.id;
            all.remove(&id)
        });
        let gone = match gone {
            Ok(g) => g,
            // A bot on an SSH host keeps its routines on the person's computer, not here.
            Err(_) if self.host_copy() => {
                return Err("your routines are kept on the person's computer, so they can't be removed from here; the \
                            person can delete it under your Scheduled"
                    .into())
            }
            Err(e) => return Err(format!("{e:#}")),
        };
        (self.changed)();
        Ok(format!("Removed the routine \"{}\". It won't run again; its past runs stay in this chat.", gone.name))
    }
}
