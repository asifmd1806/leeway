//! Exercise the desktop-enabled Studio backend's actual timeline preview sound reply.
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

fn until(rx: &mpsc::Receiver<Value>, kind: &str) {
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(60)).expect("events");
        if ev["kind"] == kind {
            return;
        }
    }
}

#[test]
fn timeline_sound_reply_contains_audible_pcm() {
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

    let path = work.join("tone.wav");
    std::fs::write(&path, wav(48_000, 24_000)).unwrap();
    // Add the recording through the same panel operation that the window invokes.
    let s = studio("state", json!({"edit": folder})).unwrap();
    let s = studio(
        "change",
        json!({"edit": folder, "revision": s["revision"], "change": {"kind": "add", "path": path, "at": 0}}),
    )
    .unwrap();
    let audio = s["lanes"].as_array().unwrap().iter().find(|l| l["kind"] == "audio").expect("audio lane");
    assert_eq!(audio["clips"][0]["duration"], 500_000, "{s}");

    let reply = studio("sound", json!({"edit": folder, "from": 100_000, "length": 200_000})).unwrap();
    let payload = reply["sound"].as_str().unwrap().strip_prefix("data:audio/wav;base64,").unwrap();
    assert!(payload.starts_with("UklGR"), "expected RIFF WAV");
    let expected_bytes = 44 + 9_600 * 4; // header + 200 ms of 48 kHz stereo PCM16
    assert_eq!(payload.len(), ((expected_bytes + 2) / 3) * 4);
    // Base64's 'A' represents six zero bits. Offset 60 is beyond the 44-byte WAV header;
    // exclude the padded final group. Non-'A' characters here demonstrate nonzero mixed PCM.
    assert!(payload.as_bytes()[60..payload.len() - 4].iter().any(|&b| b != b'A'), "timeline PCM is silent");
}

// A mono 16-bit PCM WAV containing a synthetic tone.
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
    for i in 0..samples {
        let phase = 2.0 * std::f32::consts::PI * 440.0 * i as f32 / rate as f32;
        b.extend_from_slice(&((phase.sin() * 8000.0) as i16).to_le_bytes());
    }
    b
}
