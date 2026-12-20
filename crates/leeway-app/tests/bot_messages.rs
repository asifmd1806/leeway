//! Bots working together: one bot sends another work with `message_bot`; it runs as a thread of the other bot's
//! chat, as that bot, and its answer comes back to the asking bot as a report. The primary bot is told it is.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::{Provider, ProviderError, Request, Response};
use leeway_core::testing::{call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Sends each bot's calls to its own script, and keeps the asking bot's system prompts.
#[derive(Clone)]
struct Router {
    atlas: ScriptedProvider,
    scout: ScriptedProvider,
    asked: ScriptedProvider,
    atlas_systems: Arc<Mutex<Vec<String>>>,
}

impl Provider for Router {
    fn name(&self) -> &str {
        "scripted"
    }
    fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError> {
        if req.system.contains("another of the person's bots, Atlas, asked for") {
            // Answer only once Atlas has said "I asked Scout." (its fourth call). Answering sooner, which a slow or
            // one-core machine can do, lets the report reach Atlas inside that same turn, so the turn that answers
            // with "Scout says…" never comes and the script falls out of step.
            let end = Instant::now() + Duration::from_secs(20);
            while self.atlas.requests().len() < 4 && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(10));
            }
            self.asked.complete(req)
        } else if req.system.contains("# You are Atlas") {
            self.atlas_systems.lock().unwrap().push(req.system.to_string());
            self.atlas.complete(req)
        } else {
            self.scout.complete(req)
        }
    }
}

fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn transcript(home: &Path, id: &str) -> String {
    std::fs::read_to_string(home.join("sessions").join(id).join("transcript.json")).unwrap_or_default()
}

#[test]
fn a_bot_sends_another_bot_work_and_hears_back() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("HOME", tmp.path());
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join("config.json"),
        r#"{"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":false}}"#,
    )
    .unwrap();

    let atlas = ScriptedProvider::new(vec![
        reply("Hi, I'm Atlas."),
        call("a1", "message_bot", json!({"bot": "Nobody", "message": "Hello?"})),
        call(
            "a2",
            "message_bot",
            json!({"bot": "scout", "message": "Find what our competitors charge.", "title": "Competitor prices"}),
        ),
        reply("I asked Scout."),
        reply("Scout says competitors charge $10."),
    ]);
    let scout = ScriptedProvider::new(vec![reply("Hi, I'm Scout.")]);
    let asked = ScriptedProvider::new(vec![reply("Competitors charge $10 a month.")]);
    let router =
        Router { atlas: atlas.clone(), scout: scout.clone(), asked: asked.clone(), atlas_systems: Arc::default() };
    let systems = router.atlas_systems.clone();
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = router.clone();
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    });
    let sink: Sink = Arc::new(|_: Value| {});
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| b.call(cmd, args);
    call("save_settings", json!({"settings": {"session": {"titles": false, "suggestions": false}}, "keys": {}}))
        .unwrap();

    let a = call("create_bot", json!({"name": "Atlas", "purpose": "Helps with anything."})).unwrap();
    let s = call("create_bot", json!({"name": "Scout", "purpose": "Watches competitors' pricing pages."})).unwrap();
    let (a_chat, s_chat) = (a["chat"].as_str().unwrap().to_string(), s["chat"].as_str().unwrap().to_string());
    eventually("both greetings", || {
        transcript(&home, &a_chat).contains("Atlas.") && transcript(&home, &s_chat).contains("Scout.")
    });
    eventually("the greetings to end", || call("running_sessions", json!({})).unwrap().as_array().unwrap().is_empty());

    // The first bot is the primary one, and there is always exactly one.
    assert_eq!((a["primary"].clone(), s["primary"].clone()), (json!(true), json!(false)));
    for name in ["Atlas", "Scout"] {
        call("update_bot", json!({"id": name, "permissions": "always_allow"})).unwrap();
    }
    call("update_bot", json!({"id": "Scout", "primary": true})).unwrap();
    assert_eq!(call("get_bot", json!({"id": "Atlas"})).unwrap()["primary"], false);
    assert!(call("update_bot", json!({"id": "Scout", "primary": false})).is_err());
    assert_eq!(call("update_bot", json!({"id": "Atlas", "primary": true})).unwrap()["primary"], true);
    assert_eq!(call("get_bot", json!({"id": "Scout"})).unwrap()["primary"], false);

    call("resume_session", json!({"id": a_chat})).unwrap();
    call("send_message", json!({"text": "What do our competitors charge?"})).unwrap();
    eventually("Scout's answer back in Atlas's chat", || {
        transcript(&home, &a_chat).contains("Scout says competitors charge $10.")
    });

    // Atlas is told it is the primary bot, and which bots it can send work to.
    let system = systems.lock().unwrap().last().cloned().unwrap();
    assert!(system.contains("You are the person's primary bot"), "{system}");
    assert!(system.contains("- Scout: Watches competitors' pricing pages."), "{system}");
    assert!(system.contains("message_bot"));

    // An unknown bot is an error naming the others; Scout gets the work as a thread of its own chat.
    let t = transcript(&home, &a_chat);
    assert!(t.contains("no bot named \\\"Nobody\\\"; the other bots are: Scout"), "{t}");
    let links: Value = serde_json::from_str(
        &std::fs::read_to_string(home.join("sessions").join(&s_chat).join(".state/threads.json")).unwrap(),
    )
    .unwrap();
    let thread = links["threads"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(links["threads"][0]["title"], "Atlas: Competitor prices");
    let meta: Value = serde_json::from_str(
        &std::fs::read_to_string(home.join("sessions").join(&thread).join(".state/meta.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(meta["asked_by"], json!({"session": a_chat, "from": "Atlas", "to": "Scout"}));
    assert_eq!(meta["project"], s["id"]);

    // The answer reached Atlas as a report from Scout, and woke it.
    assert!(
        t.contains(&format!(
            "[thread report] {thread} done Scout: Competitor prices\\nCompetitors charge $10 a month."
        )),
        "{t}"
    );
    // Scout's chat wasn't woken: it gets a note with its next turn.
    assert_eq!(scout.requests().len(), 1);
    let inbox = std::fs::read_to_string(home.join("sessions").join(&s_chat).join(".state/inbox.jsonl")).unwrap();
    assert!(inbox.contains("\"kind\":\"asked\""), "{inbox}");

    // The thread shows Atlas's request as from Atlas.
    eventually("the thread to end", || call("running_sessions", json!({})).unwrap().as_array().unwrap().is_empty());
    let shown = call("resume_session", json!({"id": thread})).unwrap();
    assert_eq!(
        shown["history"][0],
        json!({"kind": "from_parent", "text": "Find what our competitors charge.", "from": "Atlas"})
    );

    // Removing the primary bot makes another one it; with no bots, none is.
    call("remove_bot", json!({"id": "Atlas"})).unwrap();
    assert_eq!(call("get_bot", json!({"id": "Scout"})).unwrap()["primary"], true);
    call("remove_bot", json!({"id": "Scout"})).unwrap();
    assert_eq!(call("list_bots", json!({})).unwrap(), json!([]));
}
