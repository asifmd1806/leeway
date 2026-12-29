//! Person-authored channel histories and reply threads use the same persistent backend as the window.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::{Provider, ProviderError, Request, Response};
use leeway_core::testing::{ScriptedProvider, reply};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

#[derive(Clone)]
struct GateProvider {
    inner: ScriptedProvider,
    release: Arc<AtomicBool>,
}
impl Provider for GateProvider {
    fn name(&self) -> &str {
        "scripted"
    }
    fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError> {
        if serde_json::to_string(req.items).unwrap_or_default().contains("hold first addressed message") {
            let deadline = Instant::now() + Duration::from_secs(15);
            while !self.release.load(Ordering::SeqCst) {
                if Instant::now() >= deadline {
                    return Err(ProviderError::Other("test release timed out".into()));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        self.inner.complete(req)
    }
}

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
    let release = Arc::new(AtomicBool::new(false));
    let gate = release.clone();
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = GateProvider { inner: model.clone(), release: gate.clone() };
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
    assert!(
        call("post_bot_channel_note", json!({"id":another["id"],"text":"Cross-channel reply","parent_id":root_id}))
            .is_err()
    );
    assert!(
        call("post_bot_channel_note", json!({"id":id,"text":"Not routed","target":a["id"],"send_as_task":true}))
            .is_err()
    );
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
    // New mentions are hidden conversation interactions, not tasks, and ordered by bot.
    feed.push(vec![
        reply("First channel answer."),
        reply("Follow-up answer."),
        reply("Other thread answer."),
        reply("NO_CHANNEL_REPLY"),
        reply("CHANNEL_REACTION:👍"),
        reply("CHANNEL_REACTION:✅"),
    ]);
    let first = json!({"id":id,"text":"@Scout hold first addressed message","parent_id":root_id,"send_as_task":true,"operation_id":"first-0001","mentions":{"targets":[a["id"]],"channel":false,"required":true}});
    let one = call("post_bot_channel_note", first.clone()).unwrap();
    let first_message = one["messages"].as_array().unwrap().iter().find(|m| m["operation_id"] == "first-0001").unwrap();
    let first_session = first_message["assignments"][0]["task"].as_str().unwrap().to_string();
    let second = json!({"id":id,"text":"@Scout explain your previous answer","parent_id":root_id,"send_as_task":true,"operation_id":"second-0001","mentions":{"targets":[a["id"]],"channel":false,"required":true}});
    let two = call("post_bot_channel_note", second.clone()).unwrap();
    let second_message =
        two["messages"].as_array().unwrap().iter().find(|m| m["operation_id"] == "second-0001").unwrap();
    let second_session = second_message["assignments"][0]["task"].as_str().unwrap().to_string();
    assert_eq!(second_message["assignments"][0]["delivery"], "queued");
    assert!(!home.join("sessions").join(&second_session).exists());
    let replay = call("post_bot_channel_note", second.clone()).unwrap();
    assert_eq!(replay["messages"].as_array().unwrap().iter().filter(|m| m["operation_id"] == "second-0001").count(), 1);
    assert_eq!(
        call("session_threads", json!({"id":a["chat"]})).unwrap()["threads"].as_array().unwrap().len(),
        1,
        "only the legacy task exists"
    );
    release.store(true, Ordering::SeqCst);
    let wait_outcome = |op: &str, expected: &str| {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let rows = call("list_bot_channels", json!({})).unwrap();
            if let Some(m) = rows[0]["messages"].as_array().unwrap().iter().find(|m| m["operation_id"] == op) {
                if m["assignments"][0]["outcome"] == expected {
                    return rows[0].clone();
                }
            }
            assert!(Instant::now() < deadline, "outcome not settled: {op} {expected} {rows}");
            std::thread::sleep(Duration::from_millis(30));
        }
    };
    let rows = wait_outcome("second-0001", "done");
    let reports: Vec<_> = rows["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["text"] == "First channel answer." || m["text"] == "Follow-up answer.")
        .collect();
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0]["text"], "First channel answer.");
    assert_eq!(reports[1]["text"], "Follow-up answer.");
    assert!(reports.iter().all(|m| m["parent_id"] == *root_id && m["task_id"].is_null()));
    let second_text =
        std::fs::read_to_string(home.join("sessions").join(&second_session).join("transcript.json")).unwrap();
    assert!(second_text.contains("First channel answer."));
    assert!(second_text.contains("Use primary sources"));
    assert!(!second_text.contains("Parent acknowledged."));
    let first_text =
        std::fs::read_to_string(home.join("sessions").join(&first_session).join("transcript.json")).unwrap();
    assert!(!first_text.contains("explain your previous answer"));
    let hidden = call("list_sessions", json!({})).unwrap();
    assert!(!hidden.as_array().unwrap().iter().any(|r| r["id"] == first_session || r["id"] == second_session));

    // The same bot in another thread must not be fed the first thread's transcript.
    let other = call("post_bot_channel_note", json!({"id":id,"text":"Other distinct discussion"})).unwrap();
    let other_root =
        other["messages"].as_array().unwrap().iter().find(|m| m["text"] == "Other distinct discussion").unwrap()["id"]
            .clone();
    let addressed=call("post_bot_channel_note",json!({"id":id,"text":"@Scout answer only this thread","parent_id":other_root,"send_as_task":true,"operation_id":"other-0001","mentions":{"targets":[a["id"]],"channel":false,"required":true}})).unwrap();
    let other_session = addressed["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["operation_id"] == "other-0001")
        .unwrap()["assignments"][0]["task"]
        .as_str()
        .unwrap()
        .to_string();
    let rows = wait_outcome("other-0001", "done");
    assert!(
        rows["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["parent_id"] == other_root && m["text"] == "Other thread answer.")
    );
    let text = std::fs::read_to_string(home.join("sessions").join(other_session).join("transcript.json")).unwrap();
    assert!(
        !text.contains("First channel answer.")
            && !text.contains("Use primary sources")
            && !text.contains("Parent acknowledged.")
    );

    // Optional silence, scoped emoji reaction, and explicit required text (a reaction alone is not an answer).
    let post_mention = |op: &str, text: &str, required: bool| {
        call("post_bot_channel_note",json!({"id":id,"text":text,"parent_id":root_id,"send_as_task":true,"operation_id":op,"mentions":{"targets":[a["id"]],"channel":false,"required":required}})).unwrap()
    };
    post_mention("optional-0001", "@Scout FYI", false);
    let before = wait_outcome("optional-0001", "no reply");
    let optional =
        before["messages"].as_array().unwrap().iter().find(|m| m["operation_id"] == "optional-0001").unwrap();
    assert!(optional["reactions"].is_null());
    post_mention("reaction-0001", "@Scout appreciate this", false);
    let reacted = wait_outcome("reaction-0001", "reacted");
    let msg = reacted["messages"].as_array().unwrap().iter().find(|m| m["operation_id"] == "reaction-0001").unwrap();
    assert_eq!(msg["reactions"], json!([{"bot":a["id"],"emoji":"👍"}]));
    let reacted_id = msg["id"].clone();
    let human = call("toggle_bot_channel_reaction", json!({"id":id,"message":reacted_id,"emoji":"👍"})).unwrap();
    assert_eq!(
        human["messages"].as_array().unwrap().iter().find(|m| m["id"] == reacted_id).unwrap()["reactions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    call("toggle_bot_channel_reaction", json!({"id":id,"message":reacted_id,"emoji":"👍"})).unwrap();
    assert!(call("toggle_bot_channel_reaction", json!({"id":id,"message":reacted_id,"emoji":"invalid"})).is_err());
    post_mention("required-0001", "@Scout please explain", true);
    let missing = wait_outcome("required-0001", "required response missing");
    assert!(missing["messages"].as_array().unwrap().iter().find(|m| m["operation_id"] == "required-0001").unwrap()
        ["reactions"]
        .is_null());
    assert_eq!(call("session_threads", json!({"id":a["chat"]})).unwrap()["threads"].as_array().unwrap().len(), 1);
    assert!(call("post_bot_channel_note", json!({"id":id,"text":"@channel review","send_as_task":true,"operation_id":"stale-channel-0001","mentions":{"targets":[a["id"]],"channel":true,"required":true}})).is_err());
    // Real work is created only when the bot uses the scoped channel_task tool. The ordinary task
    // board remains authoritative. The hidden interaction itself never becomes a task card.
    feed.push(vec![
        leeway_core::testing::call("delegate","channel_task",json!({"operation":"start","title":"Channel research","message":"Investigate the public research question."})),
        reply("Delegated research."), reply("Delegated research."), reply("Delegated research.")
    ]);
    post_mention("delegate-0001", "@Scout delegate real research", true);
    wait_outcome("delegate-0001", "done");
    let deadline = Instant::now() + Duration::from_secs(30);
    let task = loop {
        let tasks = call("session_threads", json!({"id":a["chat"]})).unwrap();
        if let Some(t) = tasks["threads"].as_array().unwrap().iter().find(|t| t["title"] == "Channel research") {
            let task = t["id"].as_str().unwrap().to_string();
            if std::fs::read_to_string(home.join("sessions").join(&task).join("transcript.json"))
                .unwrap_or_default()
                .contains("Delegated research.")
                && std::fs::read_to_string(&a_path).unwrap_or_default().contains("Delegated research.")
            {
                break task;
            }
        }
        assert!(Instant::now() < deadline, "delegated task not completed");
        std::thread::sleep(Duration::from_millis(30));
    };
    let scoped: Value = serde_json::from_str(
        &std::fs::read_to_string(home.join("sessions").join(&task).join(".state/channel-work.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(scoped["root_message"], *root_id);
    feed.push(vec![
        leeway_core::testing::call("list", "channel_task", json!({"operation":"list"})),
        reply("Found scoped work."),
    ]);
    let scoped_post = post_mention("list-0001", "@Scout which task is ongoing?", true);
    let scoped_id = scoped_post["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["operation_id"] == "list-0001")
        .unwrap()["assignments"][0]["task"]
        .as_str()
        .unwrap()
        .to_string();
    wait_outcome("list-0001", "done");
    let scoped_log = std::fs::read_to_string(home.join("sessions").join(scoped_id).join("transcript.json")).unwrap();
    // The public transcript contains the legacy channel result message ID (which includes its
    // task ID). Inspect the actual scoped tool result, not the public message history.
    let transcript: Value = serde_json::from_str(&scoped_log).unwrap();
    let output = transcript["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "tool_result" && item["call_id"] == "list")
        .unwrap()["output"]
        .as_str()
        .unwrap();
    assert!(output.contains(&task));
    assert!(!output.contains(&sid), "legacy task not exposed to scoped channel lookup");
    let delegated_count =
        call("session_threads", json!({"id":a["chat"]})).unwrap()["threads"].as_array().unwrap().len();
    // A follow-up in this same thread can update the existing normal task; it does not create a second one.
    feed.push(vec![
        leeway_core::testing::call(
            "same-update",
            "channel_task",
            json!({"operation":"update","task":task,"message":"Requested extra validation"}),
        ),
        reply("Updated scoped work."),
        reply("Updated scoped work."),
        reply("Updated scoped work."),
    ]);
    post_mention("same-update-0001", "@Scout add validation to the existing task", true);
    wait_outcome("same-update-0001", "done");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let running = call("running_sessions", json!({})).unwrap();
        let logged =
            std::fs::read_to_string(home.join("sessions").join(&task).join("transcript.json")).unwrap_or_default();
        let parent = std::fs::read_to_string(&a_path).unwrap_or_default();
        if logged.contains("Requested extra validation")
            && parent.contains("Updated scoped work.")
            && !running.as_array().unwrap().iter().any(|id| id == &task || id == &a["chat"])
        {
            break;
        }
        assert!(Instant::now() < deadline, "same-thread task update not settled");
        std::thread::sleep(Duration::from_millis(30));
    }
    assert_eq!(
        call("session_threads", json!({"id":a["chat"]})).unwrap()["threads"].as_array().unwrap().len(),
        delegated_count
    );
    // A different thread cannot update this work, even if it guesses the real task ID.
    feed.push(vec![
        leeway_core::testing::call(
            "wrong-update",
            "channel_task",
            json!({"operation":"update","task":task,"message":"Wrong discussion"}),
        ),
        reply("Cannot update work from another discussion."),
    ]);
    let wrong = call("post_bot_channel_note",json!({"id":id,"text":"@Scout update that task","parent_id":other_root,"send_as_task":true,"operation_id":"wrong-update-0001","mentions":{"targets":[a["id"]],"channel":false,"required":true}})).unwrap();
    let wrong_id = wrong["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["operation_id"] == "wrong-update-0001")
        .unwrap()["assignments"][0]["task"]
        .as_str()
        .unwrap()
        .to_string();
    wait_outcome("wrong-update-0001", "done");
    let wrong_log = std::fs::read_to_string(home.join("sessions").join(wrong_id).join("transcript.json")).unwrap();
    assert!(wrong_log.contains("Choose existing work from this channel thread"));
    assert!(
        !std::fs::read_to_string(home.join("sessions").join(&task).join("transcript.json"))
            .unwrap()
            .contains("Wrong discussion")
    );
    assert_eq!(
        call("session_threads", json!({"id":a["chat"]})).unwrap()["threads"].as_array().unwrap().len(),
        delegated_count
    );
    // Explicit whole-channel recipients are deduplicated; each receives its own response, not a task.
    feed.push(vec![reply("Both addressed bots answered."), reply("Both addressed bots answered.")]);
    let fan=call("post_bot_channel_note",json!({"id":id,"text":"@channel @Scout thoughts?","parent_id":root_id,"send_as_task":true,"operation_id":"fanout-0001","mentions":{"targets":[a["id"],b["id"],a["id"]],"channel":true,"required":true}})).unwrap();
    let fan_id =
        fan["messages"].as_array().unwrap().iter().find(|m| m["operation_id"] == "fanout-0001").unwrap()["id"].clone();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let rows = call("list_bot_channels", json!({})).unwrap();
        let reports: Vec<_> =
            rows[0]["messages"].as_array().unwrap().iter().filter(|m| m["source_message"] == fan_id).collect();
        if reports.len() == 2 {
            assert_ne!(reports[0]["author"], reports[1]["author"]);
            assert!(reports.iter().all(|m| m["parent_id"] == *root_id && m["task_id"].is_null()));
            break;
        }
        assert!(Instant::now() < deadline, "fanout did not settle");
        std::thread::sleep(Duration::from_millis(30));
    }
    // Simulate durable queued work surviving restart plus an ambiguous old claim. Never replay the claim.
    let file = home.join("bot-channels.json");
    let mut disk: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let rows = disk[0]["messages"].as_array_mut().unwrap();
    rows.push(json!({"id":"crashed-claim","author":"person","text":"@Scout interrupted","t":1.0,"parent_id":root_id,"queue_order":9998,"operation_id":"crashed-claim-0001","mentions":{"targets":[a["id"]],"channel":false,"required":true},"assignments":[{"bot":a["id"],"task":"never-replay-claim","delivery":"dispatching","interaction":true,"owner":"dead-process","claimed_at":1.0,"submitted_text":"old claim"}]}));
    rows.push(json!({"id":"durably-queued","author":"person","text":"@Scout resume queued request","t":2.0,"parent_id":root_id,"queue_order":9999,"operation_id":"durably-queued-0001","mentions":{"targets":[a["id"]],"channel":false,"required":true},"assignments":[{"bot":a["id"],"task":"new-queued-session","delivery":"queued","interaction":true}]}));
    std::fs::write(&file, serde_json::to_vec(&disk).unwrap()).unwrap();
    feed.push(vec![reply("Durable queued answer.")]);
    let recovered = wait_outcome("durably-queued-0001", "done");
    assert!(
        recovered["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["text"] == "Durable queued answer." && m["parent_id"] == *root_id)
    );
    assert!(!home.join("sessions/never-replay-claim").exists());
    assert_eq!(
        recovered["messages"].as_array().unwrap().iter().find(|m| m["id"] == "crashed-claim").unwrap()["assignments"]
            [0]["outcome"],
        "delivery uncertain"
    );
    // A legacy pending fanout remains readable and cannot be accidentally dispatched by new code.
    let file = home.join("bot-channels.json");
    let mut raw: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let mut ids = vec![a["id"].as_str().unwrap().to_string(), b["id"].as_str().unwrap().to_string()];
    ids.sort();
    raw[0]["messages"].as_array_mut().unwrap().push(json!({"id":"interrupted-fanout","author":"person","text":"@channel reserved","t":1.0,"parent_id":root_id,"operation_id":"interrupted-fanout-0001","mentions":{"targets":ids,"channel":true,"required":false},"assignments":[{"bot":ids[0],"task":"missing-fanout-001","delivery":"pending"},{"bot":ids[1],"task":"missing-fanout-002","delivery":"pending"}]}));
    std::fs::write(&file, serde_json::to_vec(&raw).unwrap()).unwrap();
    call("post_bot_channel_note",json!({"id":id,"parent_id":root_id,"text":"@channel reserved","send_as_task":true,"operation_id":"interrupted-fanout-0001","mentions":{"targets":ids,"channel":true,"required":false}})).unwrap();
    assert!(!home.join("sessions/missing-fanout-001").exists());
    assert!(!home.join("sessions/missing-fanout-002").exists());
    // Existing receipts remain immutable after roster changes; new operations still fail closed.
    call("update_bot_channel_participants", json!({"id":id,"participants":[]})).unwrap();
    let old_legacy = call("post_bot_channel_note", request.clone()).unwrap();
    let replay = old_legacy["messages"].as_array().unwrap().iter().filter(|m| m["operation_id"] == "test-operation-0001").collect::<Vec<_>>();
    assert_eq!(replay.len(), 1);
    assert_eq!(replay[0]["task_id"], sid.as_str());
    let mut replaced = request.clone();
    replaced["operation_id"] = json!("new-legacy-0001");
    assert!(call("post_bot_channel_note", replaced).is_err());
    let fanout_request = json!({"id":id,"text":"@channel @Scout thoughts?","parent_id":root_id,"send_as_task":true,"operation_id":"fanout-0001","mentions":{"targets":[b["id"],a["id"],a["id"]],"channel":true,"required":true}});
    let replay = call("post_bot_channel_note", fanout_request.clone()).unwrap();
    let rows: Vec<_> = replay["messages"].as_array().unwrap().iter().filter(|m| m["operation_id"] == "fanout-0001").collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], fan_id);
    assert_eq!(rows[0]["assignments"].as_array().unwrap().len(), 2);
    let original = fan["messages"].as_array().unwrap().iter().find(|m| m["id"] == fan_id).unwrap();
    for (saved, first) in rows[0]["assignments"].as_array().unwrap().iter().zip(original["assignments"].as_array().unwrap()) {
        assert_eq!(saved["bot"], first["bot"]);
        assert_eq!(saved["task"], first["task"]);
    }
    let mut new_fanout = fanout_request;
    new_fanout["operation_id"] = json!("new-fanout-0001");
    assert!(call("post_bot_channel_note", new_fanout).is_err());
}
