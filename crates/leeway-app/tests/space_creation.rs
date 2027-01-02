//! Creation-time resource inventory and independent Space selection go through the same command handler as the window.
#![allow(clippy::unwrap_used)]
use leeway_app::{Backend, BaseRegistry, Sink};
use leeway_core::plugin::Registry;
use leeway_market::Store;
use serde_json::{json, Value};
use std::sync::Arc;

#[test]
fn local_space_creation_scopes_and_validates_resources() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    let work = tmp.path().join("work");
    let other = tmp.path().join("other");
    for dir in [&home, &work, &other] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::create_dir_all(work.join(".leeway/skills/workspace-skill")).unwrap();
    std::fs::write(
        work.join(".leeway/skills/workspace-skill/SKILL.md"),
        "---\nname: workspace-skill\ndescription: Chosen folder\n---\ncontent",
    )
    .unwrap();
    let store = Store::at(&home);
    let make_plugin = |name: &str, scoped: bool| {
        let dir = tmp.path().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("plugin.json"), json!({"name": name}).to_string()).unwrap();
        store.install_scoped(dir.to_str().unwrap(), tmp.path(), scoped).unwrap().id
    };
    let eligible = make_plugin("eligible", true);
    let disabled = make_plugin("disabled", true);
    let global = make_plugin("global", false);
    let broken = make_plugin("broken", true);
    store.set_enabled(&disabled, false).unwrap();
    let installed = store.find_installed(&broken).unwrap();
    std::fs::write(installed.dir.join("plugin.json"), "{").unwrap();

    // The inventory is independent of the model/provider. Count registry use around the actual commands.
    let probes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = probes.clone();
    let registry: BaseRegistry = Arc::new(move |config, cwd, _| {
        counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(Registry::core(config, cwd))
    });
    let sink: Sink = Arc::new(|_| {});
    let backend = Backend::new(registry, vec![], sink);
    let call = |name: &str, args: Value| backend.call(name, args);
    let folder = |p: &std::path::Path| json!({"kind": "local", "path": p});
    let initial_probes = probes.load(std::sync::atomic::Ordering::Relaxed);
    let inventory = call("space_creation_resources", json!({"workdir": folder(&work)})).unwrap();
    assert!(inventory["skills"].as_array().unwrap().iter().any(|r| r["name"] == "workspace-skill"));
    for name in ["browser", "computer-use"] {
        let rows: Vec<_> = inventory["skills"].as_array().unwrap().iter().filter(|r| r["name"] == name).collect();
        assert_eq!(rows.len(), 1, "{inventory}");
        assert_eq!(rows[0]["kind"], "builtin");
    }
    let unrelated = call("space_creation_resources", json!({"workdir": folder(&other)})).unwrap();
    assert!(!unrelated["skills"].as_array().unwrap().iter().any(|r| r["name"] == "workspace-skill"));
    let row = |id: &str| inventory["plugins"].as_array().unwrap().iter().find(|r| r["id"] == id).unwrap();
    assert_eq!(row(&eligible)["project_only"], true);
    assert_eq!(row(&disabled)["enabled"], false);
    assert_eq!(row(&global)["project_only"], false);
    assert!(row(&broken)["error"].is_string());
    let ssh = json!({"kind": "ssh", "host": "box", "path": "/srv"});
    assert!(call("space_creation_resources", json!({"workdir": ssh})).unwrap_err().contains("not available"));
    assert_eq!(probes.load(std::sync::atomic::Ordering::Relaxed), initial_probes);
    let draft = json!({"name": "Space", "workdir": folder(&work)});
    for rejected in [disabled.as_str(), broken.as_str(), "missing"] {
        assert!(call("create_space_with_resources", json!({"draft": draft, "plugins": [rejected]})).is_err());
        assert_eq!(call("list_spaces", json!({})).unwrap(), json!([]));
    }
    assert!(call("create_space_with_resources", json!({"draft": {"name": "Remote", "workdir": ssh}, "plugins": []}))
        .is_err());
    assert!(call(
        "create_space_with_resources",
        json!({"draft": {"name": "Bot", "kind": "bot", "workdir": folder(&work)}, "plugins": []})
    )
    .is_err());
    let skill = inventory["skills"].as_array().unwrap().iter().find(|r| r["name"] == "workspace-skill").unwrap()["selection"].clone();
    let wrong = json!({"name":"workspace-skill", "origin":"project", "path":"cwd/.leeway/skills/elsewhere/SKILL.md"});
    assert!(call("create_space_with_resources", json!({"draft":draft, "skills":[wrong]})).is_err());
    let created = call("create_space_with_resources", json!({"draft": draft, "plugins": [eligible, eligible, global], "skills": [skill]})).unwrap();
    let mut expected = vec![eligible.clone(), global.clone()];
    expected.sort();
    assert_eq!(created["plugins"], json!(expected));
    assert_eq!(created["skills"], json!([skill]));
    let attached = call("space_resource_inventory", json!({"id":created["id"]})).unwrap();
    assert_eq!(attached["selected_skills"], json!([skill]));
    assert_eq!(attached["selected_plugins"], json!(expected));
    let claimed = leeway_core::space::claim(created["id"].as_str().unwrap(), false).unwrap();
    assert!(call("update_space_resources", json!({"id":created["id"], "skills":[], "plugins":[]})).is_err());
    drop(claimed);
    call("update_space_resources", json!({"id":created["id"], "skills":[skill], "plugins":[eligible]})).unwrap();
    assert!(store.find_installed(&global).unwrap().enabled);
    assert!(!store.find_installed(&global).unwrap().project_only);
    // An unavailable selected ref can be retained and removed without substitution.
    std::fs::remove_file(work.join(".leeway/skills/workspace-skill/SKILL.md")).unwrap();
    call("update_space_resources", json!({"id":created["id"], "skills":[skill], "plugins":[eligible]})).unwrap();
    let saved_config = leeway_core::space::Spaces::load(&leeway_core::space::default_path()).unwrap();
    let space = saved_config.get(created["id"].as_str().unwrap()).unwrap();
    let mut cfg = leeway_core::Config::default();
    space.apply(&mut cfg).unwrap();
    assert!(Registry::core(&cfg, &work).skills(&work).is_empty());
    assert!(created["primary_session_id"].is_string());
    let saved = call("list_spaces", json!({})).unwrap();
    assert_eq!(call("list_projects", json!({})).unwrap(), json!([]));
    assert!(
        !home.join("projects.json").exists()
            || !std::fs::read_to_string(home.join("projects.json")).unwrap().contains(created["id"].as_str().unwrap())
    );
    assert_eq!(saved[0]["plugins"], json!([eligible]));
    assert!(!store.find_installed(&disabled).unwrap().enabled);
    assert!(!store.find_installed(&global).unwrap().project_only);
    assert!(store.find_installed(&eligible).unwrap().project_only);
}
