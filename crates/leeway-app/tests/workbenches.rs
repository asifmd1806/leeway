//! Workbenches through the backend the windows share: Settings installs one that ships with Leeway, a project picks
//! it and its new sessions get it (its tools, its instructions, its panels and its MCP servers), a session without a
//! project gets none, a panel runs with the session's folders, a workbench's own settings sign in to its MCP server or
//! keep an API key, a removed workbench is neither offered nor used, and uninstalling leaves later sessions without it.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Plugin;
use leeway_core::provider::Provider;
use leeway_core::testing::{call as tool_call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::net::TcpListener;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn until(rx: &mpsc::Receiver<Value>, kind: &str) -> Vec<Value> {
    let mut seen = vec![];
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(30)).expect("events");
        let done = ev["kind"] == kind;
        seen.push(ev);
        if done {
            return seen;
        }
    }
}

fn no_plugins() -> Vec<Box<dyn Plugin>> {
    vec![]
}

#[test]
fn install_use_narrow_and_uninstall() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(work.join("paper")).unwrap();
    let work = work.canonicalize().unwrap();
    std::fs::write(work.join("paper/main.tex"), "\\documentclass{article}\n\\title{Open models on one GPU}\n").unwrap();
    let workdir = work.display().to_string();

    // alphaXiv stands at an address nothing answers, so sessions that use Research start without it, at once.
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let alphaxiv = format!("http://{}/mcp/v1", closed.local_addr().unwrap());
    drop(closed);
    std::env::set_var("LEEWAY_ALPHAXIV_URL", &alphaxiv);
    std::env::set_var("NO_PROXY", "127.0.0.1,localhost");
    std::env::set_var("no_proxy", "127.0.0.1,localhost");

    // Protein was removed: a copy installed before is left on disk and not used.
    std::fs::create_dir_all(home.join("workbenches/protein")).unwrap();
    std::fs::write(home.join("workbenches/protein/workbench.json"), r#"{"name":"protein","version":"0.2.0"}"#).unwrap();

    // The model runs the tests, then answers.
    let model = ScriptedProvider::new(vec![
        tool_call("c1", "run_tests", json!({"command": "echo '3 passed'"})),
        reply("SAFE: runs the tests"),
        reply("All 3 pass."),
        reply("\"Run the tests\""),
    ]);
    let m = model.clone();
    let base = leeway_app::standard_registry(no_plugins);
    let registry: BaseRegistry = Arc::new(move |config, cwd, purpose| {
        let mut r = base(config, cwd, purpose)?;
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

    // Settings lists the ones that ship (Studio only with the `studio` feature), none installed; Protein isn't
    // offered, and its old folder is no error.
    let list = call("list_workbenches", json!({})).unwrap();
    let rows = list["workbenches"].as_array().unwrap();
    let names: Vec<&str> = rows.iter().map(|r| r["name"].as_str().unwrap()).collect();
    let shipped: &[&str] = if cfg!(feature = "studio") {
        &["dev", "research", "security", "studio"]
    } else {
        &["dev", "research", "security"]
    };
    assert_eq!(names, shipped);
    assert!(rows.iter().all(|r| r["installed"] == false && r["bundled"] == true));
    assert_eq!(list["errors"], json!([]));
    let research = rows.iter().find(|r| r["name"] == "research").unwrap();
    let panels: Vec<&str> = research["panels"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect();
    assert_eq!(panels, ["library", "experiments", "papers"]);
    assert_eq!(research["mcp_servers"], json!(["alphaxiv"]));
    assert!(research["network"].as_array().unwrap().iter().any(|h| h == "api.alphaxiv.org"));
    assert!(call("install_workbench", json!({"name": "protein"})).unwrap_err().contains("no workbench named"));

    // A session with nothing installed has no workbenches.
    let opened = call("new_session", json!({"workdir": workdir})).unwrap();
    assert_eq!(opened["workbenches"], json!([]));
    assert_eq!(call("session_workbenches", json!({})).unwrap(), json!([]));

    // Install both; installing again is refused unless it replaces.
    assert_eq!(call("install_workbench", json!({"name": "research"})).unwrap()["name"], "research");
    call("install_workbench", json!({"name": "dev"})).unwrap();
    assert!(call("install_workbench", json!({"name": "dev"})).unwrap_err().contains("already installed"));
    call("install_workbench", json!({"name": "dev", "replace": true})).unwrap();
    assert!(call("install_workbench", json!({"name": "chemistry"})).unwrap_err().contains("no workbench named"));
    assert!(call("install_workbench", json!({})).is_err());
    let list = call("list_workbenches", json!({})).unwrap();
    assert!(list["workbenches"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["name"] == "dev" || r["name"] == "research")
        .all(|r| r["installed"] == true && r["update"] == false));
    // Installing writes the skills and instructions the session reads; the code is in Leeway itself.
    assert!(home.join("workbenches/dev/INSTRUCTIONS.md").is_file());
    assert!(!home.join("workbenches/dev/skills").exists(), "Dev ships no skills");
    assert!(home.join("workbenches/research/skills/find-papers/SKILL.md").is_file());
    assert!(home.join("workbenches/protein/workbench.json").is_file());

    // A session without a project gets no workbench, even with both installed.
    let opened = call("new_session", json!({"workdir": workdir})).unwrap();
    assert_eq!(opened["workbenches"], json!([]));
    assert_eq!(call("session_workbenches", json!({})).unwrap(), json!([]));
    let activity = serde_json::to_string(&call("session_activity", json!({})).unwrap()).unwrap();
    assert!(!activity.contains("run_tests"), "{activity}");

    // A project picks one; its new sessions get it, with its tools and instructions.
    // Each project has a folder of its own: a folder has one project.
    let folder = json!({"kind": "local", "path": work});
    let own = |name: &str| {
        let d = work.join(name);
        std::fs::create_dir_all(&d).unwrap();
        json!({"kind": "local", "path": d})
    };
    let p = call("create_project", json!({"name": "Lab", "workdir": own("lab"), "workbench": "dev"})).unwrap();
    assert_eq!(p["workbench"], "dev");
    let opened = call("new_session", json!({"workdir": "", "project": "lab"})).unwrap();
    assert_eq!(opened["workbenches"], json!(["dev"]));
    let wbs = call("session_workbenches", json!({})).unwrap();
    assert_eq!(wbs.as_array().unwrap().len(), 1);
    let panels = wbs[0]["panels"].as_array().unwrap();
    assert!(panels.iter().any(|p| p["id"] == "git" && p["view"] == "review"), "{wbs}");
    assert_eq!(panels.len(), 1, "{wbs}");
    assert!(!panels.iter().any(|p| p["view"] == "files" || p["view"] == "terminal"), "{wbs}");
    let activity = serde_json::to_string(&call("session_activity", json!({})).unwrap()).unwrap();
    assert!(activity.contains("run_tests"), "{activity}");
    assert!(activity.contains("workbench"), "{activity}");
    assert!(call("workbench_panel", json!({"workbench": "research", "panel": "papers"}))
        .unwrap_err()
        .contains("does not use"));

    {
        call("send_message", json!({"text": "run the tests"})).unwrap();
        let seen = until(&rx, "turn_end");
        assert!(seen.iter().any(|e| e["kind"] == "session"));
        // The model was told about the workbench and got the tool's answer.
        let first = model.requests()[0].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
        assert!(first.contains("workbench_instructions"), "{first}");
        // (The request between is the Auto mode's check of the tool call.)
        let second = model.requests()[2].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
        assert!(second.contains("3 passed"), "{second}");
        // Dev has no Tests panel: the run's result went to the model only.
        assert!(call("workbench_panel", json!({"workbench": "dev", "panel": "tests"})).is_err());
        assert!(call("workbench_panel", json!({"workbench": "dev", "panel": "nope"})).is_err());
    }

    // A project keeps the workbench it was created with: an edit can't change it.
    let id = p["id"].as_str().unwrap();
    let err = call("update_project", json!({"id": id, "edit": {"workbench": "research"}})).unwrap_err();
    assert!(format!("{err:?}").contains("can't be changed"), "{err:?}");
    assert!(call("update_project", json!({"id": id, "edit": {"workbench": null}})).is_err());
    let p = call("update_project", json!({"id": id, "edit": {"name": "Lab", "workbench": "dev"}})).unwrap();
    assert_eq!(p["workbench"], "dev");
    let p = call("update_project", json!({"id": id, "edit": {"pinned": true}})).unwrap();
    assert_eq!(p["workbench"], "dev");

    // Research: its panels, and alphaXiv among the project's MCP servers. Its sessions open though alphaXiv can't
    // be reached.
    let r = call("create_project", json!({"name": "Papers", "workdir": folder, "workbench": "research"})).unwrap();
    assert_eq!(
        call("new_session", json!({"workdir": "", "project": "papers"})).unwrap()["workbenches"],
        json!(["research"])
    );
    let wbs = call("session_workbenches", json!({})).unwrap();
    assert_eq!(wbs[0]["mcp_servers"], json!(["alphaxiv"]), "{wbs}");
    let papers = call("workbench_panel", json!({"workbench": "research", "panel": "papers"})).unwrap();
    assert_eq!(papers["items"][0]["title"], "Open models on one GPU", "{papers}");
    // The Library is drawn by the app from its own library command.
    let panels = wbs[0]["panels"].as_array().unwrap();
    assert!(panels.iter().any(|p| p["id"] == "library" && p["view"] == "library"), "{wbs}");
    assert!(call("workbench_panel", json!({"workbench": "research", "panel": "library"}))
        .unwrap_err()
        .contains("the app fills"));
    // So are the Experiments.
    assert!(panels.iter().any(|p| p["id"] == "experiments" && p["view"] == "experiments"), "{wbs}");
    assert!(call("workbench_panel", json!({"workbench": "research", "panel": "experiments"}))
        .unwrap_err()
        .contains("the app fills"));
    let mcp = call("project_mcp", json!({"action": "list", "args": {"project": r["id"]}})).unwrap();
    let ax = mcp.as_array().unwrap().iter().find(|m| m["name"] == "alphaxiv").cloned().unwrap();
    assert_eq!(ax["from"], "workbench:research", "{mcp}");

    // Research's own settings: alphaXiv signs in, or takes an API key, once for every project.
    let ws = |action: &str, args: Value| call("workbench_settings", json!({"action": action, "args": args}));
    let s = ws("list", json!({"workbench": "research"})).unwrap();
    assert_eq!(s["title"], "Research");
    assert_eq!((s["mcp"][0]["name"].clone(), s["mcp"][0]["title"].clone()), (json!("alphaxiv"), json!("alphaXiv")));
    assert_eq!(s["mcp"][0]["url"], alphaxiv.as_str());
    assert_eq!(s["mcp"][0]["api_key_url"], "https://alphaxiv.org/docs/mcp");
    assert_eq!((s["mcp"][0]["signs_in"].clone(), s["mcp"][0]["signed_in"].clone()), (json!(true), json!(false)));
    let s = ws("key", json!({"workbench": "research", "name": "alphaxiv", "key": "ax-test-key"})).unwrap();
    assert_eq!((s["mcp"][0]["signed_in"].clone(), s["mcp"][0]["api_key"].clone()), (json!(true), json!(true)), "{s}");
    // The key is kept encrypted, like every saved key and sign-in.
    let auth = std::fs::read_to_string(home.join("auth/mcp.json")).unwrap();
    assert!(!auth.contains("ax-test-key") && auth.contains("leeway_secret"), "{auth}");
    let opened = leeway_secrets::Vault::at(&home).read(&home.join("auth/mcp.json")).unwrap().unwrap();
    assert!(opened.contains("ax-test-key"), "{opened}");
    let s = ws("logout", json!({"workbench": "research", "name": "alphaxiv"})).unwrap();
    assert_eq!(s["mcp"][0]["signed_in"], false, "{s}");
    assert!(s["mcp"][0].get("api_key").is_none(), "{s}");
    assert!(ws("key", json!({"workbench": "research", "name": "nope", "key": "k"}))
        .unwrap_err()
        .contains("no MCP server"));
    assert!(ws("list", json!({"workbench": "protein"})).unwrap_err().contains("no workbench called protein"));
    assert!(ws("dance", json!({"workbench": "research"})).is_err());

    // No workbench: the project's sessions get none.
    let bare = call("create_project", json!({"name": "Lab plain", "workdir": own("plain")})).unwrap();
    assert!(bare.get("workbench").is_none() || bare["workbench"].is_null(), "{bare}");
    assert_eq!(call("new_session", json!({"workdir": "", "project": "lab plain"})).unwrap()["workbenches"], json!([]));

    // A project made with Protein before it was removed opens without a workbench, though its old folder is still there.
    call("create_project", json!({"name": "Lab protein", "workdir": own("protein"), "workbench": "protein"})).unwrap();
    assert_eq!(
        call("new_session", json!({"workdir": "", "project": "lab protein"})).unwrap()["workbenches"],
        json!([])
    );

    // Uninstalled: new sessions go without it, and Settings offers it again.
    call("uninstall_workbench", json!({"name": "dev"})).unwrap();
    assert!(call("uninstall_workbench", json!({"name": "dev"})).is_err());
    assert!(call("uninstall_workbench", json!({"name": "protein"})).is_err());
    assert_eq!(call("new_session", json!({"workdir": "", "project": "lab"})).unwrap()["workbenches"], json!([]));
    let list = call("list_workbenches", json!({})).unwrap();
    let dev = list["workbenches"].as_array().unwrap().iter().find(|r| r["name"] == "dev").cloned().unwrap();
    assert_eq!(dev["installed"], false);
}
