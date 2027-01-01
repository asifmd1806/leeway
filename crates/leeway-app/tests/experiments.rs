//! The Research workbench's experiments through the backend the windows share: kept per project, listed without
//! their blocks, made, renamed, given a status (by `you`) and removed.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Registry;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[test]
fn experiments_are_kept_per_project() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::fs::create_dir_all(&home).unwrap();
    let registry: BaseRegistry = Arc::new(|config, cwd, _| Ok(Registry::core(config, cwd)));
    let tx = Mutex::new(std::sync::mpsc::channel::<Value>().0);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let xp = |action: &str, args: Value| b.call("experiments", json!({"action": action, "args": args}));
    let list =
        |project: &str| xp("list", json!({"project": project})).unwrap()["experiments"].as_array().unwrap().clone();

    assert!(xp("list", json!({})).unwrap_err().contains("belong to a project"));
    assert!(list("p-1").is_empty());
    let made =
        xp("create", json!({"project": "p-1", "title": "Kinase runs", "question": "Which model wins?"})).unwrap();
    let id = made["id"].as_str().unwrap().to_string();
    assert_eq!((made["status"].as_str(), made["by"].as_str()), (Some("planned"), Some("you")));
    assert!(made.get("blocks").is_none());
    assert!(list("p-2").is_empty());
    assert!(xp("create", json!({"project": "p-1", "title": " "})).unwrap_err().contains("needs a title"));

    let x = xp("status", json!({"project": "p-1", "id": id, "status": "running"})).unwrap();
    assert!(x["started"].is_number() && x["chats"] == json!([]));
    assert!(xp("status", json!({"project": "p-1", "id": id, "status": "paused"})).is_err());
    xp("edit", json!({"project": "p-1", "id": id, "title": "Kinase runs on the 4090"})).unwrap();
    let got = xp("get", json!({"project": "p-1", "id": id})).unwrap();
    assert_eq!(
        (got["title"].as_str(), got["version"].as_u64(), got["blocks"].clone()),
        (Some("Kinase runs on the 4090"), Some(3), json!([]))
    );
    assert_eq!(list("p-1").len(), 1);
    assert!(home.join("projects/p-1/experiments").join(format!("{id}.json")).is_file());

    xp("remove", json!({"project": "p-1", "id": id})).unwrap();
    assert!(list("p-1").is_empty());
    assert!(xp("get", json!({"project": "p-1", "id": id})).unwrap_err().contains("no experiment"));
    assert!(xp("get", json!({"project": "../x", "id": id})).is_err());

    let dir = tmp.path().join("space-work");
    std::fs::create_dir_all(&dir).unwrap();
    let mut spaces = leeway_core::space::Spaces::default();
    let space = spaces
        .create(leeway_core::space::Draft {
            name: "Fresh Space".into(),
            workdir: Some(leeway_core::project::Folder::local(&dir)),
            ..Default::default()
        })
        .unwrap();
    spaces.save(&home.join("spaces.json")).unwrap();
    let made = xp("create", json!({"space": space.id, "title": "Scoped experiment"})).unwrap();
    let scoped_id = made["id"].as_str().unwrap();
    assert!(home.join("spaces").join(&space.id).join("experiments").join(format!("{scoped_id}.json")).is_file());
    assert!(!home.join("projects").join(&space.id).exists());
    assert!(xp("get", json!({"project": space.id, "id": scoped_id})).is_err());
    assert!(xp("get", json!({"project": format!("space:{}",space.id), "id": scoped_id})).is_err());
    assert!(xp("list", json!({"project":"p-1", "space":space.id})).is_err());
    assert!(xp("list", json!({"space":"space-missing"})).is_err());
}
