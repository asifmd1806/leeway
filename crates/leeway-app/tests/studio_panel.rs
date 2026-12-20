//! Studio's Edit panel: the agent makes an edit and puts clips on it, the person moves, trims and splits them on the
//! panel, and the agent's undo and the panel's undo take back each other's changes. The Media panel lists the
//! project's recordings and adds one to the edit; the Exports panel lists what the edit was exported to.
#![allow(clippy::unwrap_used)]
#![cfg(feature = "studio")]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Plugin;
use leeway_core::provider::Provider;
use leeway_core::testing::{call as tool_call, reply, ScriptedProvider};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn no_plugins() -> Vec<Box<dyn Plugin>> {
    vec![]
}

fn until(rx: &mpsc::Receiver<Value>, kind: &str) {
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(60)).expect("events");
        if ev["kind"] == kind {
            return;
        }
    }
}

#[test]
fn the_person_and_the_agent_share_an_edit() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let work = work.canonicalize().unwrap();

    let model =
        ScriptedProvider::new(vec![tool_call("c1", "studio_edit_new", json!({"name": "Recap"})), reply("Made it.")]);
    let m = model.clone();
    let base_reg = leeway_app::standard_registry(no_plugins);
    let registry: BaseRegistry = Arc::new(move |config, cwd, purpose| {
        let mut r = base_reg(config, cwd, purpose)?;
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
    call("install_workbench", json!({"name": "studio"})).unwrap();
    let p = call(
        "create_project",
        json!({"name": "Launch", "workdir": {"kind": "local", "path": work}, "workbench": "studio"}),
    )
    .unwrap();
    let project = p["id"].as_str().unwrap().to_string();
    let studio = |action: &str, args: Value| {
        let mut args = args;
        args["project"] = json!(project);
        b.call("studio", json!({"action": action, "args": args}))
    };
    assert_eq!(studio("edits", json!({})).unwrap()["edits"], json!([]));

    call("new_session", json!({"workdir": "", "project": project})).unwrap();
    call("set_permission", json!({"mode": "bypass"})).unwrap();
    call("send_message", json!({"text": "Make an edit called Recap."})).unwrap();
    until(&rx, "turn_end");
    let edits = studio("edits", json!({})).unwrap();
    assert_eq!(edits["edits"][0]["name"], "Recap", "{edits}");
    let folder = edits["edits"][0]["folder"].as_str().unwrap().to_string();

    // The agent puts two colour clips on it.
    let s = studio("state", json!({"edit": folder})).unwrap();
    let clips = json!([
        {"op": "add_color", "track_id": "tint", "segment_id": "red", "material_id": "red-colour", "start": 0, "duration": 1_000_000, "color": "#FF0000"},
        {"op": "add_color", "track_id": "tint", "segment_id": "blue", "material_id": "blue-colour", "start": 1_000_000, "duration": 1_000_000, "color": "#0000FF"}
    ]);
    model.push(vec![
        tool_call("c2", "studio_draft_apply", json!({"expected_revision": s["revision"], "requests": clips})),
        reply("Added."),
    ]);
    call("send_message", json!({"text": "Put a red and a blue clip on it."})).unwrap();
    until(&rx, "turn_end");
    let s = studio("state", json!({"edit": folder})).unwrap();
    assert_eq!(s["duration"], 2_000_000, "{s}");

    // The person moves the blue clip on, trims the red one and splits the blue one at the playhead.
    let change = |s: &Value, c: Value| {
        studio("change", json!({"edit": folder, "revision": s["revision"], "change": c})).unwrap()
    };
    let s = change(&s, json!({"kind": "move", "moves": [{"clip": "blue", "lane": "tint", "start": 3_000_000}]}));
    assert_eq!(s["duration"], 4_000_000);
    let s = change(&s, json!({"kind": "trim", "clip": "red", "edge": "end", "time": 600_000}));
    let s = change(&s, json!({"kind": "split", "clips": ["blue"], "at": 3_500_000}));
    assert_eq!(s["lanes"][0]["clips"].as_array().unwrap().len(), 3);
    // A change on an old revision is turned away.
    let stale = studio("change", json!({"edit": folder, "revision": 1, "change": {"kind": "undo"}})).unwrap_err();
    assert!(stale.contains("changed since"), "{stale}");

    // The agent's undo takes back the person's split.
    model.push(vec![tool_call("c3", "studio_draft_undo", json!({"revision": s["revision"]})), reply("Undone.")]);
    call("send_message", json!({"text": "Undo that."})).unwrap();
    until(&rx, "turn_end");
    let s = studio("state", json!({"edit": folder})).unwrap();
    assert_eq!(s["lanes"][0]["clips"].as_array().unwrap().len(), 2, "{s}");
    // And the panel's undo takes back the trim, then the move.
    let s = change(&s, json!({"kind": "undo"}));
    assert_eq!(s["lanes"][0]["clips"][0]["duration"], 1_000_000);
    let s = change(&s, json!({"kind": "undo"}));
    assert_eq!(s["duration"], 2_000_000);

    // A frame and a stretch of sound.
    let f = studio("frame", json!({"edit": folder, "time": 500_000, "size": 90})).unwrap();
    assert!(f["picture"].as_str().unwrap().starts_with("data:image/jpeg;base64,"), "{f}");
    assert_eq!(f["height"], 90);
    let w = studio("sound", json!({"edit": folder, "from": 0, "length": 100_000})).unwrap();
    assert!(w["sound"].as_str().unwrap().starts_with("data:audio/wav;base64,"));

    // Media: a recording in the project, not in the edit until the person adds it.
    std::fs::create_dir_all(work.join("media")).unwrap();
    std::fs::write(work.join("media/tone.wav"), wav(48_000, 24_000)).unwrap();
    let m = studio("media", json!({"edit": folder})).unwrap();
    let rows = m["media"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{m}");
    assert_eq!(
        (rows[0]["name"].as_str(), rows[0]["kind"].as_str(), rows[0]["folder"].as_str()),
        (Some("tone.wav"), Some("sound"), Some("media"))
    );
    assert_eq!(rows[0]["duration"], 500_000);
    assert_eq!(
        (rows[0]["audio_codec"].as_str(), &rows[0]["video_codec"], &rows[0]["fps"]),
        (Some("PCM"), &Value::Null, &Value::Null),
        "{m}"
    );
    assert_eq!(rows[0]["used"], false);
    let s = studio("state", json!({"edit": folder})).unwrap();
    let s = change(&s, json!({"kind": "add", "path": rows[0]["path"]}));
    let sound = s["lanes"].as_array().unwrap().iter().find(|l| l["kind"] == "audio").expect("a sound lane");
    assert_eq!(sound["clips"][0]["duration"], 500_000, "{s}");
    let m = studio("media", json!({"edit": folder})).unwrap();
    assert_eq!(m["media"][0]["used"], true, "{m}");

    // The timeline's sound wave for the recording, once the engine has read it.
    let id = sound["clips"][0]["id"].clone();
    let ask = json!({"edit": folder, "clips": [{"id": id, "width": 50.0, "from": 0.0, "to": 50.0}], "scale": 0.0001, "height": 26, "have": []});
    let mut l = studio("looks", ask.clone()).unwrap();
    for _ in 0..200 {
        if l["pending"] == false {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        l = studio("looks", ask.clone()).unwrap();
    }
    assert_eq!(l["pending"], false, "{l}");
    assert_eq!(l["clips"][0]["id"], id, "{l}");
    assert_eq!(l["clips"][0]["tiles"], json!([]), "{l}");

    // Exports: what the agent exported, with the edit it came from.
    assert_eq!(studio("exports", json!({})).unwrap()["exports"], json!([]));
    model.push(vec![tool_call("c4", "studio_export", json!({"path": "recap.mp4", "size": 480})), reply("Exported.")]);
    call("send_message", json!({"text": "Export it."})).unwrap();
    until(&rx, "turn_end");
    let e = studio("exports", json!({})).unwrap();
    let row = &e["exports"][0];
    assert_eq!(
        (row["name"].as_str(), row["kind"].as_str(), row["edit"].as_str()),
        (Some("recap.mp4"), Some("video"), Some("Recap")),
        "{e}"
    );
    assert!(row["running"].is_null(), "{e}");
    assert_eq!((row["video_codec"].as_str(), row["fps"].as_f64()), (Some("H.264"), Some(30.0)), "{e}");
}

// A mono 16-bit WAV of silence.
fn wav(rate: u32, samples: u32) -> Vec<u8> {
    let data = samples * 2;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    b.resize(b.len() + data as usize, 0);
    b
}
