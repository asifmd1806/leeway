//! Person-authored channel histories and reply threads use the same persistent backend as the window.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn channels_and_threads_are_persistent_and_dispatch_only_explicit_tasks() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("HOME", tmp.path());
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let model = ScriptedProvider::new(vec![
        reply("Hello"),
        reply("Second hello"),
        reply("Channel result: primary sources reviewed."),
        reply("Parent acknowledged."),
    ]);
    let feed = model.clone();
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = model.clone();
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    });
    let sink: Sink = Arc::new(|_: Value| {});
    let app = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| app.call(cmd, args);
    let a = call("create_bot", json!({"name":"Scout", "purpose":"Research."})).unwrap();
    let b = call("create_bot", json!({"name":"Writer", "purpose":"Write."})).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    for bot in [&a, &b] {
        let sid = bot["chat"].as_str().unwrap();
        let path = home.join("sessions").join(sid).join("transcript.json");
        while !std::fs::read_to_string(&path).unwrap_or_default().contains("hello")
            && !std::fs::read_to_string(&path).unwrap_or_default().contains("Hello")
        {
            assert!(Instant::now() < deadline, "greeting not ready");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let room = call("create_bot_channel", json!({"name":"Research", "description":"Independent research discussion"}))
        .unwrap();
    assert_eq!(room["description"], "Independent research discussion");
    assert!(room["participants"].as_array().unwrap().is_empty());
    assert!(call("create_bot_channel", json!({"name":"Assigned at creation","participants":[a["id"]]})).is_err());
    let id = &room["id"];
    let room =
        call("update_bot_channel_participants", json!({"id":id,"participants":[a["id"],b["id"],a["id"]]})).unwrap();
    assert_eq!(room["participants"].as_array().unwrap().len(), 2);
    let root = call("post_bot_channel_note", json!({"id":id,"text":"Research the topic"})).unwrap();
    let root_id = &root["messages"][0]["id"];
    let replied =
        call("post_bot_channel_note", json!({"id":id,"text":"Use primary sources","parent_id":root_id})).unwrap();
    let reply_id = &replied["messages"][1]["id"];
    assert_eq!(replied["messages"][1]["parent_id"], *root_id);
    assert_eq!(replied["messages"][1]["author"], "person");
    assert!(call("post_bot_channel_note", json!({"id":id,"text":"No nesting","parent_id":reply_id})).is_err());
    let another = call("create_bot_channel", json!({"name":"Other","participants":[]})).unwrap();
    assert!(call(
        "post_bot_channel_note",
        json!({"id":another["id"],"text":"Cross-channel reply","parent_id":root_id})
    )
    .is_err());
    assert!(call("post_bot_channel_note", json!({"id":id,"text":"Not routed","target":a["id"],"send_as_task":true}))
        .is_err());
    for chat in [&a["chat"], &b["chat"]] {
        assert!(call("session_threads", json!({"id":chat})).unwrap()["threads"].as_array().unwrap().is_empty());
    }
    let saved = call("list_bot_channels", json!({})).unwrap();
    assert_eq!(saved[0]["messages"].as_array().unwrap().len(), 2);
    assert_eq!(saved[0]["messages"][1]["parent_id"], *root_id);
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(home.join("bot-channels.json")).unwrap()).unwrap();
    assert_eq!(raw, saved);

    let request = json!({"id":id,"text":"Review primary sources","target":a["id"],"parent_id":root_id,"send_as_task":true,"operation_id":"test-operation-0001"});
    let assigned = call("post_bot_channel_note", request.clone()).unwrap();
    let mention =
        assigned["messages"].as_array().unwrap().iter().find(|m| m["operation_id"] == "test-operation-0001").unwrap();
    let sid = mention["task_id"].as_str().unwrap().to_string();
    assert_eq!(mention["delivery"], "submitted");
    let duplicate = call("post_bot_channel_note", request.clone()).unwrap();
    assert_eq!(
        duplicate["messages"].as_array().unwrap().iter().filter(|m| m["operation_id"] == "test-operation-0001").count(),
        1
    );
    assert!(call("post_bot_channel_note", json!({"id":id,"text":"Different work","target":a["id"],"parent_id":root_id,"send_as_task":true,"operation_id":"test-operation-0001"})).is_err());
    assert!(call("post_bot_channel_note", json!({"id":another["id"],"text":"Not a member","target":a["id"],"send_as_task":true,"operation_id":"test-operation-0002"})).is_err());

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let channels = call("list_bot_channels", json!({})).unwrap();
        let reports: Vec<_> =
            channels[0]["messages"].as_array().unwrap().iter().filter(|m| m["author"] == a["id"]).collect();
        if let Some(report) = reports.first() {
            assert_eq!(reports.len(), 1);
            assert_eq!(report["parent_id"], *root_id);
            assert_eq!(report["task_id"], sid.as_str());
            assert_eq!(report["text"], "Channel result: primary sources reviewed.");
            break;
        }
        assert!(Instant::now() < deadline, "channel report was not persisted");
        std::thread::sleep(Duration::from_millis(50));
    }
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(home.join("bot-channels.json")).unwrap()).unwrap();
    assert_eq!(raw[0]["messages"].as_array().unwrap().iter().filter(|m| m["author"] == a["id"]).count(), 1);
    assert_eq!(call("session_threads", json!({"id":a["chat"]})).unwrap()["threads"].as_array().unwrap().len(), 1);
    // Simulate a process that saved a reservation and died before it created/submitted the task.
    // A retry must surface the same pending task identity and never allocate or send work.
    let mut interrupted = raw.clone();
    interrupted[0]["messages"].as_array_mut().unwrap().push(json!({
        "id":"interrupted-request","author":"person","target":a["id"],"text":"Interrupted request",
        "t":1.0,"delivery":"pending","task_id":"missing-task-0001","parent_id":root_id,
        "operation_id":"test-operation-interrupted"
    }));
    std::fs::write(home.join("bot-channels.json"), serde_json::to_vec(&interrupted).unwrap()).unwrap();
    let retry = call(
        "post_bot_channel_note",
        json!({
            "id":id,"text":"Interrupted request","target":a["id"],"parent_id":root_id,
            "send_as_task":true,"operation_id":"test-operation-interrupted"
        }),
    )
    .unwrap();
    let pending = retry["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["operation_id"] == "test-operation-interrupted")
        .unwrap();
    assert_eq!(pending["task_id"], "missing-task-0001");
    assert_eq!(pending["delivery"], "pending");
    assert!(pending["task_status"].as_str().unwrap().contains("uncertain"));
    assert!(!home.join("sessions/missing-task-0001").exists());
    assert_eq!(call("session_threads", json!({"id":a["chat"]})).unwrap()["threads"].as_array().unwrap().len(), 1);
    assert!(call("session_threads", json!({"id":b["chat"]})).unwrap()["threads"].as_array().unwrap().is_empty());
    // Wait for parent reply before enqueueing responses for the optional and required flows.
    let a_path = home.join("sessions").join(a["chat"].as_str().unwrap()).join("transcript.json");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !std::fs::read_to_string(&a_path).unwrap_or_default().contains("Parent acknowledged.") {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(50));
    }
    feed.push(vec![reply("NO_CHANNEL_REPLY"), reply("Optional acknowledged.")]);
    let opt = json!({"id":id,"text":"@Scout FYI","parent_id":root_id,"send_as_task":true,"operation_id":"optional-0001","mentions":{"targets":[a["id"]],"channel":false,"required":false}});
    let opt_post = call("post_bot_channel_note", opt.clone()).unwrap();
    let opt_task =
        opt_post["messages"].as_array().unwrap().iter().find(|m| m["operation_id"] == "optional-0001").unwrap()
            ["assignments"][0]["task"]
            .clone();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let rows = call("list_bot_channels", json!({})).unwrap();
        let m = rows[0]["messages"].as_array().unwrap().iter().find(|m| m["operation_id"] == "optional-0001").unwrap();
        if m["assignments"][0]["outcome"] == "no reply" {
            assert!(!rows[0]["messages"].as_array().unwrap().iter().any(|r| r["task_id"] == opt_task));
            break;
        }
        assert!(Instant::now() < deadline, "optional reply not settled");
        std::thread::sleep(Duration::from_millis(50));
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    while !std::fs::read_to_string(&a_path).unwrap_or_default().contains("Optional acknowledged.") {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(call("post_bot_channel_note", json!({"id":id,"text":"@channel review","send_as_task":true,"operation_id":"stale-channel-0001","mentions":{"targets":[a["id"]],"channel":true,"required":true}})).is_err());
    // Both selected bots get independent tasks, with overlap deduped. Parent replies may
    // interleave with work, so the scripted provider supplies identical actual answers.
    feed.push(vec![
        reply("Required channel answer."),
        reply("Required channel answer."),
        reply("Required channel answer."),
        reply("Required channel answer."),
    ]);
    let fan = json!({"id":id,"text":"@channel @Scout please review","parent_id":root_id,"send_as_task":true,"operation_id":"fanout-0001","mentions":{"targets":[a["id"],b["id"],a["id"]],"channel":true,"required":true}});
    let sent = call("post_bot_channel_note", fan.clone()).unwrap();
    let m = sent["messages"].as_array().unwrap().iter().find(|m| m["operation_id"] == "fanout-0001").unwrap();
    let assignments = m["assignments"].as_array().unwrap();
    assert_eq!(assignments.len(), 2);
    assert_ne!(assignments[0]["task"], assignments[1]["task"]);
    let replay = call("post_bot_channel_note", fan).unwrap();
    let repeated = replay["messages"].as_array().unwrap().iter().find(|m| m["operation_id"] == "fanout-0001").unwrap();
    assert_eq!(repeated["assignments"][0]["task"], assignments[0]["task"]);
    assert_eq!(repeated["assignments"][1]["task"], assignments[1]["task"]);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let rows = call("list_bot_channels", json!({})).unwrap();
        let reports: Vec<_> = rows[0]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| assignments.iter().any(|a| r["task_id"] == a["task"]))
            .collect();
        if reports.len() == 2 {
            assert!(reports.iter().all(|r| r["parent_id"] == *root_id && r["text"] == "Required channel answer."));
            assert_ne!(reports[0]["author"], reports[1]["author"]);
            break;
        }
        assert!(Instant::now() < deadline, "required fan-out replies not settled");
        std::thread::sleep(Duration::from_millis(50));
    }

    // Simulate a crash after atomic fan-out reservation (neither target started): repeating the
    // exact operation must retain both pending task IDs and never dispatch either of them.
    let file = home.join("bot-channels.json");
    let mut raw: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let mut ids = vec![a["id"].as_str().unwrap().to_string(), b["id"].as_str().unwrap().to_string()];
    ids.sort();
    raw[0]["messages"].as_array_mut().unwrap().push(json!({
        "id":"interrupted-fanout","author":"person","target":null,"text":"@channel reserved","t":1.0,
        "parent_id":root_id,"operation_id":"interrupted-fanout-0001",
        "mentions":{"targets":ids,"channel":true,"required":false},
        "assignments":[{"bot":ids[0],"task":"missing-fanout-001","delivery":"pending"},{"bot":ids[1],"task":"missing-fanout-002","delivery":"pending"}]
    }));
    std::fs::write(&file, serde_json::to_vec(&raw).unwrap()).unwrap();
    let replay = call(
        "post_bot_channel_note",
        json!({"id":id,"parent_id":root_id,"text":"@channel reserved","send_as_task":true,
        "operation_id":"interrupted-fanout-0001","mentions":{"targets":ids,"channel":true,"required":false}}),
    )
    .unwrap();
    let previous = replay["messages"].as_array().unwrap().iter().find(|m| m["id"] == "interrupted-fanout").unwrap();
    assert_eq!(previous["assignments"][0]["task"], "missing-fanout-001");
    assert_eq!(previous["assignments"][1]["task"], "missing-fanout-002");
    assert!(!home.join("sessions/missing-fanout-001").exists());
    assert!(!home.join("sessions/missing-fanout-002").exists());
}
