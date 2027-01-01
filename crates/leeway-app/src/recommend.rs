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
use leeway_core::space::Spaces;
use leeway_prompts::{context, render};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;

/// The most chats read.
pub const MAX_CHATS: usize = 12;
/// The most of the person's messages read from one chat, and the most characters of each.
const MESSAGES_PER_CHAT: usize = 4;
const MESSAGE_CHARS: usize = 500;

/// One recent chat, as the model reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Chat {
    pub title: String,
    /// The project's id, if it has one.
    pub space: Option<String>,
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
    pub space: Option<String>,
    pub when: Recurrence,
}

/// The newest chats the person started, in `project` when given: not scheduled runs, threads, bots' chats or
/// archived chats, and only those with a message from the person.
pub fn recent_chats(root: &Path, projects: &Projects, spaces: &Spaces, space: Option<&str>) -> Vec<Chat> {
    let usable = |id: &str| spaces.get(id).is_some_and(|p| !p.archived && p.workdir.is_local());
    let mut out = vec![];
    for (s, m) in Session::list(root) {
        if out.len() >= MAX_CHATS {
            break;
        }
        if m.project.is_some()
            || m.schedule.is_some()
            || m.thread_of.is_some()
            || projects.is_archived(&m.session_id)
            || spaces.is_archived(&m.session_id)
        {
            continue;
        }
        if let Some(p) = space {
            if m.space.as_deref() != Some(p) {
                continue;
            }
        }
        if m.space.as_deref().is_some_and(|p| !usable(p)) {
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
        out.push(Chat { title, space: m.space.clone(), asks });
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
        if let Some(p) = &c.space {
            if !ids.contains(p) {
                ids.push(p.clone());
            }
        }
    }
    ids
}

/// The message the model is sent (`prompts/helpers/recommend-schedules.md.jinja`): the instructions, the projects, the chats
/// and the existing schedules.
pub fn message(chats: &[Chat], spaces: &Spaces, existing: &[Schedule]) -> String {
    let ids = labels(chats);
    let label = |id: &str| ids.iter().position(|x| x == id).map(|i| format!("P{}", i + 1)).unwrap_or_default();
    let name = |id: &str| spaces.get(id).map(|p| p.name.clone()).unwrap_or_else(|| id.to_string());
    let projects: Vec<leeway_prompts::Value> =
        ids.iter().map(|id| context! { label => label(id), name => name(id) }).collect();
    let chats: Vec<leeway_prompts::Value> = chats
        .iter()
        .enumerate()
        .map(|(n, c)| {
            context! {
                n => n + 1,
                title => c.title.replace('"', "'"),
                project => c.space.as_deref().map(label).unwrap_or_else(|| "none".into()),
                asks => c.asks.iter().map(|a| a.replace('\n', " ")).collect::<Vec<_>>(),
            }
        })
        .collect();
    let existing: Vec<leeway_prompts::Value> = existing
        .iter()
        .filter(|s| s.bot.is_none() && s.project.is_none() && s.space.as_ref().is_none_or(|id| ids.contains(id)))
        .map(|s| context! { name => &s.name, instructions => cut(&s.instructions.replace('\n', " "), 200) })
        .collect();
    render("helpers/recommend-schedules.md.jinja", context! { projects, chats, existing })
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
    let space = v
        .get("project")
        .and_then(Value::as_str)
        .map(|l| l.trim().trim_start_matches(['P', 'p']))
        .and_then(|n| n.parse::<usize>().ok())
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| ids.get(i).cloned());
    Ok(Some(Suggestion { name, description: description.chars().take(300).collect(), instructions, space, when }))
}

/// Ask the model for a suggestion. Returns it (None when it saw nothing worth scheduling) and the call's usage.
pub fn recommend(
    provider: &dyn Provider,
    config: &leeway_core::Config,
    chats: &[Chat],
    spaces: &Spaces,
    existing: &[Schedule],
) -> Result<(Option<Suggestion>, Usage), ProviderError> {
    let ask = vec![Item::user_text(message(chats, spaces, existing))];
    let mut cfg = config.clone();
    cfg.stream = false;
    cfg.max_output_tokens = Some(cfg.max_output_tokens.map_or(2048, |m| m.min(2048)));
    let system = render("helpers/recommend-schedules-system.md.jinja", ());
    let req = Request { system: &system, items: &ask, tools: &[], config: &cfg, session_id: "schedule-recommend" };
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
                space: Some("space-a".into()),
                asks: vec!["Label the new issues".into()],
            },
            Chat { title: "Notes".into(), space: None, asks: vec!["Write a note".into()] },
            Chat { title: "Deps".into(), space: Some("space-b".into()), asks: vec!["Update the deps".into()] },
        ]
    }

    #[test]
    fn an_answer_becomes_a_suggestion_with_the_project_s_id() {
        let a = r#"Here you go: {"name":"Morning triage","description":"Labels new issues","instructions":"Label the issues opened since yesterday.","project":"P2","when":{"every":"weekly","days":["mon","thu"],"times":["09:30"]}}"#;
        let s = parse(a, &chats()).unwrap().unwrap();
        assert_eq!(s.name, "Morning triage");
        assert_eq!(s.space.as_deref(), Some("space-b"));
        assert_eq!(s.when, Recurrence::Weekly { days: vec!["mon".into(), "thu".into()], times: vec!["09:30".into()] });
    }

    #[test]
    fn none_an_unknown_project_and_bad_answers() {
        assert_eq!(parse("NONE", &chats()).unwrap(), None);
        assert_eq!(parse("  none. ", &chats()).unwrap(), None);
        let a = r#"{"name":"X","instructions":"Do it","project":"P9","when":{"every":"daily","times":["08:00"]}}"#;
        assert_eq!(parse(a, &chats()).unwrap().unwrap().space, None);
        let a = r#"{"name":"X","instructions":"Do it","project":"","when":{"every":"daily","times":["08:00"]}}"#;
        assert_eq!(parse(a, &chats()).unwrap().unwrap().space, None);
        assert!(parse("I think you should run tests daily", &chats()).is_err());
        assert!(
            parse(r#"{"name":"","instructions":"x","when":{"every":"daily","times":["08:00"]}}"#, &chats()).is_err()
        );
        assert!(parse(r#"{"name":"X","instructions":"x","when":{"every":"interval","minutes":60}}"#, &chats()).is_err());
    }

    #[test]
    fn the_message_labels_projects_and_lists_existing_schedules() {
        let spaces: Spaces = serde_json::from_value(serde_json::json!({"spaces": [
            {"id": "space-a", "name": "Alpha", "workdir": {"kind": "local", "path": "/a"}, "created": 0.0, "updated": 0.0},
            {"id": "space-b", "name": "Beta", "workdir": {"kind": "local", "path": "/b"}, "created": 0.0, "updated": 0.0}
        ]}))
        .unwrap();
        let m = message(&chats(), &spaces, &[]);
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
        let spaces: Spaces = serde_json::from_value(serde_json::json!({"spaces": [
            {"id":"space-a","name":"Alpha","workdir":{"kind":"local","path":"/a"},"created":0.0,"updated":0.0}
        ]}))
        .unwrap();
        let make = |title: &str, project: Option<&str>, f: &dyn Fn(&mut leeway_core::session::Meta), said: &[&str]| {
            let s = Session::create(root, Path::new("/a"), &leeway_core::Config::default()).unwrap();
            let mut m = s.load_meta().unwrap();
            m.title = Some(title.into());
            m.space = project.filter(|id| id.starts_with("space-")).map(str::to_string);
            m.project = project.filter(|id| !id.starts_with("space-")).map(str::to_string);
            f(&mut m);
            s.save_meta(&m).unwrap();
            let mut items: Vec<Item> = said.iter().map(|t| Item::user_text(*t)).collect();
            items.push(Item::Assistant { text: "Done.".into() });
            std::fs::write(s.transcript_path(), serde_json::to_vec(&serde_json::json!({"items": items})).unwrap())
                .unwrap();
        };
        make("Mine", Some("space-a"), &|_| {}, &["Fix the build", "Run the tests"]);
        make("Loose", None, &|_| {}, &["Write a note"]);
        make("Run", Some("space-a"), &|m| m.schedule = Some("sch-1".into()), &["Scheduled"]);
        make("Thread", Some("space-a"), &|m| m.thread_of = Some("x".into()), &["Thread work"]);
        make("Bot chat", Some("p-bot"), &|_| {}, &["Bot work"]);
        make("Empty", Some("space-a"), &|_| {}, &[]);
        make("Legacy", Some("p-a"), &|_| {}, &["Old project"]);
        let all = recent_chats(root, &projects, &spaces, None);
        let mut titles: Vec<&str> = all.iter().map(|c| c.title.as_str()).collect();
        titles.sort();
        assert_eq!(titles, ["Loose", "Mine"]);
        let mine = recent_chats(root, &projects, &spaces, Some("space-a"));
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].asks, ["Fix the build", "Run the tests"]);
    }

    #[test]
    fn a_call_returns_the_suggestion() {
        use leeway_core::testing::{reply, ScriptedProvider};
        let p = ScriptedProvider::new(vec![reply(
            r#"{"name":"Deps","instructions":"Update deps.","project":"P1","when":{"every":"monthly","days":[1],"times":["10:00"]}}"#,
        )]);
        let (s, _) = recommend(&p, &leeway_core::Config::default(), &chats(), &Spaces::default(), &[]).unwrap();
        assert_eq!(s.unwrap().space.as_deref(), Some("space-a"));
        assert!(p.requests()[0][0].text().contains("Label the new issues"));
    }
}
