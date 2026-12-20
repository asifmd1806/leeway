//! Bots on different computers sending each other work: a bot on this computer and a bot on an SSH host reach each
//! other through the app, both ways, and follow-ups go to the same thread. A bot asking one on a host that isn't
//! connected hears so at once.
//!
//! The host is this test program run again as a relay (`serve_as_host`), with its own Leeway folder.
#![allow(clippy::unwrap_used)]

use leeway_app::relay;
use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::bot_mail::Request as Work;
use leeway_core::plugin::Registry;
use leeway_core::provider::{Provider, ProviderError, Request, Response};
use leeway_core::testing::{call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// One computer's model: the threads doing work another bot asked for get `asked`, the bot's own chat `own`.
#[derive(Clone)]
struct Router {
    asker: String,
    asked: ScriptedProvider,
    own: ScriptedProvider,
    /// The asking bot's computer, and what its chat says once its turn has ended. The thread answers only then, so
    /// the report wakes the chat for a turn of its own rather than landing inside the turn that asked.
    asker_home: PathBuf,
    asker_said: String,
}

impl Provider for Router {
    fn name(&self) -> &str {
        "scripted"
    }
    fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError> {
        if req.system.contains(&format!("another of the person's bots, {}, asked for", self.asker)) {
            let end = Instant::now() + Duration::from_secs(20);
            while !any_transcript_has(&self.asker_home, &self.asker_said) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
            std::thread::sleep(Duration::from_millis(200));
            self.asked.complete(req)
        } else {
            self.own.complete(req)
        }
    }
}

fn registry(router: Router) -> BaseRegistry {
    Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = router.clone();
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    })
}

fn plugins() -> Vec<PluginInfo> {
    vec![PluginInfo { name: "none".into(), description: String::new() }]
}

fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(90);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn transcript(home: &Path, id: &str) -> String {
    std::fs::read_to_string(home.join("sessions").join(id).join("transcript.json")).unwrap_or_default()
}

fn any_transcript_has(home: &Path, text: &str) -> bool {
    let Ok(dirs) = std::fs::read_dir(home.join("sessions")) else {
        return false;
    };
    dirs.flatten().any(|d| std::fs::read_to_string(d.path().join("transcript.json")).is_ok_and(|t| t.contains(text)))
}

fn json_file(path: PathBuf) -> Value {
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).unwrap()
}

/// The host's side: a relay on standard input and output, with Scout's model. Does nothing unless
/// `bots_reach_each_other_across_computers` started it.
#[test]
fn serve_as_host() {
    let (Ok(home), Ok(desktop)) =
        (std::env::var("LEEWAY_TEST_ACROSS_HOST_HOME"), std::env::var("LEEWAY_TEST_ACROSS_DESKTOP_HOME"))
    else {
        return;
    };
    std::env::set_var("LEEWAY_HOME", &home);
    let router = Router {
        asker: "Ledger".into(),
        asked: ScriptedProvider::new(vec![reply("Globex charges $35."), reply("Still $35, and Initech charges $30.")]),
        own: ScriptedProvider::new(vec![
            reply("Hi, I'm Scout."),
            call("s1", "message_bot", json!({"bot": "Ledger", "message": "Do the books balance?", "title": "Books"})),
            reply("I asked Ledger."),
            reply("Ledger says the books balance."),
        ]),
        asker_home: PathBuf::from(desktop),
        asker_said: "I asked Scout.".into(),
    };
    println!();
    let out = relay::output(Box::new(std::io::stdout()));
    let events = out.clone();
    let sink: Sink = Arc::new(move |v: Value| {
        if let Ok(mut w) = events.lock() {
            let _ = writeln!(w, "{}", json!({ "event": v }));
            let _ = w.flush();
        }
    });
    let backend = Arc::new(Backend::new(registry(router), plugins(), sink));
    relay::serve_with(backend, Box::new(BufReader::new(std::io::stdin())), out);
}

#[test]
fn bots_reach_each_other_across_computers() {
    let tmp = tempfile::tempdir().unwrap();
    let here = tmp.path().join("here");
    let there = tmp.path().join("there");
    for d in [&here, &there] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::env::set_var("LEEWAY_HOME", &here);
    std::env::set_var("HOME", tmp.path());
    std::fs::write(
        here.join("config.json"),
        r#"{"provider":"scripted","model":"m","undo_files":false,"sandbox":{"enabled":false}}"#,
    )
    .unwrap();
    let ledger_model = ScriptedProvider::new(vec![
        reply("Hi, I'm Ledger."),
        call(
            "l1",
            "message_bot",
            json!({"bot": "Scout", "message": "What does Globex charge?", "title": "Globex price"}),
        ),
        reply("I asked Scout."),
        reply("Scout says Globex charges $35."),
        reply("Scout adds that Initech charges $30."),
        call("l2", "message_bot", json!({"bot": "Scout", "message": "Any change at Globex?"})),
        reply("Scout's computer isn't connected."),
    ]);
    let router = Router {
        asker: "Scout".into(),
        asked: ScriptedProvider::new(vec![reply("The books balance.")]),
        own: ledger_model.clone(),
        asker_home: there.clone(),
        asker_said: "I asked Ledger.".into(),
    };
    let sink: Sink = Arc::new(|_| {});
    let backend = Backend::new(registry(router), plugins(), sink);
    let call = |cmd: &str, args: Value| backend.call(cmd, args);
    call("save_settings", json!({"settings": {"session": {"titles": false, "suggestions": false}}, "keys": {}}))
        .unwrap();

    let ledger = call("create_bot", json!({"name": "Ledger", "purpose": "Keeps the books."})).unwrap();
    let ledger_chat = ledger["chat"].as_str().unwrap().to_string();
    eventually("Ledger's greeting", || transcript(&here, &ledger_chat).contains("Ledger."));

    let mut host = Command::new(std::env::current_exe().unwrap());
    host.args(["serve_as_host", "--exact", "--nocapture", "--test-threads=1"])
        .env("LEEWAY_TEST_ACROSS_HOST_HOME", &there)
        .env("LEEWAY_TEST_ACROSS_DESKTOP_HOME", &here)
        .env("LEEWAY_HOME", &there);
    backend.remote_hosts().adopt("testbox", host).unwrap();
    let scout = call(
        "create_bot",
        json!({"name": "Scout", "purpose": "Watches pricing pages.",
        "workdir": {"kind": "ssh", "host": "testbox", "path": ""}}),
    )
    .unwrap();
    let scout_chat = scout["chat"].as_str().unwrap().to_string();
    eventually("Scout's greeting on the host", || transcript(&there, &scout_chat).contains("Scout."));
    eventually("the greetings to end", || call("running_sessions", json!({})).unwrap().as_array().unwrap().is_empty());
    for name in ["Ledger", "Scout"] {
        call("update_bot", json!({"id": name, "permissions": "always_allow"})).unwrap();
    }
    let relay = backend.remote_hosts().relay("testbox").unwrap();
    let theirs = relay.call("list_bots", json!({}), Duration::from_secs(10)).unwrap();
    let scout_there = theirs[0]["id"].as_str().unwrap().to_string();
    eventually("the host's copy to know Ledger", || {
        json_file(there.join("projects").join(&scout_there).join("bot.json"))["roster"][0]["name"] == "Ledger"
    });
    backend.start_scheduler("app");

    // Ledger, on this computer, sends Scout work; it runs on the host as a thread of Scout's chat, and the answer
    // comes back to Ledger as a report.
    call("resume_session", json!({"id": ledger_chat})).unwrap();
    call("send_message", json!({"text": "What does Globex charge?"})).unwrap();
    eventually("Scout's answer back in Ledger's chat", || {
        transcript(&here, &ledger_chat).contains("Scout says Globex charges $35.")
    });
    let links = json_file(there.join("sessions").join(&scout_chat).join(".state/threads.json"));
    let thread = links["threads"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(links["threads"][0]["title"], "Ledger: Globex price");
    let meta = json_file(there.join("sessions").join(&thread).join(".state/meta.json"));
    assert_eq!(meta["asked_by"]["route"], json!({"session": ledger_chat}), "{meta}");
    // Ledger knows the work by the thread's own id, and the window opens it there.
    let t = transcript(&here, &ledger_chat);
    assert!(t.contains(&format!("as thread {thread}")), "{t}");
    assert!(t.contains(&format!("[thread report] {thread} done Scout: Globex price\\nGlobex charges $35.")), "{t}");
    let shown = call("read_session", json!({"id": thread})).unwrap();
    assert!(shown.to_string().contains("What does Globex charge?"), "{shown}");

    // A follow-up with the same ticket goes to the same thread there.
    eventually("Ledger's turn to end", || call("running_sessions", json!({})).unwrap().as_array().unwrap().is_empty());
    let post = leeway_app::bot_post::running().unwrap();
    let more = Work {
        ticket: thread.clone(),
        follow: true,
        from: "Ledger".into(),
        session: ledger_chat.clone(),
        to: "Scout".into(),
        message: "And Initech?".into(),
        title: String::new(),
    };
    assert_eq!(post.route(&more, None).unwrap(), thread);
    eventually("the follow-up's answer", || transcript(&here, &ledger_chat).contains("Initech charges $30."));
    let links = json_file(there.join("sessions").join(&scout_chat).join(".state/threads.json"));
    assert_eq!(links["threads"].as_array().unwrap().len(), 1, "{links}");

    // Scout, on the host, sends Ledger work; it runs here as a thread of Ledger's chat, and the answer goes back to
    // Scout's chat on the host.
    eventually("Ledger's turn to end", || call("running_sessions", json!({})).unwrap().as_array().unwrap().is_empty());
    call("resume_session", json!({"id": scout_chat})).unwrap();
    call("send_message", json!({"text": "Ask Ledger whether the books balance."})).unwrap();
    eventually("Ledger's answer back in Scout's chat", || {
        transcript(&there, &scout_chat).contains("Ledger says the books balance.")
    });
    let links = json_file(here.join("sessions").join(&ledger_chat).join(".state/threads.json"));
    assert_eq!(links["threads"][0]["title"], "Scout: Books");
    let mine = links["threads"][0]["id"].as_str().unwrap().to_string();
    let meta = json_file(here.join("sessions").join(&mine).join(".state/meta.json"));
    assert_eq!(meta["asked_by"]["route"], json!({"machine": "testbox", "session": scout_chat}), "{meta}");
    assert!(transcript(&there, &scout_chat).contains("done Ledger: Books\\nThe books balance."));

    // With the host not connected, Ledger hears at once that nothing was sent.
    eventually("the turns to end", || call("running_sessions", json!({})).unwrap().as_array().unwrap().is_empty());
    backend.remote_hosts().stop("testbox");
    eventually("the host to go", || backend.remote_hosts().relay("testbox").is_none());
    call("resume_session", json!({"id": ledger_chat})).unwrap();
    call("send_message", json!({"text": "Ask Scout about Globex again."})).unwrap();
    eventually("Ledger's reply", || transcript(&here, &ledger_chat).contains("Scout's computer isn't connected."));
    let t = transcript(&here, &ledger_chat);
    assert!(t.contains("Scout runs on testbox, which isn't connected now, so nothing was sent"), "{t}");
}
