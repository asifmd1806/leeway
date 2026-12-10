//! Workbenches through the backend the windows share: Settings installs one that ships with Leeway, a new session
//! picks it up (its tools, its instructions and its panels), a project can choose fewer, a panel runs with the
//! session's folders, and uninstalling leaves later sessions without it.

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Plugin;
use leeway_core::provider::Provider;
use leeway_core::testing::{call as tool_call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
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

fn have(program: &str) -> bool {
    leeway_core::workbench::on_path(program).is_some()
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

    // The open session keeps what it started with; a new one gets both, with their tools and instructions.
    assert_eq!(call("session_workbenches", json!({})).unwrap(), json!([]));
    let opened = call("new_session", json!({"workdir": workdir})).unwrap();
    assert_eq!(opened["workbenches"], json!(["dev", "protein"]));
    let wbs = call("session_workbenches", json!({})).unwrap();
    assert_eq!(wbs.as_array().unwrap().len(), 2);
    assert_eq!(wbs[1]["starters"].as_array().unwrap().len(), 3);
    let activity = serde_json::to_string(&call("session_activity", json!({})).unwrap()).unwrap();
    assert!(activity.contains("protein_fold"), "{activity}");
    assert!(activity.contains("workbench"), "{activity}");

    if have("python3") || have("python") {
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

        if have("git") {
            let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(&work).output().unwrap().status.success());
            git(&["init", "-q"]);
            std::fs::write(work.join("a.txt"), "one\n").unwrap();
            let changes = call("workbench_panel", json!({"workbench": "dev", "panel": "changes"})).unwrap();
            let items = changes["items"].as_array().unwrap();
            assert!(items.iter().any(|i| i["title"] == "a.txt"), "{changes}");
        }
    }

    // A project can choose fewer; a session in it gets only those.
    let folder = json!({"kind": "local", "path": work});
    let p = call("create_project", json!({"name": "Lab", "workdir": folder, "workbenches": ["protein"]})).unwrap();
    assert_eq!(p["workbenches"], json!(["protein"]));
    let opened = call("new_session", json!({"workdir": "", "project": "lab"})).unwrap();
    assert_eq!(opened["workbenches"], json!(["protein"]));
    assert!(call("workbench_panel", json!({"workbench": "dev", "panel": "changes"})).unwrap_err().contains("does not use"));
    // Back to every installed one.
    let id = p["id"].as_str().unwrap();
    let p = call("update_project", json!({"id": id, "edit": {"workbenches": null}})).unwrap();
    assert!(p.get("workbenches").is_none() || p["workbenches"].is_null(), "{p}");
    assert_eq!(call("new_session", json!({"workdir": "", "project": "lab"})).unwrap()["workbenches"], json!(["dev", "protein"]));

    // Uninstalled: new sessions go without it, and Settings offers it again.
    call("uninstall_workbench", json!({"name": "protein"})).unwrap();
    assert!(call("uninstall_workbench", json!({"name": "protein"})).is_err());
    assert_eq!(call("new_session", json!({"workdir": workdir})).unwrap()["workbenches"], json!(["dev"]));
    let list = call("list_workbenches", json!({})).unwrap();
    let protein = list["workbenches"].as_array().unwrap().iter().find(|r| r["name"] == "protein").cloned().unwrap();
    assert_eq!(protein["installed"], false);
}

/// The workbenches' own tests (Python's unittest), run here so CI runs them with the rest.
#[test]
fn bundled_workbench_scripts_pass_their_tests() {
    let python = ["python3", "python"].into_iter().find(|p| have(p));
    let Some(python) = python else {
        eprintln!("no Python on PATH; the workbench scripts' tests are skipped");
        return;
    };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../workbenches");
    let out = Command::new(python)
        .args(["-m", "unittest", "discover", "-s", "tests"])
        .current_dir(&root)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env_remove("LEEWAY_ESMFOLD_URL")
        .env_remove("LEEWAY_SESSION")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}
