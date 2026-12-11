//! Workbenches through the backend the windows share: Settings installs one that ships with Leeway, a project picks
//! it and its new sessions get it (its tools, its instructions and its panels), a session without a project gets none,
//! a panel runs with the session's folders, and uninstalling leaves later sessions without it.

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Plugin;
use leeway_core::provider::Provider;
use leeway_core::testing::{call as tool_call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::io::{Read, Write};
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
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let work = work.canonicalize().unwrap();
    let workdir = work.display().to_string();

    // A stand-in for ESMFold that answers every request with a ten-residue structure (pLDDT 0.9 as ESM Atlas gives it).
    let fold = TcpListener::bind("127.0.0.1:0").unwrap();
    std::env::set_var("LEEWAY_ESMFOLD_URL", format!("http://{}/fold", fold.local_addr().unwrap()));
    std::env::set_var("NO_PROXY", "127.0.0.1,localhost");
    std::env::set_var("no_proxy", "127.0.0.1,localhost");
    std::thread::spawn(move || {
        let pdb: String = (1..=10)
            .map(|i| format!("ATOM  {i:5}  CA  ALA A{i:4}    {:8.3}{:8.3}{:8.3}  1.00  0.90           C\n", i as f64 * 3.8, 0.0, 0.0))
            .collect::<String>()
            + "END\n";
        for stream in fold.incoming() {
            let mut s = stream.unwrap();
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{pdb}", pdb.len());
        }
    });

    // The model folds a sequence, then answers.
    let model = ScriptedProvider::new(vec![
        tool_call("c1", "protein_fold", json!({"sequence": "MKTAYIAKQR", "name": "tiny"})),
        reply("SAFE: folds a sequence"),
        reply("Folded; mean pLDDT 90."),
        reply("\"Fold a peptide\""),
    ]);
    let m = model.clone();
    let base = leeway_app::standard_registry(no_plugins);
    let registry: BaseRegistry = Arc::new(move |config, cwd, purpose| {
        let mut r = base(config, cwd, purpose)?;
        let m = m.clone();
        r.add_provider("scripted", Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)));
        Ok(r)
    });
    let (tx, rx) = mpsc::channel::<Value>();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| b.call(cmd, args);

    // Settings lists the two that ship, neither installed.
    let list = call("list_workbenches", json!({})).unwrap();
    let rows = list["workbenches"].as_array().unwrap();
    let names: Vec<&str> = rows.iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["dev", "protein"]);
    assert!(rows.iter().all(|r| r["installed"] == false && r["bundled"] == true));
    let protein = rows.iter().find(|r| r["name"] == "protein").unwrap();
    assert_eq!(protein["panels"].as_array().unwrap().len(), 2);
    assert!(protein["tools"].as_array().unwrap().iter().any(|t| t == "protein_fold"));
    assert!(protein["network"].as_array().unwrap().iter().any(|h| h.as_str().unwrap().contains("esmatlas")));

    // A session with nothing installed has no workbenches.
    let opened = call("new_session", json!({"workdir": workdir})).unwrap();
    assert_eq!(opened["workbenches"], json!([]));
    assert_eq!(call("session_workbenches", json!({})).unwrap(), json!([]));

    // Install both; installing again is refused unless it replaces.
    assert_eq!(call("install_workbench", json!({"name": "protein"})).unwrap()["name"], "protein");
    call("install_workbench", json!({"name": "dev"})).unwrap();
    assert!(call("install_workbench", json!({"name": "dev"})).unwrap_err().contains("already installed"));
    call("install_workbench", json!({"name": "dev", "replace": true})).unwrap();
    assert!(call("install_workbench", json!({"name": "chemistry"})).unwrap_err().contains("no workbench named"));
    assert!(call("install_workbench", json!({})).is_err());
    let list = call("list_workbenches", json!({})).unwrap();
    assert!(list["workbenches"].as_array().unwrap().iter().all(|r| r["installed"] == true && r["update"] == false));
    // Installing writes the skills and instructions the session reads; the code is in Leeway itself.
    assert!(home.join("workbenches/dev/INSTRUCTIONS.md").is_file());
    assert!(home.join("workbenches/dev/skills/fix-failing-tests/SKILL.md").is_file());
    assert!(home.join("workbenches/protein/workbench.json").is_file());

    // A session without a project gets no workbench, even with both installed.
    assert_eq!(call("session_workbenches", json!({})).unwrap(), json!([]));
    let opened = call("new_session", json!({"workdir": workdir})).unwrap();
    assert_eq!(opened["workbenches"], json!([]));
    assert_eq!(call("session_workbenches", json!({})).unwrap(), json!([]));
    let activity = serde_json::to_string(&call("session_activity", json!({})).unwrap()).unwrap();
    assert!(!activity.contains("protein_fold"), "{activity}");

    // A project picks one; its new sessions get it, with its tools and instructions.
    let folder = json!({"kind": "local", "path": work});
    let p = call("create_project", json!({"name": "Lab", "workdir": folder, "workbench": "protein"})).unwrap();
    assert_eq!(p["workbench"], "protein");
    let opened = call("new_session", json!({"workdir": "", "project": "lab"})).unwrap();
    assert_eq!(opened["workbenches"], json!(["protein"]));
    let wbs = call("session_workbenches", json!({})).unwrap();
    assert_eq!(wbs.as_array().unwrap().len(), 1);
    assert_eq!(wbs[0]["starters"].as_array().unwrap().len(), 3);
    let activity = serde_json::to_string(&call("session_activity", json!({})).unwrap()).unwrap();
    assert!(activity.contains("protein_fold"), "{activity}");
    assert!(activity.contains("workbench"), "{activity}");
    assert!(call("workbench_panel", json!({"workbench": "dev", "panel": "tests"})).unwrap_err().contains("does not use"));

    {
        // Before the first message the session has no folder yet: the panel still runs.
        let jobs = call("workbench_panel", json!({"workbench": "protein", "panel": "jobs"})).unwrap();
        assert_eq!(jobs["items"], json!([]), "{jobs}");

        call("send_message", json!({"text": "fold MKTAYIAKQR"})).unwrap();
        let seen = until(&rx, "turn_end");
        assert!(seen.iter().any(|e| e["kind"] == "session"));
        // The model was told about the workbench and got the tool's answer.
        let first = model.requests()[0].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
        assert!(first.contains("workbench_instructions"), "{first}");
        // (The request between is the Auto mode's check of the tool call.)
        let second = model.requests()[2].iter().map(|i| i.text()).collect::<Vec<_>>().join("\n");
        assert!(second.contains("tiny.pdb"), "{second}");
        assert!(work.join("structures/tiny.pdb").is_file());
        // The job queue shows the fold, kept in the session's folder, and the viewer has the structure.
        let jobs = call("workbench_panel", json!({"workbench": "protein", "panel": "jobs"})).unwrap();
        assert_eq!(jobs["items"].as_array().unwrap().len(), 1, "{jobs}");
        assert_eq!(jobs["items"][0]["status"], "ok", "{jobs}");
        let structures = call("workbench_panel", json!({"workbench": "protein", "panel": "structure"})).unwrap();
        let first = &structures["structures"][0];
        assert_eq!(first["atoms"].as_array().unwrap().len(), 10, "{structures}");
        assert_eq!(first["confidence"], "plddt", "{structures}");
        assert!(call("workbench_panel", json!({"workbench": "protein", "panel": "nope"})).is_err());
    }

    // A project keeps the workbench it was created with: an edit can't change it.
    let id = p["id"].as_str().unwrap();
    let err = call("update_project", json!({"id": id, "edit": {"workbench": "dev"}})).unwrap_err();
    assert!(format!("{err:?}").contains("can't be changed"), "{err:?}");
    assert!(call("update_project", json!({"id": id, "edit": {"workbench": null}})).is_err());
    let p = call("update_project", json!({"id": id, "edit": {"name": "Lab", "workbench": "protein"}})).unwrap();
    assert_eq!(p["workbench"], "protein");
    let p = call("update_project", json!({"id": id, "edit": {"pinned": true}})).unwrap();
    assert_eq!(p["workbench"], "protein");
    // Another workbench: Dev has the Changes view (the app draws it) and Tests. Files and terminals are the app's own,
    // in every session's panel, so no workbench lists them.
    let dev = call("create_project", json!({"name": "Lab dev", "workdir": folder, "workbench": "dev"})).unwrap();
    assert_eq!(dev["workbench"], "dev");
    assert_eq!(call("new_session", json!({"workdir": "", "project": "lab dev"})).unwrap()["workbenches"], json!(["dev"]));
    let wbs = call("session_workbenches", json!({})).unwrap();
    let panels = wbs[0]["panels"].as_array().unwrap();
    assert!(panels.iter().any(|p| p["id"] == "git" && p["view"] == "review"), "{wbs}");
    assert!(!panels.iter().any(|p| p["view"] == "files" || p["view"] == "terminal"), "{wbs}");
    // No workbench: the project's sessions get none.
    let bare = call("create_project", json!({"name": "Lab plain", "workdir": folder})).unwrap();
    assert!(bare.get("workbench").is_none() || bare["workbench"].is_null(), "{bare}");
    assert_eq!(call("new_session", json!({"workdir": "", "project": "lab plain"})).unwrap()["workbenches"], json!([]));

    // Uninstalled: new sessions go without it, and Settings offers it again.
    call("uninstall_workbench", json!({"name": "protein"})).unwrap();
    assert!(call("uninstall_workbench", json!({"name": "protein"})).is_err());
    assert_eq!(call("new_session", json!({"workdir": "", "project": "lab"})).unwrap()["workbenches"], json!([]));
    let list = call("list_workbenches", json!({})).unwrap();
    let protein = list["workbenches"].as_array().unwrap().iter().find(|r| r["name"] == "protein").cloned().unwrap();
    assert_eq!(protein["installed"], false);
}
