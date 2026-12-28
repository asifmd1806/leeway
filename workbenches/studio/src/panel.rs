//! What the app's Edit panel asks of a project's edits: the edits there are, one edit's lanes and clips, a frame,
//! a stretch of its sound, and the person's timeline changes, which share the agent's undo history (see
//! [`leeway_studio::panel`]).

use base64::Engine as _;
use leeway_studio::{Ask, Reply};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Answer the panel's `action` with `args` on the edits of the project in `project`.
///
/// - `edits`: the project's edits, the most recently saved first: `{edits: [{name, folder, duration}]}`.
/// - `state {edit}`: the edit's lanes and clips.
/// - `frame {edit, time, size}`: the frame at `time` (microseconds), its short side `size` pixels at most, as a JPEG
///   data address: `{picture, width, height, missing}`.
/// - `sound {edit, from, length}`: its sound over that stretch, as a WAV data address: `{sound}`.
/// - `change {edit, revision, change}`: the person's change (a [`leeway_studio::panel::Change`]); answers the lanes
///   and clips after it.
/// - `looks {edit, clips: [{id, width, from, to}], scale, height, have}`: the pictures and sound waves of the clips
///   in view, at `scale` pixels a microsecond, tiles `height` pixels tall (see [`leeway_studio::panel`]):
///   `{clips: [{id, tiles, wave}], pending}`. Ask again while `pending`.
/// - `media {edit}`: the footage, sound and pictures in the project, outside `edits/` and `exports/`:
///   `{media: [{path, name, folder, kind, width, height, duration, size, video_codec, audio_codec, fps, used}]}`,
///   `used` when the edit has it.
/// - `exports`: the files in `exports/`, the newest first, with the edit each came from and a movie being written
///   with how far along it is: `{exports: [{path, name, size, modified, kind, width, height, duration, edit, lufs,
///   running}]}`.
/// - `transitions`: the transitions a cut can take: `{transitions: [{id, name, group}]}`.
/// - `export {edit, name, size?}`: start writing the edit as `exports/NAME.mp4` (H.264 and AAC), its picture's short
///   side `size` pixels (the canvas's own when left out); answers `{path}` at once, and the Exports panel shows how
///   far along it is. A file of that name there already is kept: the answer is an error.
///
/// `state`, `frame` and `sound` take `file` (a media file in the project, absolute or under its folder) in place of
/// `edit`, to play a file the web view can't (see [`leeway_studio::preview`]).
pub fn answer(project: &Path, action: &str, args: &Value) -> Result<Value, String> {
    if action == "media" {
        let edit = leeway_studio::edit::find(project, args.get("edit").and_then(Value::as_str)).ok();
        return Ok(json!({"media": media(project, edit.as_deref())}));
    }
    if action == "exports" {
        return Ok(json!({"exports": exports(project)}));
    }
    if action == "transitions" {
        return Ok(json!({"transitions": leeway_studio::panel::transitions()}));
    }
    if action == "export" {
        return export(project, args);
    }
    if action == "edits" {
        let edits: Vec<Value> = leeway_studio::edit::list(project)
            .into_iter()
            .map(|e| json!({"name": e.name, "folder": e.path.file_name().map(|n| n.to_string_lossy().into_owned()), "duration": e.duration_us}))
            .collect();
        return Ok(json!({"edits": edits}));
    }
    let options = leeway_studio::Options {
        render: crate::render_on(),
        replace: None,
        settings: leeway_workbench::settings_path("studio-cutlass"),
    };
    let edit = match args.get("file").and_then(Value::as_str) {
        Some(file) if action != "change" => {
            leeway_studio::preview::edit_for(&in_project(project, file)?, &options).map_err(|e| format!("{e:#}"))?
        }
        _ => leeway_studio::edit::find(project, args.get("edit").and_then(Value::as_str))
            .map_err(|e| format!("{e:#}"))?,
    };
    let int = |key: &str| args.get(key).and_then(Value::as_i64).ok_or_else(|| format!("{action} needs {key}"));
    let ask = match action {
        "state" => Ask::State,
        "frame" => Ask::Frame {
            time: int("time")?,
            short_side: args.get("size").and_then(Value::as_u64).unwrap_or(360).clamp(16, 2160) as u32,
        },
        "sound" => Ask::Sound { from: int("from")?, length: int("length")?.clamp(0, 10_000_000) },
        "change" => Ask::Change {
            revision: args.get("revision").and_then(Value::as_u64).ok_or("change needs revision")?,
            change: serde_json::from_value(args.get("change").cloned().unwrap_or(Value::Null))
                .map_err(|e| format!("not a change: {e}"))?,
        },
        "looks" => Ask::Looks {
            clips: serde_json::from_value(args.get("clips").cloned().unwrap_or_else(|| json!([])))
                .map_err(|e| format!("not a list of clips: {e}"))?,
            scale: args
                .get("scale")
                .and_then(Value::as_f64)
                .filter(|s| s.is_finite() && *s > 0.0)
                .ok_or("looks needs scale")?,
            height: args.get("height").and_then(Value::as_u64).unwrap_or(28).clamp(8, 160) as u32,
            have: args
                .get("have")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|k| k.as_str().map(str::to_owned)).collect())
                .unwrap_or_default(),
            cache: Some(leeway_core::config::home().join("cache").join("studio-film")),
        },
        other => return Err(format!("unknown studio action {other:?}")),
    };
    let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(match leeway_studio::panel_ask(&edit, ask, options)? {
        Reply::State(state) => state,
        Reply::Frame { jpeg, width, height, missing } => {
            json!({"picture": format!("data:image/jpeg;base64,{}", b64(&jpeg)), "width": width, "height": height, "missing": missing})
        }
        Reply::Sound(wav) => json!({"sound": format!("data:audio/wav;base64,{}", b64(&wav))}),
        Reply::Looks(looks) => looks,
        Reply::Mix(_) => return Err("the panel doesn't take the edit's mix".into()),
        Reply::Continuity(_) => return Err("continuity references are returned through the Studio tool".into()),
    })
}

/// `file` (absolute, or under `project`) when it is a file in the project's folder, links followed.
fn in_project(project: &Path, file: &str) -> Result<PathBuf, String> {
    let want = Path::new(file);
    let full = if want.is_absolute() { want.to_path_buf() } else { project.join(want) };
    let (Ok(full), Ok(root)) = (full.canonicalize(), project.canonicalize()) else {
        return Err("the file isn't there".into());
    };
    if !full.starts_with(&root) || !full.is_file() {
        return Err("that file isn't in the project's folder".into());
    }
    Ok(full)
}

/// Folders the media list doesn't look in.
const SKIPPED: [&str; 5] = ["edits", "exports", "node_modules", "target", "models"];
/// The most files the media list reads, and how deep it looks.
const MOST: usize = 400;
const DEEPEST: usize = 4;

/// What a file's name says it is: `video`, `sound` or `picture`.
fn media_kind(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    Some(match ext.as_str() {
        "mp4" | "mov" | "m4v" | "mkv" | "webm" | "avi" | "mxf" => "video",
        "wav" | "mp3" | "m4a" | "aac" | "flac" | "ogg" | "opus" | "aif" | "aiff" => "sound",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "bmp" | "tif" | "tiff" => "picture",
        _ => return None,
    })
}

fn media(project: &Path, edit: Option<&Path>) -> Vec<Value> {
    let used = edit.map(used_media).unwrap_or_default();
    let mut found = Vec::new();
    walk(project, 0, &mut found);
    found.sort();
    found
        .into_iter()
        .map(|path| {
            let mut row = described(&path, media_kind(&path).unwrap_or("video"));
            let rel = path.strip_prefix(project).unwrap_or(&path);
            row["folder"] = json!(rel.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default());
            row["used"] = json!(used.iter().any(|u| same(u, &path)));
            row
        })
        .collect()
}

fn walk(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if found.len() >= MOST {
            return;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = e.path();
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            if depth + 1 < DEEPEST && !(depth == 0 && SKIPPED.contains(&name.as_str())) {
                walk(&path, depth + 1, found);
            }
        } else if kind.is_file() && media_kind(&path).is_some() {
            found.push(path);
        }
    }
}

/// A file's row: its name and size, and what its header says.
fn described(path: &Path, kind: &str) -> Value {
    let meta = std::fs::metadata(path).ok();
    let modified = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    let mut row = json!({
        "path": path.to_string_lossy(),
        "name": path.file_name().map(|n| n.to_string_lossy().into_owned()),
        "kind": kind,
        "size": meta.map(|m| m.len()).unwrap_or(0),
        "modified": modified,
        "width": null, "height": null, "duration": null, "video_codec": null, "audio_codec": null, "fps": null,
    });
    if let Ok(f) = leeway_studio::facts(path) {
        // A still has the length the engine would give it on the timeline, which isn't its own.
        let kind = if kind == "picture" || (f.picture && f.duration_us <= 0) {
            "picture"
        } else if !f.picture {
            "sound"
        } else {
            "video"
        };
        row["kind"] = json!(kind);
        if f.picture {
            row["width"] = json!(f.width);
            row["height"] = json!(f.height);
        }
        if f.duration_us > 0 && kind != "picture" {
            row["duration"] = json!(f.duration_us);
        }
        let d = leeway_studio::details::details(path);
        row["video_codec"] = json!(d.video.filter(|_| f.picture));
        row["audio_codec"] = json!(d.audio.filter(|_| f.sound));
        row["fps"] = json!(d.fps.filter(|_| kind == "video").map(|r| (r * 1000.0).round() / 1000.0));
    }
    row
}

/// The media files an edit has, read from its saved draft (the engine may have the edit open).
fn used_media(edit: &Path) -> Vec<PathBuf> {
    let Some(draft) =
        std::fs::read(edit.join("draft_info.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
    else {
        return Vec::new();
    };
    ["videos", "audios"]
        .iter()
        .flat_map(|k| draft["materials"][k].as_array().cloned().unwrap_or_default())
        .filter_map(|m| {
            m["path"].as_str().filter(|p| !p.is_empty()).map(|p| {
                if Path::new(p).is_absolute() {
                    PathBuf::from(p)
                } else {
                    edit.join(p)
                }
            })
        })
        .collect()
}

fn same(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

fn exports(project: &Path) -> Vec<Value> {
    let dir = project.join("exports");
    // Which edit each file came from, and its loudness.
    let mut origin: Vec<(PathBuf, String, Option<f64>)> = Vec::new();
    for e in leeway_studio::edit::list(project) {
        let Some(list) = std::fs::read(e.path.join(leeway_studio::EXPORTS_RECORD))
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<Value>>(&b).ok())
        else {
            continue;
        };
        for item in list {
            if let Some(f) = item["file"].as_str() {
                origin.push((PathBuf::from(f), e.name.clone(), item["lufs"].as_f64()));
            }
        }
    }
    let running = leeway_studio::exports_running();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|r| {
            r.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
                .collect()
        })
        .unwrap_or_default();
    for (file, _, _) in &running {
        if file.starts_with(&dir) && !files.contains(file) {
            files.push(file.clone());
        }
    }
    let mut rows: Vec<Value> = files
        .iter()
        .map(|path| {
            let kind = media_kind(path).unwrap_or("other");
            let going = running.iter().find(|(f, _, _)| f == path);
            let mut row = if going.is_some() || kind == "other" {
                let meta = std::fs::metadata(path).ok();
                json!({"path": path.to_string_lossy(), "name": path.file_name().map(|n| n.to_string_lossy().into_owned()), "kind": kind,
                       "size": meta.map(|m| m.len()).unwrap_or(0), "modified": null, "width": null, "height": null, "duration": null})
            } else {
                described(path, kind)
            };
            let from = origin.iter().rev().find(|(f, _, _)| same(f, path));
            row["edit"] = json!(from.map(|(_, e, _)| e.clone()));
            row["lufs"] = json!(from.and_then(|(_, _, l)| *l));
            row["running"] = json!(going.map(|(_, _, d)| *d));
            if let Some((_, edit, _)) = going {
                if row["edit"].is_null() {
                    row["edit"] = json!(leeway_studio::edit::list(project).into_iter().find(|e| same(&e.path, edit)).map(|e| e.name));
                }
            }
            row
        })
        .collect();
    // Running first, then the newest.
    rows.sort_by_key(|r| (r["running"].is_null(), std::cmp::Reverse(r["modified"].as_u64().unwrap_or(u64::MAX))));
    rows
}

/// The sizes an export's picture can have, by its short side.
const EXPORT_SIZES: [u64; 6] = [480, 720, 1080, 1440, 2160, 4320];

/// Start writing the edit `args` names as `exports/NAME.mp4` in the background, as `studio_export` does.
fn export(project: &Path, args: &Value) -> Result<Value, String> {
    let edit =
        leeway_studio::edit::find(project, args.get("edit").and_then(Value::as_str)).map_err(|e| format!("{e:#}"))?;
    let name = args.get("name").and_then(Value::as_str).map(str::trim).unwrap_or_default();
    let name = name.strip_suffix(".mp4").unwrap_or(name).trim();
    if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\']) {
        return Err("give the export a name, without folders".into());
    }
    let path = project.join("exports").join(format!("{name}.mp4"));
    if path.exists() {
        return Err(format!("exports/{name}.mp4 is there already; pick another name"));
    }
    let mut input = format!("new {}", path.display());
    match args.get("size").and_then(Value::as_u64) {
        Some(size) if EXPORT_SIZES.contains(&size) => input.push_str(&format!(" size={size}")),
        Some(size) => return Err(format!("{size} isn't a size an export can have")),
        None => {}
    }
    let options = leeway_studio::Options {
        render: crate::render_on(),
        replace: None,
        settings: leeway_workbench::settings_path("studio-cutlass"),
    };
    std::thread::spawn(move || {
        let _ = leeway_studio::call(&edit, "export.start", &input, options);
    });
    Ok(json!({"path": path.display().to_string()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_played_file_stays_in_the_project() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("p");
        std::fs::create_dir_all(project.join("footage")).unwrap();
        std::fs::write(project.join("footage/a.mkv"), b"").unwrap();
        std::fs::write(tmp.path().join("b.mkv"), b"").unwrap();
        assert_eq!(
            in_project(&project, "footage/a.mkv").unwrap(),
            project.join("footage/a.mkv").canonicalize().unwrap()
        );
        assert!(in_project(&project, "../b.mkv").is_err());
        assert!(in_project(&project, &tmp.path().join("b.mkv").to_string_lossy()).is_err());
        assert!(in_project(&project, "footage").is_err());
        let err = answer(&project, "frame", &json!({"file": "../b.mkv", "time": 0})).unwrap_err();
        assert!(err.contains("isn't in the project"), "{err}");
    }

    #[test]
    fn an_export_needs_a_new_name() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("p");
        leeway_studio::edit::create(&project, "Cut").unwrap();
        std::fs::create_dir_all(project.join("exports")).unwrap();
        std::fs::write(project.join("exports/promo.mp4"), b"").unwrap();
        let err = |args: Value| answer(&project, "export", &args).unwrap_err();
        assert!(err(json!({"name": " "})).contains("give the export a name"));
        assert!(err(json!({"name": "a/b"})).contains("without folders"));
        assert!(err(json!({"name": "promo.mp4"})).contains("there already"));
        assert!(err(json!({"name": "new", "size": 999})).contains("isn't a size"));
        assert!(answer(&project, "transitions", &json!({})).unwrap()["transitions"].as_array().unwrap().len() >= 20);
    }
}
