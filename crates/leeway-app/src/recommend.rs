//! Recommend schedule: one model call reads the person's recent chats and suggests one scheduled session (a title,
//! a line on what it's for, the instructions each run starts with, a project and a cadence). Nothing is created:
//! the Scheduled page opens the suggestion in the new-schedule dialog, and only that dialog's Create makes it.
//!
//! The chats read are the newest ones the person started (not scheduled runs, threads, bots' chats or archived
//! chats), in one project when asked, each as its title, its project and the first messages the person sent. The
//! existing schedules go with them, so the suggestion doesn't repeat one.

use crate::schedules::{Recurrence, Schedule};
use leeway_core::item::Item;
use leeway_core::project::Projects;
use leeway_core::provider::{Provider, ProviderError, Request, Usage};
use leeway_core::session::Session;
use serde::Serialize;
use serde_json::Value;
use std::path::Path;

/// The most chats read.
pub const MAX_CHATS: usize = 12;
/// The most of the person's messages read from one chat, and the most characters of each.
const MESSAGES_PER_CHAT: usize = 4;
const MESSAGE_CHARS: usize = 500;

pub const SYSTEM: &str = "You suggest scheduled sessions for a person who works with a coding agent.";

pub const PROMPT: &str = "Below are a person's recent chats with their coding agent: each chat's title, its project \
and the first messages the person sent. A scheduled session starts a new chat on its own at set times, with the same \
instructions each time. Suggest the ONE scheduled session that would save this person the most repeated work: \
something they asked for more than once, or work in these chats that plainly recurs (checks, triage, summaries, \
reports, updates). Don't suggest one that an existing schedule already covers.\n\n\
Reply with one JSON object and nothing else:\n\
{\"name\": a short title (up to 60 characters), \"description\": one line on what it's for, \"instructions\": the \
message each run starts with, written to stand alone (what to look at, what to do, what to report), \"project\": the \
label of the project it runs in (like P1), or \"\" for none, \"when\": the cadence}\n\
Cadences: {\"every\":\"hourly\",\"minute\":0}, {\"every\":\"daily\",\"times\":[\"09:00\"]}, \
{\"every\":\"weekly\",\"days\":[\"mon\"],\"times\":[\"09:00\"]}, {\"every\":\"monthly\",\"days\":[1],\"times\":[\"09:00\"]}. \
Times are HH:MM on a 24-hour clock, on the person's own clock. Pick the cadence and time the work needs.\n\
If nothing in these chats is worth running on a schedule, reply NONE.";

/// One recent chat, as the model reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Chat {
    pub title: String,
    /// The project's id, if it has one.
    pub project: Option<String>,
    /// The person's first messages, each cut short.
    pub asks: Vec<String>,
}

/// A suggested schedule: what the new-schedule dialog opens with.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Suggestion {
    pub name: String,
    pub description: String,
    pub instructions: String,
    /// The project's id; None: no project.
    pub project: Option<String>,
    pub when: Recurrence,
}

/// The newest chats the person started, in `project` when given: not scheduled runs, threads, bots' chats or
/// archived chats, and only those with a message from the person.
pub fn recent_chats(root: &Path, projects: &Projects, project: Option<&str>) -> Vec<Chat> {
    let usable = |id: &str| projects.projects.iter().any(|p| p.id == id && !p.archived && p.kind.is_project());
    let mut out = vec![];
    for (s, m) in Session::list(root) {
        if out.len() >= MAX_CHATS {
            break;
        }
        if m.schedule.is_some() || m.thread_of.is_some() || projects.is_archived(&m.session_id) {
            continue;
        }
        if let Some(p) = project {
            if m.project.as_deref() != Some(p) {
                continue;
            }
        }
        if m.project.as_deref().is_some_and(|p| !usable(p)) {
            continue;
        }
        let asks: Vec<String> = s
            .items()
            .unwrap_or_default()
            .iter()
            .filter(|i| i.is_message() && matches!(i, Item::User { .. }))
            .map(|i| cut(i.text().trim(), MESSAGE_CHARS))
            .filter(|t| !t.is_empty())
            .take(MESSAGES_PER_CHAT)
            .collect();
        if asks.is_empty() {
            continue;
        }
        let title = m.title.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "Untitled".into());
        out.push(Chat { title, project: m.project.clone(), asks });
    }
    out
}

fn cut(text: &str, chars: usize) -> String {
    let mut s: String = text.chars().take(chars).collect();
    if text.chars().count() > chars {
        s.push('…');
    }
    s
}

/// The projects the chats are in, in order of first appearance, each with its label (P1, P2...).
fn labels(chats: &[Chat]) -> Vec<String> {
    let mut ids: Vec<String> = vec![];
    for c in chats {
        if let Some(p) = &c.project {
            if !ids.contains(p) {
                ids.push(p.clone());
            }
        }
    }
    ids
}

/// The message the model is sent: the instructions, the projects, the chats and the existing schedules.
pub fn message(chats: &[Chat], projects: &Projects, existing: &[Schedule]) -> String {
    let ids = labels(chats);
    let label = |id: &str| ids.iter().position(|x| x == id).map(|i| format!("P{}", i + 1)).unwrap_or_default();
    let name = |id: &str| {
        projects.projects.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_else(|| id.to_string())
    };
    let mut out = format!("{PROMPT}\n\n<projects>\n");
    for id in &ids {
        out.push_str(&format!("{}: {}\n", label(id), name(id)));
    }
    out.push_str("</projects>\n\n<chats>\n");
    for (n, c) in chats.iter().enumerate() {
        let p = c.project.as_deref().map(label).unwrap_or_else(|| "none".into());
        out.push_str(&format!("<chat n=\"{}\" title=\"{}\" project=\"{p}\">\n", n + 1, c.title.replace('"', "'")));
        for a in &c.asks {
            out.push_str(&format!("- {}\n", a.replace('\n', " ")));
        }
        out.push_str("</chat>\n");
    }
    out.push_str("</chats>\n\n<existing_schedules>\n");
    for s in existing.iter().filter(|s| s.bot.is_none()) {
        out.push_str(&format!("- {}: {}\n", s.name, cut(&s.instructions.replace('\n', " "), 200)));
    }
    out.push_str("</existing_schedules>");
    out
}

/// Read the model's answer: a suggestion, or None for NONE. The project label is turned back into its id; one the
/// chats don't have means no project.
pub fn parse(answer: &str, chats: &[Chat]) -> Result<Option<Suggestion>, String> {
    let t = answer.trim();
    let (Some(a), Some(b)) = (t.find('{'), t.rfind('}')) else {
        return if t.trim_matches(|c: char| !c.is_alphanumeric()).eq_ignore_ascii_case("none") {
            Ok(None)
        } else {
            Err("the model's suggestion couldn't be read".into())
        };
    };
    let v: Value =
        serde_json::from_str(&t[a..=b]).map_err(|_| "the model's suggestion couldn't be read".to_string())?;
    let (name, instructions, when, _) = crate::routines::checked(&v)?;
    if matches!(when, Recurrence::Interval { .. }) {
        return Err("the model suggested a cadence the dialog can't show".into());
    }
    let name: String = name.chars().take(100).collect();
    let description: String =
        v.get("description").and_then(Value::as_str).unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    let ids = labels(chats);
    let project = v
        .get("project")
        .and_then(Value::as_str)
        .map(|l| l.trim().trim_start_matches(['P', 'p']))
        .and_then(|n| n.parse::<usize>().ok())
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| ids.get(i).cloned());
    Ok(Some(Suggestion { name, description: description.chars().take(300).collect(), instructions, project, when }))
}

/// Ask the model for a suggestion. Returns it (None when it saw nothing worth scheduling) and the call's usage.
pub fn recommend(
    provider: &dyn Provider,
    config: &leeway_core::Config,
    chats: &[Chat],
    projects: &Projects,
    existing: &[Schedule],
) -> Result<(Option<Suggestion>, Usage), ProviderError> {
    let ask = vec![Item::user_text(message(chats, projects, existing))];
    let mut cfg = config.clone();
    cfg.stream = false;
    cfg.max_output_tokens = Some(cfg.max_output_tokens.map_or(2048, |m| m.min(2048)));
    let req = Request { system: SYSTEM, items: &ask, tools: &[], config: &cfg, session_id: "schedule-recommend" };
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
    let found = parse(&text, chats).map_err(ProviderError::Other)?;
    Ok((found, resp.usage))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chats() -> Vec<Chat> {
        vec![
            Chat {
                title: "Triage issues".into(),
                project: Some("p-a".into()),
                asks: vec!["Label the new issues".into()],
            },
            Chat { title: "Notes".into(), project: None, asks: vec!["Write a note".into()] },
            Chat { title: "Deps".into(), project: Some("p-b".into()), asks: vec!["Update the deps".into()] },
        ]
    }

    #[test]
    fn an_answer_becomes_a_suggestion_with_the_project_s_id() {
        let a = r#"Here you go: {"name":"Morning triage","description":"Labels new issues","instructions":"Label the issues opened since yesterday.","project":"P2","when":{"every":"weekly","days":["mon","thu"],"times":["09:30"]}}"#;
        let s = parse(a, &chats()).unwrap().unwrap();
        assert_eq!(s.name, "Morning triage");
        assert_eq!(s.project.as_deref(), Some("p-b"));
        assert_eq!(s.when, Recurrence::Weekly { days: vec!["mon".into(), "thu".into()], times: vec!["09:30".into()] });
    }

    #[test]
    fn none_an_unknown_project_and_bad_answers() {
        assert_eq!(parse("NONE", &chats()).unwrap(), None);
        assert_eq!(parse("  none. ", &chats()).unwrap(), None);
        let a = r#"{"name":"X","instructions":"Do it","project":"P9","when":{"every":"daily","times":["08:00"]}}"#;
        assert_eq!(parse(a, &chats()).unwrap().unwrap().project, None);
        let a = r#"{"name":"X","instructions":"Do it","project":"","when":{"every":"daily","times":["08:00"]}}"#;
        assert_eq!(parse(a, &chats()).unwrap().unwrap().project, None);
        assert!(parse("I think you should run tests daily", &chats()).is_err());
        assert!(
            parse(r#"{"name":"","instructions":"x","when":{"every":"daily","times":["08:00"]}}"#, &chats()).is_err()
        );
        assert!(parse(r#"{"name":"X","instructions":"x","when":{"every":"interval","minutes":60}}"#, &chats()).is_err());
    }

    #[test]
    fn the_message_labels_projects_and_lists_existing_schedules() {
        let projects: Projects = serde_json::from_value(serde_json::json!({"projects": [
            {"id": "p-a", "name": "Alpha", "workdir": {"kind": "local", "path": "/a"}, "created": 0.0, "updated": 0.0},
            {"id": "p-b", "name": "Beta", "workdir": {"kind": "local", "path": "/b"}, "created": 0.0, "updated": 0.0}
        ]}))
        .unwrap();
        let m = message(&chats(), &projects, &[]);
        assert!(m.contains("P1: Alpha\nP2: Beta"));
        assert!(m.contains("title=\"Deps\" project=\"P2\""));
        assert!(m.contains("title=\"Notes\" project=\"none\""));
        assert!(m.contains("- Label the new issues"));
    }

    #[test]
    fn recent_chats_leave_out_runs_threads_bots_and_empty_chats() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let projects: Projects = serde_json::from_value(serde_json::json!({"projects": [
            {"id": "p-a", "name": "Alpha", "workdir": {"kind": "local", "path": "/a"}, "created": 0.0, "updated": 0.0},
            {"id": "p-bot", "name": "Bot", "kind": "bot", "workdir": {"kind": "local", "path": "/b"}, "created": 0.0, "updated": 0.0}
        ]}))
        .unwrap();
        let make = |title: &str, project: Option<&str>, f: &dyn Fn(&mut leeway_core::session::Meta), said: &[&str]| {
            let s = Session::create(root, Path::new("/a"), &leeway_core::Config::default()).unwrap();
            let mut m = s.load_meta().unwrap();
            m.title = Some(title.into());
            m.project = project.map(str::to_string);
            f(&mut m);
            s.save_meta(&m).unwrap();
            let mut items: Vec<Item> = said.iter().map(|t| Item::user_text(*t)).collect();
            items.push(Item::Assistant { text: "Done.".into() });
            std::fs::write(s.transcript_path(), serde_json::to_vec(&serde_json::json!({"items": items})).unwrap())
                .unwrap();
        };
        make("Mine", Some("p-a"), &|_| {}, &["Fix the build", "Run the tests"]);
        make("Loose", None, &|_| {}, &["Write a note"]);
        make("Run", Some("p-a"), &|m| m.schedule = Some("sch-1".into()), &["Scheduled"]);
        make("Thread", Some("p-a"), &|m| m.thread_of = Some("x".into()), &["Thread work"]);
        make("Bot chat", Some("p-bot"), &|_| {}, &["Bot work"]);
        make("Empty", Some("p-a"), &|_| {}, &[]);
        let all = recent_chats(root, &projects, None);
        let mut titles: Vec<&str> = all.iter().map(|c| c.title.as_str()).collect();
        titles.sort();
        assert_eq!(titles, ["Loose", "Mine"]);
        let mine = recent_chats(root, &projects, Some("p-a"));
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].asks, ["Fix the build", "Run the tests"]);
    }

    #[test]
    fn a_call_returns_the_suggestion() {
        use leeway_core::testing::{reply, ScriptedProvider};
        let p = ScriptedProvider::new(vec![reply(
            r#"{"name":"Deps","instructions":"Update deps.","project":"P1","when":{"every":"monthly","days":[1],"times":["10:00"]}}"#,
        )]);
        let (s, _) = recommend(&p, &leeway_core::Config::default(), &chats(), &Projects::default(), &[]).unwrap();
        assert_eq!(s.unwrap().project.as_deref(), Some("p-a"));
        assert!(p.requests()[0][0].text().contains("Label the new issues"));
    }
}
