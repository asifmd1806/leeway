//! A change to the sandbox setting reaches a running chat: the next command runs under the new setting, and the
//! model is told it changed, so a chat that saw commands blocked knows it may try them again. In its own test binary
//! because it sets `LEEWAY_HOME`, where the setting lives.
#![allow(clippy::unwrap_used)]

use leeway_core::agent::SANDBOX_CHANGED;
use leeway_core::item::Item;
use leeway_core::plugin::Registry;
use leeway_core::session::Session;
use leeway_core::testing::{call, reply, ScriptedProvider};
use leeway_core::{Agent, Config};
use serde_json::json;

/// Whether the bash tool is offered with `outside_sandbox`, the way to ask to leave the sandbox.
fn can_ask_to_leave(a: &Agent) -> bool {
    let bash = a.tool_specs().into_iter().find(|t| t.name == "bash").expect("bash is offered");
    bash.parameters["properties"].get("outside_sandbox").is_some()
}

fn notes(req: &[Item]) -> Vec<String> {
    req.iter()
        .filter_map(|i| match i {
            Item::Note { text } if text.starts_with(SANDBOX_CHANGED) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn turning_the_sandbox_off_mid_chat_reaches_the_chat() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    std::env::set_var("LEEWAY_HOME", &home);
    let set = |sandbox: serde_json::Value| {
        std::fs::write(home.join("config.json"), json!({"sandbox": sandbox}).to_string()).unwrap();
    };
    set(json!({"enabled": true, "preset": "custom", "filesystem": {"write": ["{workdir}", "{session_tmp}"]}}));

    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("x.txt");
    let write_outside = json!({"command": format!("echo b > {}", target.display()), "description": "test"});
    let cfg = Config::layered(&[json!({"status_line": false})]).unwrap();
    let session = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let p = ScriptedProvider::new(vec![
        reply("hi"),
        call("c1", "bash", write_outside),
        reply("done"),
        reply("still off"),
        reply("on again"),
    ]);
    let reg = Registry::core(&cfg, &work);
    let mut a = Agent::with_provider(cfg, session, reg, Box::new(p.clone())).unwrap();

    // The chat starts with the sandbox on, and is told so once, in its context.
    a.submit("hello", vec![]).unwrap();
    let first = p.requests()[0][0].text();
    assert!(first.contains("\nsandbox: Commands run in a sandbox"), "{first}");
    assert!(notes(&p.requests()[0]).is_empty());
    assert!(can_ask_to_leave(&a));

    // Turned off in Settings while the chat is open: the model hears it before its next call, and the command runs
    // without the sandbox.
    set(json!({"enabled": false, "preset": "custom"}));
    a.submit("write it", vec![]).unwrap();
    let reqs = p.requests();
    let n = notes(&reqs[1]);
    assert_eq!(n.len(), 1, "{n:?}");
    assert!(n[0].contains("no longer run in a sandbox") && n[0].contains("\nsandbox: off."), "{}", n[0]);
    assert!(n[0].contains("don't ask the person about the sandbox"), "{}", n[0]);
    // With nothing to leave, there is nothing to ask about.
    assert!(!can_ask_to_leave(&a));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "b\n", "the command ran outside the sandbox");
    // Said once, not before every call.
    assert_eq!(notes(&reqs[2]).len(), 1);
    a.submit("again", vec![]).unwrap();
    assert_eq!(notes(&p.requests()[3]).len(), 1);

    // Turned on again: the model hears what holds now.
    set(json!({"enabled": true, "preset": "read-only"}));
    a.submit("and now", vec![]).unwrap();
    let n = notes(&p.requests()[4]);
    assert_eq!(n.len(), 2, "{n:?}");
    assert!(n[1].contains("\nsandbox: Commands run in a sandbox (") && n[1].contains("the network is off"), "{}", n[1]);
    assert!(can_ask_to_leave(&a));

    // On, but set so commands never leave it: no way to ask either.
    set(json!({"enabled": true, "preset": "read-only", "escape": "never"}));
    assert!(!can_ask_to_leave(&a));
}
