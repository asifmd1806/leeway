//! Independent Spaces through the backend the windows share: create, list, start a session in one (it starts in the working
//! folder and the agent is told the source folders), archive its chats, edit, pin, archive and remove.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[test]
fn independent_spaces_hold_sessions() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    let api = tmp.path().join("api");
    let ui = tmp.path().join("ui");
    for d in [&work, &api, &ui] {
        std::fs::create_dir_all(d).unwrap();
    }
    let (work, api, ui) = (work.canonicalize().unwrap(), api.canonicalize().unwrap(), ui.canonicalize().unwrap());

    let model = ScriptedProvider::new(vec![reply("Hello."), reply("Hi again.")]);
    let m = model.clone();
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        let mut r = Registry::core(config, cwd);
        let m = m.clone();
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    });
    let (tx, rx) = mpsc::channel::<Value>();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| b.call(cmd, args);

    // Create: the name is cleaned, folders resolved; a project without a working folder is refused.
    let folder = |p: &std::path::Path| json!({"kind": "local", "path": p});
    let made = call(
        "create_space_with_resources",
        json!({"draft":{"name": " Billing ", "workdir": folder(&work), "sources": [folder(&api), folder(&ui)]}}),
    )
    .unwrap();
    let id = made["id"].as_str().unwrap().to_string();
    assert_eq!(made["name"], "Billing");
    assert_eq!(made["workdir"], folder(&work));
    assert_eq!(made["chats"], 0);
    let primary_id = made["primary_session_id"].as_str().unwrap().to_string();
    assert_eq!(call("space_primary", json!({"id": id})).unwrap(), json!({"id": primary_id, "available": true}));
    assert!(!leeway_core::session::Session::root().join(&primary_id).exists());
    assert!(call("create_space_with_resources", json!({"draft":{"name": "No folder"}}))
        .unwrap_err()
        .contains("working folder"));
    // A folder has one project: the New project steps find it, and a second one there is refused.
    assert_eq!(call("space_at", json!({"workdir": folder(&work)})).unwrap()["here"]["id"], id.as_str());
    assert!(call("space_at", json!({"workdir": folder(&api)})).unwrap().is_null());
    assert!(call("space_at", json!({"workdir": folder(&tmp.path().join("nope"))})).is_err());
    let twice = call("create_space_with_resources", json!({"draft":{"name": "Billing two", "workdir": folder(&work)}}))
        .unwrap_err();
    assert!(twice.contains("already has a Space"), "{twice}");
    // A project on another computer is kept; its sessions start there, so not while that computer isn't connected.
    let ssh = json!({"kind": "ssh", "host": "me@box", "path": "/srv"});
    let remote = call("create_project", json!({"name": "Remote", "workdir": ssh})).unwrap();
    assert_eq!(remote["workdir"], ssh);
    assert!(remote["primary_session_id"].is_null());
    assert!(call("space_primary", json!({"id": remote["id"]})).is_err());
    assert!(call("open_space_primary", json!({"id": remote["id"]})).is_err());
    let refused = call("new_session", json!({"workdir": "", "project": remote["id"]})).unwrap_err();
    assert!(refused.contains("isn't connected"), "{refused}");
    // Its folder can move on that computer, not to another one.
    let moved = call(
        "update_project",
        json!({"id": remote["id"], "edit": {"workdir": {"kind": "ssh", "host": "box", "path": "/srv/app"}}}),
    )
    .unwrap();
    assert_eq!(moved["workdir"]["path"], "/srv/app");
    let refused = call("update_project", json!({"id": remote["id"], "edit": {"workdir": folder(&work)}})).unwrap_err();
    assert!(refused.contains("computer"), "{refused}");
    assert!(call(
        "create_project",
        json!({"name": "Bad", "workdir": {"kind": "ssh", "host": "-oProxyCommand=x", "path": "/srv"}})
    )
    .is_err());
    call("remove_project", json!({"id": remote["id"]})).unwrap();
    // An old human Project with this folder is not implicitly opened or imported.
    let legacy = call("create_project", json!({"name": "Old record", "workdir": folder(&ui)})).unwrap();
    let legacy_bytes = std::fs::read(home.join("projects.json")).unwrap();
    assert!(call("space_at", json!({"workdir": folder(&ui)})).unwrap().is_null());
    assert!(call("new_session", json!({"space": legacy["id"]})).is_err());
    let other =
        call("create_space_with_resources", json!({"draft":{"name": "Other", "workdir": folder(&ui)}})).unwrap();
    assert_ne!(other["id"], legacy["id"]);
    let legacy_config =
        leeway_core::Config { project: Some(legacy["id"].as_str().unwrap().into()), ..Default::default() };
    let old_chat =
        leeway_core::session::Session::create(&leeway_core::session::Session::root(), &ui, &legacy_config).unwrap();
    let old_id = old_chat.load_meta().unwrap().session_id;
    assert!(!call("list_sessions", json!({})).unwrap().as_array().unwrap().iter().any(|row| row["id"] == old_id));
    assert_eq!(call("list_sessions", json!({"project":legacy["id"]})).unwrap()[0]["id"], old_id);
    assert!(call("new_session", json!({"space":id, "project":legacy["id"]})).is_err());
    let blank = call("new_session", json!({"workdir":work, "project":"", "space":""})).unwrap();
    assert!(blank["project"].is_null() && blank["space"].is_null());
    call("space_page", json!({"action":"memory_save","args":{"space":id,"path":"MEMORY.md","text":"Space only"}}))
        .unwrap();
    assert_eq!(
        call("space_page", json!({"action":"memory_read","args":{"space":id,"path":"MEMORY.md"}})).unwrap(),
        "Space only"
    );
    assert!(
        call("space_page", json!({"action":"memory_read","args":{"space":other["id"],"path":"MEMORY.md"}})).is_err()
    );
    assert_eq!(std::fs::read_to_string(home.join("spaces").join(&id).join("memory/MEMORY.md")).unwrap(), "Space only");

    // A session in the project starts in its working folder, whatever folder is passed.
    let opened = call("new_session", json!({"workdir": "", "space": id})).unwrap();
    assert_eq!(opened["workdir"], work.display().to_string());
    assert_eq!(opened["space"], id.as_str());
    assert!(opened["project"].is_null());
    call("send_message", json!({"text": "hello"})).unwrap();
    let mut session_id = None;
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
        if ev["kind"] == "session" {
            session_id = ev["id"].as_str().map(str::to_string);
        }
        if ev["kind"] == "turn_end" {
            break;
        }
    }
    let session_id = session_id.unwrap();
    let first = model.requests()[0][0].text();
    assert!(first.contains(&format!("working directory: {}", work.display())), "{first}");
    assert!(
        first.contains(&format!("\n  {}", api.display())) && first.contains(&format!("\n  {}", ui.display())),
        "{first}"
    );

    // It is listed under the project, and resumes as part of it.
    let rows = call("list_sessions", json!({"space": id})).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["id"], session_id.as_str());
    assert_eq!(rows[0]["space"], id.as_str());
    assert_eq!(call("list_sessions", json!({"space": other["id"]})).unwrap(), json!([]));
    let resumed = call("resume_session", json!({"id": session_id})).unwrap();
    assert_eq!(resumed["space"], id.as_str());
    let listed = call("list_spaces", json!({})).unwrap();
    let row = listed.as_array().unwrap().iter().find(|p| p["id"] == id.as_str()).unwrap().clone();
    assert_eq!(row["chats"], 1);

    // Archive all its chats: hidden from the lists unless asked for, and back again one by one.
    assert_eq!(call("archive_space_chats", json!({"id": id})).unwrap(), 1);
    assert_eq!(call("list_sessions", json!({"space": id})).unwrap(), json!([]));
    let all = call("list_sessions", json!({"space": id, "include_archived": true})).unwrap();
    assert_eq!(all[0]["archived"], true);
    assert_eq!(call("list_spaces", json!({})).unwrap()[0]["archived_chats"], 1);
    assert_eq!(call("archive_session", json!({"id": session_id, "archived": false})).unwrap(), true);
    assert_eq!(call("list_sessions", json!({})).unwrap().as_array().unwrap().len(), 1);

    // The reserved primary opens without a model request, keeps its own identity and
    // remains distinct from ordinary sessions and from copies of that conversation.
    let before_primary = model.requests().len();
    call("update_space", json!({"id": id, "edit": {"model": "not-configured/unavailable"}})).unwrap();
    let refused = call("open_space_primary", json!({"id": id})).unwrap_err();
    assert!(refused.contains("not-configured/unavailable") && refused.contains("Space Settings"), "{refused}");
    assert!(!leeway_core::session::Session::root().join(&primary_id).exists());
    assert_eq!(model.requests().len(), before_primary);

    // Legacy persisted overrides may predate edit validation. Reject a malformed
    // value without creating a primary or contacting any replacement model.
    let projects_path = home.join("spaces.json");
    let mut saved: Value = serde_json::from_str(&std::fs::read_to_string(&projects_path).unwrap()).unwrap();
    let saved_project = saved["spaces"].as_array_mut().unwrap().iter_mut().find(|p| p["id"] == id).unwrap();
    saved_project["model"] = json!("not-provider-model");
    std::fs::write(&projects_path, serde_json::to_vec(&saved).unwrap()).unwrap();
    let refused = call("open_space_primary", json!({"id": id})).unwrap_err();
    assert!(refused.contains("Invalid Space model override"), "{refused}");
    assert!(!leeway_core::session::Session::root().join(&primary_id).exists());
    assert_eq!(model.requests().len(), before_primary);

    call("update_space", json!({"id": id, "edit": {"model": null}})).unwrap();
    call("save_settings", json!({"settings": {"permissions": "bypass"}, "keys": {}})).unwrap();
    let primary = call("open_space_primary", json!({"id": id})).unwrap();
    assert_eq!(primary["permission"], "bypass");
    assert_eq!(call("set_permission", json!({"mode": "ask"})).unwrap(), "ask");
    let again = call("open_space_primary", json!({"id": id})).unwrap();
    assert_eq!(again["worker"], primary["worker"]);
    assert_eq!(again["permission"], "ask");
    assert_eq!(again["busy"], false);
    assert_eq!(primary["provider"], "scripted");
    assert_eq!(primary["model"], "m");
    assert_eq!(primary["session_id"], primary_id.as_str());
    assert_eq!(primary["space"], id.as_str());
    assert!(primary["project"].is_null());
    assert_eq!(primary["title"], "Primary conversation");
    assert_eq!(model.requests().len(), before_primary);
    model.push(vec![reply("Primary reply.")]);
    call("send_message", json!({"text": "hello Coordinator"})).unwrap();
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(20)).expect("events");
        if ev["kind"] == "turn_end" {
            break;
        }
    }
    assert!(model.last_system.lock().unwrap().contains("Coordinator of this human-owned Space"));
    // A changed project override is for new sessions; the stable primary keeps its saved model.
    call("update_space", json!({"id": id, "edit": {"model": "not-configured/unavailable"}})).unwrap();
    let reopened = call("open_space_primary", json!({"id": id})).unwrap();
    assert_eq!(reopened["session_id"], primary_id.as_str());
    assert_eq!(reopened["provider"], "scripted");
    assert_eq!(reopened["model"], "m");
    call("update_space", json!({"id": id, "edit": {"model": null}})).unwrap();
    let rows = call("list_sessions", json!({"space": id})).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert!(rows.as_array().unwrap().iter().any(|s| s["id"] == session_id));
    assert!(call("archive_session", json!({"id": primary_id, "archived": true})).is_err());
    assert!(call("delete_session", json!({"id": primary_id})).is_err());
    assert_eq!(call("archive_space_chats", json!({"id": id})).unwrap(), 1);
    let kept = call("list_sessions", json!({"space": id})).unwrap();
    assert_eq!(kept.as_array().unwrap().len(), 1);
    assert_eq!(kept[0]["id"], primary_id.as_str());
    call("archive_session", json!({"id": session_id, "archived": false})).unwrap();

    // Edit, pin and archive; pinned projects come first.
    let edited =
        call("update_space", json!({"id": other["id"], "edit": {"name": "Front end", "pinned": true}})).unwrap();
    assert_eq!(edited["name"], "Front end");
    assert_eq!(call("list_spaces", json!({})).unwrap()[0]["id"], other["id"]);
    let renamed = call("update_space", json!({"id": id, "edit": {"name": "front END"}}));
    assert!(renamed.unwrap_err().contains("already"));
    let archived =
        call("update_space", json!({"id": id, "edit": {"archived": true, "sources": [folder(&api)]}})).unwrap();
    assert_eq!(archived["archived"], true);
    assert_eq!(archived["sources"], json!([folder(&api)]));

    // Removing a project keeps its sessions.
    let ordinary = leeway_core::session::Session::find_exact(&leeway_core::session::Session::root(), &session_id).unwrap();
    let running = ordinary.mark_running().expect("synthetic running claim");
    assert!(call("remove_space", json!({"id":id})).unwrap_err().contains("active conversations"));
    drop(running);
    // Simulate a second process holding the actual execution claim before its
    // session running mark is published: the owner cannot be removed in this gap.
    let lock = std::fs::OpenOptions::new().read(true).write(true)
        .open(home.join(".space-execution").join(format!("{id}.lock"))).unwrap();
    lock.lock_shared().unwrap();
    assert!(call("remove_space", json!({"id":id})).unwrap_err().contains("active conversations"));
    drop(lock);
    let before_removed = model.requests().len();
    call("remove_space", json!({"id": id})).unwrap();
    // The backend still retains the Primary worker in the old window. Neither
    // direct delivery nor sending through that retained view may schedule a new turn.
    assert!(call("send_message", json!({"text":"should not run"})).unwrap_err().contains("Space no longer exists"));
    assert!(call("send_to_session", json!({"id":primary_id,"text":"should not run"})).unwrap_err().contains("Space no longer exists"));
    assert_eq!(model.requests().len(), before_removed);
    assert_eq!(call("list_spaces", json!({})).unwrap().as_array().unwrap().len(), 1);
    let retained = call("list_sessions", json!({})).unwrap();
    assert!(!retained.as_array().unwrap().iter().any(|s| s["id"] == session_id));
    assert!(!retained.as_array().unwrap().iter().any(|s| s["id"] == primary_id));
    assert!(call("new_session", json!({"space": id})).unwrap_err().contains("Space"));
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(home.join("projects.json")).unwrap()).unwrap();
    assert_eq!(saved["projects"].as_array().unwrap().len(), 1);
    assert_eq!(std::fs::read(home.join("projects.json")).unwrap(), legacy_bytes);
    assert!(leeway_core::session::Session::root().join(&session_id).exists());

    // A valid explicit model on a new primary is used as selected, without a paid request.
    call("update_space", json!({"id": other["id"], "edit": {"model": "scripted/selected"}})).unwrap();
    let before = model.requests().len();
    let selected = call("open_space_primary", json!({"id": other["id"]})).unwrap();
    assert_eq!(selected["provider"], "scripted");
    assert_eq!(selected["model"], "selected");
    assert_eq!(model.requests().len(), before);
}
