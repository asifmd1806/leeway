//! Desktop's real Studio agent/tool and panel entry points, using only local synthetic video.
#![allow(clippy::unwrap_used)]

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

fn until(rx: &mpsc::Receiver<Value>, kind: &str) -> Vec<Value> {
    let mut seen = vec![];
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(60)).expect("events");
        let done = ev["kind"] == kind;
        seen.push(ev);
        if done {
            return seen;
        }
    }
}

#[test]
fn continuity_tool_uses_neighboring_source_frames_for_initial_and_repair() {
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

    // Generate a local synthetic movie with visibly distinct first and last frames.
    let s = studio("state", json!({"edit": folder})).unwrap();
    let clips = json!([
        {"op": "add_color", "track_id": "tint", "segment_id": "red", "material_id": "red-colour", "start": 0, "duration": 500_000, "color": "#FF0000"},
        {"op": "add_color", "track_id": "tint", "segment_id": "blue", "material_id": "blue-colour", "start": 500_000, "duration": 500_000, "color": "#0000FF"}
    ]);
    model.push(vec![
        tool_call(
            "c2",
            "studio_draft_apply",
            json!({"edit": folder, "expected_revision": s["revision"], "requests": clips}),
        ),
        reply("Added."),
    ]);
    call("send_message", json!({"text": "Make synthetic color clips."})).unwrap();
    until(&rx, "turn_end");
    model.push(vec![
        tool_call("c3", "studio_export", json!({"edit": folder, "path": "synthetic.mp4", "size": 480})),
        reply("Exported."),
    ]);
    call("send_message", json!({"text": "Export the synthetic movie."})).unwrap();
    until(&rx, "turn_end");
    let movie = work.join("exports/synthetic.mp4");
    assert!(movie.is_file());

    model.push(vec![tool_call("c4", "studio_edit_new", json!({"name": "Film"})), reply("Created.")]);
    call("send_message", json!({"text": "Create a new edit."})).unwrap();
    until(&rx, "turn_end");
    let edits = studio("edits", json!({})).unwrap();
    let film =
        edits["edits"].as_array().unwrap().iter().find(|e| e["name"] == "Film").unwrap()["folder"].as_str().unwrap();
    let mut state = studio("state", json!({"edit": film})).unwrap();
    for _ in 0..3 {
        state = studio(
            "change",
            json!({"edit": film, "revision": state["revision"], "change": {"kind": "add", "path": movie}}),
        )
        .unwrap();
    }
    let clips = state["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["clips"].as_array().is_some_and(|c| c.len() == 3))
        .unwrap()["clips"]
        .as_array()
        .unwrap();
    let previous = clips[0]["id"].as_str().unwrap().to_string();
    let old = clips[1]["id"].as_str().unwrap().to_string();
    let following = clips[2]["id"].as_str().unwrap().to_string();
    // Trim the prior clip to 750 ms. Its anchor must be the last frame actually retained, not the full-file ending.
    let trim_at = clips[0]["start"].as_i64().unwrap() + 750_000;
    let state = studio(
        "change",
        json!({"edit": film, "revision": state["revision"],
        "change": {"kind": "trim", "clip": previous, "edge": "end", "time": trim_at}}),
    )
    .unwrap();
    let revision = state["revision"].as_u64().unwrap();
    let following_start = state["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|l| l["clips"].as_array().into_iter().flatten())
        .find(|c| c["id"] == following)
        .unwrap()["start"]
        .as_i64()
        .unwrap();

    let anchor = |call_id: &str, mode: &str, field: &str, id: &str, rev: u64| -> Result<Value, String> {
        let mut args = json!({"edit": film, "expected_revision": rev, "mode": mode});
        args[field] = json!(id);
        model.push(vec![tool_call(call_id, "studio_continuity_refs", args), reply("Done.")]);
        call("send_message", json!({"text": "Extract local continuity references."})).unwrap();
        let events = until(&rx, "turn_end");
        let end = events
            .iter()
            .find(|e| e["kind"] == "tool_end" && e["name"] == "studio_continuity_refs")
            .unwrap_or_else(|| panic!("continuity tool did not run: {events:?}"));
        let output = end["output"].as_str().unwrap();
        if end["ok"] == true {
            Ok(serde_json::from_str(output).unwrap())
        } else {
            Err(output.into())
        }
    };
    let initial = anchor("c5", "initial", "previous_clip", &previous, revision).unwrap();
    assert_eq!(initial["start_provenance"]["clip"], previous);
    assert!(initial["end_frame"].is_null());
    let repair = anchor("c6", "repair", "target_clip", &old, revision).unwrap();
    assert_eq!(repair["start_provenance"]["clip"], previous);
    assert_eq!(repair["end_provenance"]["clip"], following);
    let first_at = repair["end_provenance"]["timeline_us"].as_i64().unwrap();
    let first_offset = first_at - following_start;
    assert!((0..=33_334).contains(&first_offset), "first visible edit frame: {first_at}");
    assert_eq!(repair["end_provenance"]["source_us"], first_offset);
    let from = repair["start_provenance"]["source_us"].as_i64().unwrap();
    assert!((700_000..750_000).contains(&from), "source frame at {from}");
    let file = |v: &Value| std::fs::read(v.as_str().unwrap()).unwrap();
    let start = file(&repair["start_frame"]);
    let end = file(&repair["end_frame"]);
    assert_eq!(&start[..2], &[0xff, 0xd8]);
    assert_eq!(&end[..2], &[0xff, 0xd8]);
    assert_eq!(file(&initial["start_frame"]), start);
    assert_ne!(start, end, "the synthetic movie has distinct first and last frames");
    assert_ne!(initial["start_frame"], repair["start_frame"], "snapshots must not overwrite each other");
    let edge = anchor("c7", "repair", "target_clip", &previous, revision).unwrap();
    assert!(edge["start_frame"].is_null());
    assert_eq!(edge["end_provenance"]["clip"], old);
    assert!(anchor("c8", "repair", "target_clip", &old, revision - 1).unwrap_err().contains("edit changed"));
    assert_eq!(
        studio("state", json!({"edit": film})).unwrap()["revision"],
        revision,
        "extracting references must not change the timeline"
    );

    // Ordinary static PNG (mapped to MetaType::Image, not Photo) must be a valid anchor too.
    model.push(vec![
        tool_call("c9", "studio_export", json!({"edit": folder, "path": "still.png", "time_us": 100_000, "size": 480})),
        reply("Exported."),
    ]);
    call("send_message", json!({"text": "Export a local still."})).unwrap();
    until(&rx, "turn_end");
    let still = work.join("exports/still.png");
    assert!(still.is_file());
    let state = studio("change", json!({"edit": film, "revision": revision, "change": {"kind": "add", "path": still}}))
        .unwrap();
    let lane = state["lanes"].as_array().unwrap().iter().find(|l| l["main"] == true).unwrap();
    let track_id = lane["id"].as_str().unwrap();
    let still_clip = lane["clips"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|c| {
            let id = c["id"].as_str()?;
            (![previous.as_str(), old.as_str(), following.as_str()].contains(&id)).then_some(id)
        })
        .unwrap();
    let revision = state["revision"].as_u64().unwrap();
    let still_anchor = anchor("c10", "initial", "previous_clip", still_clip, revision).unwrap();
    assert_eq!(still_anchor["start_provenance"]["source_us"], 0);
    assert_eq!(still_anchor["start_provenance"]["clip"], still_clip);
    assert_eq!(&file(&still_anchor["start_frame"])[..2], &[0xff, 0xd8]);

    model.push(vec![
        tool_call(
            "c11",
            "studio_draft_apply",
            json!({"edit": film, "expected_revision": revision, "requests": [
                {"op": "set_track_attribute", "track_id": track_id, "bit": 2, "on": true}
            ]}),
        ),
        reply("Hidden."),
    ]);
    call("send_message", json!({"text": "Hide the main lane."})).unwrap();
    until(&rx, "turn_end");
    let hidden_rev = studio("state", json!({"edit": film})).unwrap()["revision"].as_u64().unwrap();
    assert!(hidden_rev > revision);
    assert!(anchor("c12", "initial", "previous_clip", still_clip, hidden_rev).unwrap_err().contains("lane is hidden"));
}
