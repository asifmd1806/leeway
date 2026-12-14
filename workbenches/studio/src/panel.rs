//! What the app's Edit panel asks of a project's edits: the edits there are, one edit's lanes and clips, a frame,
//! a stretch of its sound, and the person's timeline changes, which share the agent's undo history (see
//! [`leeway_studio::panel`]).

use base64::Engine as _;
use leeway_studio::{Ask, Reply};
use serde_json::{json, Value};
use std::path::Path;

/// Answer the panel's `action` with `args` on the edits of the project in `project`.
///
/// - `edits`: the project's edits, the most recently saved first: `{edits: [{name, folder, duration}]}`.
/// - `state {edit}`: the edit's lanes and clips.
/// - `frame {edit, time, size}`: the frame at `time` (microseconds), its short side `size` pixels at most, as a JPEG
///   data address: `{picture, width, height, missing}`.
/// - `sound {edit, from, length}`: its sound over that stretch, as a WAV data address: `{sound}`.
/// - `change {edit, revision, change}`: the person's change (a [`leeway_studio::panel::Change`]); answers the lanes
///   and clips after it.
pub fn answer(project: &Path, action: &str, args: &Value) -> Result<Value, String> {
    if action == "edits" {
        let edits: Vec<Value> = leeway_studio::edit::list(project)
            .into_iter()
            .map(|e| json!({"name": e.name, "folder": e.path.file_name().map(|n| n.to_string_lossy().into_owned()), "duration": e.duration_us}))
            .collect();
        return Ok(json!({"edits": edits}));
    }
    let asked = args.get("edit").and_then(Value::as_str);
    let edit = leeway_studio::edit::find(project, asked).map_err(|e| format!("{e:#}"))?;
    let int = |key: &str| args.get(key).and_then(Value::as_i64).ok_or_else(|| format!("{action} needs {key}"));
    let ask = match action {
        "state" => Ask::State,
        "frame" => Ask::Frame { time: int("time")?, short_side: args.get("size").and_then(Value::as_u64).unwrap_or(360).clamp(16, 2160) as u32 },
        "sound" => Ask::Sound { from: int("from")?, length: int("length")?.clamp(0, 10_000_000) },
        "change" => Ask::Change {
            revision: args.get("revision").and_then(Value::as_u64).ok_or("change needs revision")?,
            change: serde_json::from_value(args.get("change").cloned().unwrap_or(Value::Null)).map_err(|e| format!("not a change: {e}"))?,
        },
        other => return Err(format!("unknown studio action {other:?}")),
    };
    let options = leeway_studio::Options { render: crate::render_on(), replace: None, settings: leeway_workbench::settings_path("studio-cutlass") };
    let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(match leeway_studio::panel_ask(&edit, ask, options)? {
        Reply::State(state) => state,
        Reply::Frame { jpeg, width, height, missing } => json!({"picture": format!("data:image/jpeg;base64,{}", b64(&jpeg)), "width": width, "height": height, "missing": missing}),
        Reply::Sound(wav) => json!({"sound": format!("data:audio/wav;base64,{}", b64(&wav))}),
    })
}
