//! Settings, slash commands and real worker registries share the default skills, without granting
//! standalone sessions the owner-scoped browser command. All model responses are synthetic.
#![allow(clippy::unwrap_used)]

use leeway_app::{standard_registry, Backend, BaseRegistry, Sink};
use leeway_core::provider::Provider;
use leeway_core::testing::{call as tool_call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

#[test]
fn default_interaction_skills_are_visible_and_owned_browser_capability_stays_scoped() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let work = tmp.path().join("work");
    let space_work = tmp.path().join("space");
    for dir in [&home, &work, &space_work] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::write(
        home.join("config.json"),
        r#"{"provider":"scripted","model":"m","tool_search_model":"off","undo_files":false,"sandbox":{"enabled":false}}"#,
    )
    .unwrap();
    let provider = ScriptedProvider::new(vec![
        tool_call("desktop", "load_skill", json!({"name":"computer-use"})),
        reply("Desktop capability checked."),
        tool_call("browser", "load_skill", json!({"name":"browser"})),
        reply("Browser capability checked."),
        tool_call("override", "load_skill", json!({"name":"browser"})),
        reply("Workspace policy loaded."),
        tool_call("detached", "load_skill", json!({"name":"browser"})),
        reply("No optional resources now."),
    ]);
    let p = provider.clone();
    let base = standard_registry(Vec::new);
    let registry: BaseRegistry = Arc::new(move |config, cwd, purpose| {
        let mut r = base(config, cwd, purpose)?;
        let p = p.clone();
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(p.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    });
    let (tx, rx) = mpsc::channel::<Value>();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    let backend = Backend::new(registry, vec![], sink);
    let call = |cmd: &str, args: Value| backend.call(cmd, args);
    call(
        "save_settings",
        json!({"settings":{"permissions":"bypass","session":{"titles":false,"suggestions":false}},"keys":{}}),
    )
    .unwrap();
    call("new_session", json!({"workdir":work})).unwrap();
    let settings = call("list_skills", json!({})).unwrap();
    let slash = call("slash_commands", json!({})).unwrap();
    for name in ["browser", "computer-use"] {
        for rows in [&settings["skills"], &slash] {
            let matches: Vec<_> = rows.as_array().unwrap().iter().filter(|r| r["name"] == name).collect();
            assert_eq!(matches.len(), 1, "{rows}");
            assert_eq!(matches[0]["kind"], "builtin");
        }
    }
    let turn = |message: &str| {
        call("send_message", json!({"text":message})).unwrap();
        loop {
            let event = rx.recv_timeout(Duration::from_secs(30)).expect("turn events");
            if event["kind"] == "turn_end" {
                assert_eq!(event["ok"], true, "{event}");
                break;
            }
            assert_ne!(event["kind"], "error", "{event}");
        }
    };
    turn("Inspect desktop capability");
    let requests = provider.requests();
    let first = requests[0].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    let last = requests[1].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    assert!(!first.contains("Browser: the `browser` command"), "standalone received browser environment");
    assert!(last.contains("does not ship a general desktop screenshot"), "{last}");

    let project =
        call("create_project", json!({"name":"Project","workdir":{"kind":"local","path":work},"sources":[]})).unwrap();
    call("new_session", json!({"project":project["id"],"workdir":""})).unwrap();
    turn("Inspect browser capability");
    let requests = provider.requests();
    let first = requests[2].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    let last = requests[3].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    assert!(first.contains("Browser: the `browser` command"), "{first}");
    assert!(last.contains("Observe → plan → act → verify"), "{last}");
    assert!(last.contains("Skill browser (built-in)"), "{last}");

    // A broken machine-wide directory plugin would fail an unscoped provider probe.
    // The Space creation, model picker, live worker and slash commands must all omit it.
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","tool_search_model":"off","undo_files":false,"sandbox":{"enabled":false},"plugins":["not-installed-unselected"],"mcp_servers":{"unselected":{"command":"never-start"}},"hooks":{"pre_tool":[]}}"#).unwrap();
    let local = space_work.join(".leeway/skills/browser");
    std::fs::create_dir_all(&local).unwrap();
    std::fs::write(
        local.join("SKILL.md"),
        "---\nname: browser\ndescription: Space browser policy\n---\nUse the Space's chosen policy.",
    )
    .unwrap();
    let space = call(
        "create_space_with_resources",
        json!({"draft":{"name":"Space","workdir":{"kind":"local","path":space_work}},"plugins":[]}),
    )
    .unwrap();
    call("new_session", json!({"space":space["id"],"workdir":""})).unwrap();
    assert!(call("session_model_choices", json!({})).is_ok());
    let slash = call("slash_commands", json!({})).unwrap();
    assert!(!slash.as_array().unwrap().iter().any(|r| ["browser", "computer-use"].contains(&r["name"].as_str().unwrap_or(""))), "{slash}");
    let catalog = call("space_resource_inventory", json!({"id":space["id"]})).unwrap();
    let reference = catalog["skills"].as_array().unwrap().iter()
        .find(|r| r["name"] == "browser" && r["kind"] == "project").unwrap()["selection"].clone();
    assert_eq!(catalog["selected_skills"], json!([]));
    // The pending chat was created before explicit selection. Its first turn must use the new selection.
    call("update_space_resources", json!({"id":space["id"],"skills":[reference],"plugins":[]})).unwrap();
    let slash = call("slash_commands", json!({})).unwrap();
    let matches: Vec<_> = slash.as_array().unwrap().iter().filter(|r| r["name"] == "browser").collect();
    assert_eq!(matches.len(), 1, "{slash}");
    assert_eq!(matches[0]["kind"], "project");
    turn("Review the Space browser policy");
    let requests = provider.requests();
    let first = requests[4].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    let last = requests[5].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
    assert!(first.contains("Browser: the `browser` command"), "{first}");
    assert!(last.contains("Use the Space's chosen policy.") && !last.contains("Skill browser (built-in)"), "{last}");
    // A retained idle worker must actually rebind after detachment, not just hide the skill from UI.
    for _ in 0..100 {
        if call("update_space_resources", json!({"id":space["id"],"skills":[],"plugins":[]})).is_ok() { break; }
        std::thread::sleep(Duration::from_millis(20));
    }
    let fresh = call("space_resource_inventory", json!({"id":space["id"]})).unwrap();
    assert_eq!(fresh["selected_skills"], json!([]));
    let slash = call("slash_commands", json!({})).unwrap();
    assert!(!slash.as_array().unwrap().iter().any(|r| r["name"] == "browser"));
    turn("Continue without any optional resources");
    let requests = provider.requests();
    // Previous tool results remain in the transcript. The detached skill call itself
    // must fail and the real request config must no longer contain the attached ref.
    let result = requests[7].iter().find_map(|i| match i {
        leeway_core::item::Item::ToolResult { call_id, output, .. } if call_id == "detached" => Some(output),
        _ => None,
    }).unwrap();
    assert!(!result.contains("Use the Space's chosen policy."), "{result}");
    let cfg = provider.configs.lock().unwrap();
    assert!(cfg[6].space_skills.is_empty() && cfg[7].space_skills.is_empty());
}
