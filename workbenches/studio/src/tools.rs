//! The tools the agent gets in a Studio project. Each runs one of Cutlass's agent tools on an edit in the project's
//! `edits/` folder through [`leeway_studio`], which saves the edit after every change.

use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use leeway_studio::{edit, Answer, Options};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The media tools, which projects outside Studio get when media generation is on for them.
pub fn media() -> Vec<Arc<dyn Tool>> {
    vec![Arc::new(Generate), Arc::new(VideoCapabilities), Arc::new(Jobs), Arc::new(Wait), Arc::new(Cancel)]
}

pub fn all() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(EditNew),
        Arc::new(EditList),
        Arc::new(DraftQuery),
        Arc::new(DraftApply),
        Arc::new(History { redo: false }),
        Arc::new(History { redo: true }),
        Arc::new(Look),
        Arc::new(ContinuityRefs),
        Arc::new(MediaProbe),
        Arc::new(CatalogSearch),
        Arc::new(AudioNormalize),
        Arc::new(Export),
        Arc::new(MixLoudness),
        Arc::new(Transcribe),
        Arc::new(Speak),
        Arc::new(Generate),
        Arc::new(VideoCapabilities),
        Arc::new(Jobs),
        Arc::new(Wait),
        Arc::new(Cancel),
        Arc::new(Describe),
    ]
}

fn edit_param() -> Value {
    json!({"type": "string", "description": "The edit's name, from studio_edit_list. Leave it out when the project has one edit."})
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn int_arg(args: &Value, key: &str) -> Option<i64> {
    args.get(key).and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_f64().map(|f| f.round() as i64))
            .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
    })
}

fn num_arg(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())))
}

/// The edit a call names, or the project's only one.
fn edit_of(tool: &str, args: &Value, ctx: &ToolContext<'_>) -> Result<PathBuf, String> {
    edit::find(ctx.workdir, str_arg(args, "edit")).map_err(|e| format!("{tool}: {e:#}"))
}

fn options() -> Options {
    Options { render: crate::render_on(), replace: None, settings: leeway_workbench::settings_path("studio-cutlass") }
}

/// Run Cutlass's `tool` on the edit `args` names, with `input` as its argument text.
fn run(
    name: &str,
    tool: &str,
    input: &str,
    args: &Value,
    ctx: &ToolContext<'_>,
    options: Options,
) -> Result<Answer, String> {
    let edit = edit_of(name, args, ctx)?;
    let answer = leeway_studio::call(&edit, tool, input, options);
    if answer.is_error {
        Err(format!("{name}: {}", answer.text))
    } else {
        Ok(answer)
    }
}

/// `path` from the project folder when it isn't a full path.
fn full(path: &str, ctx: &ToolContext<'_>) -> PathBuf {
    let p = Path::new(path);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        ctx.workdir.join(p)
    }
}

pub struct EditNew;

impl Tool for EditNew {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "studio_edit_new".into(),
            description: leeway_prompts::render("workbenches/studio/tools/studio_edit_new.md", ()),
            parameters: json!({"type": "object", "properties": {"name": {"type": "string", "description": "What to call it."}}, "required": ["name"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let name = str_arg(args, "name").ok_or("studio_edit_new: name the edit")?;
        let path = edit::create(ctx.workdir, name).map_err(|e| format!("studio_edit_new: {e:#}"))?;
        let rel = path.strip_prefix(ctx.workdir).unwrap_or(&path);
        Ok(format!("Made the edit \"{name}\" in {}.", rel.display()))
    }
}

pub struct EditList;

impl Tool for EditList {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "studio_edit_list".into(),
            description: leeway_prompts::render("workbenches/studio/tools/studio_edit_list.md", ()),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }

    fn call(&self, _args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let edits = edit::list(ctx.workdir);
        if edits.is_empty() {
            return Ok("This project has no edits yet; studio_edit_new makes one.".into());
        }
        Ok(edits
            .iter()
            .map(|e| {
                let rel = e.path.strip_prefix(ctx.workdir).unwrap_or(&e.path);
                format!("{} ({}, {:.1} s)", e.name, rel.display(), e.duration_us as f64 / 1e6)
            })
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct DraftQuery;

impl Tool for DraftQuery {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "studio_draft_query".into(),
            description: leeway_prompts::render("workbenches/studio/tools/studio_draft_query.md", ()),
            parameters: json!({"type": "object", "properties": {"edit": edit_param(), "query": {"type": "string", "description": "What to read, as above."}}, "required": ["query"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let query = str_arg(args, "query").unwrap_or("project");
        run("studio_draft_query", "draft.query", query, args, ctx, options()).map(|a| a.text)
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct DraftApply;

impl Tool for DraftApply {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "studio_draft_apply".into(),
            description: leeway_prompts::render("workbenches/studio/tools/studio_draft_apply.md", ()),
            parameters: json!({"type": "object", "properties": {
                "edit": edit_param(),
                "expected_revision": {"type": "integer", "description": "The revision studio_draft_query (or the last change) answered."},
                "requests": {"type": "array", "items": {"type": "object"}, "description": "The requests, such as {\"op\":\"move\",...}."},
                "dry_run": {"type": "boolean", "description": "Check the requests without changing the edit."},
                "request_id": {"type": "string", "description": "An id of your own: the same id sent twice is applied once."}
            }, "required": ["expected_revision", "requests"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let mut body = json!({
            "expected_revision": int_arg(args, "expected_revision").ok_or("studio_draft_apply: give expected_revision")?,
            "requests": args.get("requests").cloned().filter(Value::is_array).ok_or("studio_draft_apply: give requests, a list")?,
            "dry_run": args.get("dry_run").and_then(Value::as_bool).unwrap_or(false),
        });
        if let Some(id) = str_arg(args, "request_id") {
            body["request_id"] = json!(id);
        }
        run("studio_draft_apply", "draft.apply", &body.to_string(), args, ctx, options()).map(|a| a.text)
    }

    fn reads_only(&self, args: &Value) -> bool {
        args.get("dry_run").and_then(Value::as_bool).unwrap_or(false)
    }
}

pub struct History {
    redo: bool,
}

impl Tool for History {
    fn spec(&self) -> ToolSpec {
        let name = if self.redo { "studio_draft_redo" } else { "studio_draft_undo" };
        ToolSpec {
            name: name.into(),
            description: leeway_prompts::render(&format!("workbenches/studio/tools/{name}.md"), ()),
            parameters: json!({"type": "object", "properties": {"edit": edit_param(), "revision": {"type": "integer", "description": "The revision studio_draft_query or the last change answered."}}, "required": ["revision"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let name = if self.redo { "studio_draft_redo" } else { "studio_draft_undo" };
        let revision = int_arg(args, "revision").ok_or_else(|| format!("{name}: give the revision"))?;
        run(name, if self.redo { "draft.redo" } else { "draft.undo" }, &revision.to_string(), args, ctx, options())
            .map(|a| a.text)
    }
}

pub struct Look;

impl Tool for Look {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "studio_look".into(),
            description: leeway_prompts::render("workbenches/studio/tools/studio_look.md", ()),
            parameters: json!({"type": "object", "properties": {
                "edit": edit_param(),
                "time_us": {"type": "integer", "description": "The time, in microseconds; the start when left out."},
                "size": {"type": "integer", "description": "The picture's short side in pixels (16 to 4320), for thin type or fine edges."}
            }}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let mut input = int_arg(args, "time_us").unwrap_or(0).max(0).to_string();
        if let Some(size) = int_arg(args, "size") {
            input.push_str(&format!(" size={size}"));
        }
        let answer = run("studio_look", "player.look", &input, args, ctx, options())?;
        let jpeg = answer.picture.ok_or("studio_look: no picture was drawn")?;
        let dir = ctx.session_dir.join(".state").join("studio");
        std::fs::create_dir_all(&dir).map_err(|e| format!("studio_look: couldn't keep the picture: {e}"))?;
        let stamp =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let path = dir.join(format!("look-{stamp}.jpg"));
        std::fs::write(&path, &jpeg).map_err(|e| format!("studio_look: couldn't keep the picture: {e}"))?;
        leeway_core::artifact::attach(ctx.session_dir, &[path.display().to_string()])
            .map_err(|e| format!("studio_look: couldn't show the picture: {e}"))?;
        let said = answer.text.trim().replacen(": the picture is with this result", "", 1);
        Ok(format!("{said}; the picture comes with the next message."))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct ContinuityRefs;

impl Tool for ContinuityRefs {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "studio_continuity_refs".into(),
            description: leeway_prompts::render("workbenches/studio/tools/studio_continuity_refs.md", ()),
            parameters: json!({"type": "object", "properties": {
                "edit": edit_param(),
                "expected_revision": {"type": "integer", "description": "Current revision from studio_draft_query."},
                "mode": {"type": "string", "enum": ["initial", "repair"]},
                "previous_clip": {"type": "string", "description": "Initial mode: existing prior main-lane clip id."},
                "target_clip": {"type": "string", "description": "Repair mode: the existing clip to replace; its immediate neighbors supply the frames."}
            }, "required": ["expected_revision", "mode"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        use leeway_studio::continuity::{Anchor, Mode};
        let revision = args
            .get("expected_revision")
            .and_then(Value::as_u64)
            .ok_or("studio_continuity_refs: give the current integer expected_revision")?;
        let previous = str_arg(args, "previous_clip");
        let target = str_arg(args, "target_clip");
        let mode = match (str_arg(args, "mode"), previous, target) {
            (Some("initial"), Some(id), None) => Mode::Initial { previous_clip: id.into() },
            (Some("repair"), None, Some(id)) => Mode::Repair { target_clip: id.into() },
            _ => {
                return Err(
                    "studio_continuity_refs: use initial with only previous_clip, or repair with only target_clip"
                        .into(),
                )
            }
        };
        let edit = edit_of("studio_continuity_refs", args, ctx)?;
        let reply = leeway_studio::panel_ask(&edit, leeway_studio::Ask::Continuity { revision, mode }, options())?;
        let leeway_studio::Reply::Continuity(anchors) = reply else {
            return Err("studio_continuity_refs: engine did not return reference frames".into());
        };
        // No timeline write or paid request. Each extraction has its own newly created directory, never overwriting
        // an anchor a prior generation might still be using. All reference bytes were collected before writing.
        let base = ctx.session_dir.join(".state/studio");
        std::fs::create_dir_all(&base).map_err(|e| format!("creating reference folder: {e}"))?;
        let dir = base.join(format!("continuity-{}", leeway_core::util::new_session_id()));
        std::fs::create_dir(&dir).map_err(|e| format!("creating reference snapshot: {e}"))?;
        let save = |name: &str, a: Option<&Anchor>| -> Result<Value, String> {
            let Some(a) = a else { return Ok(Value::Null) };
            let path = dir.join(name);
            std::fs::write(&path, &a.jpeg).map_err(|e| format!("writing {}: {e}", path.display()))?;
            let mut info = serde_json::to_value(a).map_err(|e| e.to_string())?;
            info["path"] = json!(path);
            Ok(info)
        };
        let result = (|| -> Result<String, String> {
            let start = save("start.jpg", anchors.start.as_ref())?;
            let end = save("end.jpg", anchors.end.as_ref())?;
            let value = json!({
                "edit": edit, "revision": anchors.revision,
                "start_frame": start.get("path"), "end_frame": end.get("path"),
                "start_provenance": start, "end_provenance": end,
                "note": "Raw source frames from the selected neighbors, excluding timeline transitions and overlays. Preserve relevant appearance references separately; this did not generate or change the edit."
            });
            serde_json::to_string_pretty(&value).map_err(|e| e.to_string())
        })();
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        result
    }

    // Writes new local reference files but no timeline change or external request.
    // Keep ordinary tool permission checks for the filesystem writes.
}

pub struct MediaProbe;

impl Tool for MediaProbe {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "studio_media_probe".into(),
            description: leeway_prompts::render("workbenches/studio/tools/studio_media_probe.md", ()),
            parameters: json!({"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let path = full(str_arg(args, "path").ok_or("studio_media_probe: give the path")?, ctx);
        let info = leeway_studio::probe(&path).map_err(|e| format!("studio_media_probe: {e:#}"))?;
        Ok(format!("path={} {info}", path.display()))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct CatalogSearch;

impl Tool for CatalogSearch {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "studio_catalog_search".into(),
            description: leeway_prompts::render("workbenches/studio/tools/studio_catalog_search.md", ()),
            parameters: json!({"type": "object", "properties": {"query": {"type": "string"}}}),
        }
    }

    fn call(&self, args: &Value, _ctx: &ToolContext<'_>) -> Result<String, String> {
        let found = leeway_studio::catalog_search(str_arg(args, "query").unwrap_or(""));
        if found.is_empty() {
            Ok("Nothing matches.".into())
        } else {
            Ok(found.join("\n"))
        }
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct AudioNormalize;

impl Tool for AudioNormalize {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "studio_audio_normalize".into(),
            description: leeway_prompts::render("workbenches/studio/tools/studio_audio_normalize.md", ()),
            parameters: json!({"type": "object", "properties": {
                "edit": edit_param(),
                "clips": {"type": "array", "items": {"type": "string"}, "description": "The clips' ids."},
                "lufs": {"type": "number", "description": "The target loudness."}
            }, "required": ["clips"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let clips: Vec<&str> = args
            .get("clips")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if clips.is_empty() {
            return Err("studio_audio_normalize: name the clips".into());
        }
        let mut input = clips.join(" ");
        if let Some(lufs) = num_arg(args, "lufs") {
            input.push_str(&format!(" lufs={lufs}"));
        }
        run("studio_audio_normalize", "audio.normalize", &input, args, ctx, options()).map(|a| a.text)
    }
}

/// The mastering words export.start takes after the path.
fn mastering(args: &Value) -> String {
    let mut out = String::new();
    for key in ["lufs", "ceiling"] {
        match args.get(key) {
            Some(Value::String(s)) if s.trim().eq_ignore_ascii_case("off") => out.push_str(&format!(" {key}=off")),
            Some(_) => {
                if let Some(n) = num_arg(args, key) {
                    out.push_str(&format!(" {key}={n}"));
                }
            }
            None => {}
        }
    }
    out
}

fn mastering_params() -> (Value, Value) {
    (
        json!({"description": "Bring the whole mix to this integrated loudness in LUFS (-40 to -5; online video plays near -14), or \"off\". Left out, the edit's own mastering."}),
        json!({"description": "Hold the true peak under this many dBTP (-24 to 0), or \"off\". Left out, the edit's own mastering (unless set, -1)."}),
    )
}

pub struct Export;

impl Tool for Export {
    fn spec(&self) -> ToolSpec {
        let (lufs, ceiling) = mastering_params();
        ToolSpec {
            name: "studio_export".into(),
            description: leeway_prompts::render("workbenches/studio/tools/studio_export.md", ()),
            parameters: json!({"type": "object", "properties": {
                "edit": edit_param(),
                "path": {"type": "string"},
                "replace": {"type": "boolean", "description": "Write over the file if it exists."},
                "size": {"type": "integer", "enum": [480, 720, 1080, 1440, 2160, 4320], "description": "The picture's short side. Left out, the canvas's own short side when it is one of these, else the next one up."},
                "time_us": {"type": "integer", "description": "For a .png, the frame's time in microseconds; the start when left out."},
                "lufs": lufs,
                "ceiling": ceiling
            }, "required": ["path"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let path = export_path(args, ctx.workdir).ok_or("studio_export: give the path")?;
        let replace = args.get("replace").and_then(Value::as_bool).unwrap_or(false);
        let png = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"));
        if png {
            let time = int_arg(args, "time_us").unwrap_or(0).max(0);
            run("studio_export", "player.seek", &time.to_string(), args, ctx, options())?;
        }
        let mut input = format!("{} {}", if replace { "replace" } else { "new" }, path.display());
        if let Some(size) = int_arg(args, "size") {
            input.push_str(&format!(" size={size}"));
        }
        input.push_str(&mastering(args));
        let options = Options { replace: replace.then(|| path.clone()), ..options() };
        let answer = run("studio_export", "export.start", &input, args, ctx, options)?;
        // "job=export-1 finished: wrote …"
        let text = answer.text.split_once("finished: ").map(|(_, w)| w.to_string()).unwrap_or(answer.text);
        let mut text = text.trim().to_string();
        if let Some(rest) = text.strip_prefix("wrote ") {
            text = format!("Wrote {rest}");
        }
        Ok(text)
    }

    fn asks_first(&self, args: &Value, workdir: &Path) -> Option<String> {
        let replace = args.get("replace").and_then(Value::as_bool).unwrap_or(false);
        let path = export_path(args, workdir)?;
        (replace && path.exists()).then(|| format!("It writes over {}, which is there already.", path.display()))
    }
}

/// Where an export goes: a bare file name in the project's exports folder, another path from the project folder.
fn export_path(args: &Value, workdir: &Path) -> Option<PathBuf> {
    let asked = str_arg(args, "path")?;
    let p = Path::new(asked);
    Some(if p.components().count() == 1 {
        workdir.join("exports").join(asked)
    } else if p.is_absolute() {
        p.to_path_buf()
    } else {
        workdir.join(p)
    })
}

pub struct MixLoudness;

impl Tool for MixLoudness {
    fn spec(&self) -> ToolSpec {
        let (lufs, ceiling) = mastering_params();
        ToolSpec {
            name: "studio_mix_loudness".into(),
            description: leeway_prompts::render("workbenches/studio/tools/studio_mix_loudness.md", ()),
            parameters: json!({"type": "object", "properties": {"edit": edit_param(), "lufs": lufs, "ceiling": ceiling}}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let input = format!("loudness{}", mastering(args));
        run("studio_mix_loudness", "export.start", &input, args, ctx, options()).map(|a| a.text)
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct Transcribe;

impl Tool for Transcribe {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "studio_transcribe".into(),
            description: leeway_prompts::render("workbenches/studio/tools/studio_transcribe.md", ()),
            parameters: json!({"type": "object", "properties": {
                "edit": edit_param(),
                "from_us": {"type": "integer", "description": "Where to start, in microseconds; the start when left out."},
                "length_us": {"type": "integer", "description": "How long to hear, in microseconds; to the end when left out."},
                "language": {"type": "string", "description": "The language's code, such as en or fr; left out, it is told from the sound."}
            }}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let edit = edit_of("studio_transcribe", args, ctx)?;
        let voices = crate::voices::Voices::load(ctx.config);
        let hearing = voices.hearing().map_err(|e| format!("studio_transcribe: {e}"))?;
        let end = edit::list(ctx.workdir).into_iter().find(|e| e.path == edit).map_or(0, |e| e.duration_us);
        let from = int_arg(args, "from_us").unwrap_or(0).max(0);
        let length = int_arg(args, "length_us").unwrap_or(end - from).max(0);
        if length == 0 {
            return Ok("There's nothing to hear: the edit is empty there.".into());
        }
        let words =
            leeway_studio::speech::hear_edit(&edit, from, length, options(), &hearing, str_arg(args, "language"))
                .map_err(|e| format!("studio_transcribe: {e}"))?;
        let span = format!("{:.1} s to {:.1} s", from as f64 / 1e6, (from + length) as f64 / 1e6);
        if words.is_empty() {
            return Ok(format!("{} heard no words from {span}.", voices.hearing_name()));
        }
        Ok(format!(
            "{} heard {} words from {span}:\n{}",
            voices.hearing_name(),
            words.len(),
            leeway_studio::speech::words_text(&words)
        ))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

pub struct Speak;

impl Tool for Speak {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "studio_speak".into(),
            description: leeway_prompts::render("workbenches/studio/tools/studio_speak.md", ()),
            parameters: json!({"type": "object", "properties": {
                "text": {"type": "string", "description": "The words to say."},
                "name": {"type": "string", "description": "The file's name, without .wav; made from the words when left out."},
                "voice": {"type": "string"},
                "speed": {"type": "number", "description": "The pace, 1 the voice's own (0.5 to 2)."}
            }, "required": ["text"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let text = str_arg(args, "text").ok_or("studio_speak: give the text")?;
        let voices = crate::voices::Voices::load(ctx.config);
        let mut speaking = voices.speaking().map_err(|e| format!("studio_speak: {e}"))?;
        if let Some(v) = str_arg(args, "voice") {
            speaking.voice = v.to_string();
        }
        let speed = num_arg(args, "speed").unwrap_or(1.0).clamp(0.5, 2.0) as f32;
        let dir = ctx.workdir.join("media").join("voice");
        let stem = slug(str_arg(args, "name").unwrap_or(text));
        let mut path = dir.join(format!("{stem}.wav"));
        let mut n = 2;
        while path.exists() {
            path = dir.join(format!("{stem}-{n}.wav"));
            n += 1;
        }
        let length =
            leeway_studio::speech::say(text, speed, &speaking, &path).map_err(|e| format!("studio_speak: {e}"))?;
        Ok(format!(
            "Wrote {} ({:.1} s). Import it with its full path and place it on an audio track.",
            path.display(),
            length as f64 / 1e6
        ))
    }
}

pub struct Generate;

/// The kinds of media media_generate makes.
const MADE: [leeway_studio::media::Kind; 5] = {
    use leeway_studio::media::Kind::*;
    [TextToImage, ImageToImage, TextToVideo, ImageToVideo, TextToSound]
};

/// What media_generate's `kind` names, with whether a picture is given: `image`, `video` or `sound`, or a kind's own
/// id (`text_to_image`...).
fn made_kind(kind: &str, with_image: bool) -> Option<leeway_studio::media::Kind> {
    use leeway_studio::media::Kind;
    match kind {
        "image" => Some(if with_image { Kind::ImageToImage } else { Kind::TextToImage }),
        "video" => Some(if with_image { Kind::ImageToVideo } else { Kind::TextToVideo }),
        "sound" => Some(Kind::TextToSound),
        other => Kind::from_id(other).filter(|k| MADE.contains(k)),
    }
}

/// How long media_generate waits for a picture or a sound before answering with its job instead.
const QUICK_S: f64 = 60.0;

fn job_lines(jobs: &[crate::jobs::Job]) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    jobs.iter().map(|j| j.line(now)).collect::<Vec<_>>().join("\n")
}

/// Parse the new role-aware form; the old single image stays unchanged when used on its own.
fn video_refs(args: &Value, ctx: &ToolContext<'_>) -> Result<Option<leeway_studio::media::VideoReferences>, String> {
    use leeway_studio::media::{ReferenceImage, VideoReferences};
    let fields = ["start_frame", "end_frame", "reference_images"];
    if !fields.iter().any(|key| args.get(*key).is_some_and(|v| !v.is_null())) {
        return Ok(None);
    }
    let frame = |key: &str| -> Result<Option<PathBuf>, String> {
        match args.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => {
                let path = v
                    .as_str()
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| format!("media_generate: {key} must be a picture path"))?;
                Ok(Some(full(path, ctx)))
            }
        }
    };
    let start = frame("start_frame")?;
    let legacy = frame("image")?;
    if start.is_some() && legacy.is_some() {
        return Err("media_generate: give start_frame or its legacy alias image, not both".into());
    }
    let mut reference_images: Vec<ReferenceImage> = match args.get("reference_images") {
        None | Some(Value::Null) => vec![],
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| format!("media_generate: reference_images: {e}"))?,
    };
    for r in &mut reference_images {
        r.path = if r.path.is_absolute() { r.path.clone() } else { ctx.workdir.join(&r.path) };
    }
    let refs = VideoReferences { start_frame: start.or(legacy), end_frame: frame("end_frame")?, reference_images };
    if refs.is_empty() {
        return Err("media_generate: give at least one video reference picture".into());
    }
    for path in
        refs.start_frame.iter().chain(refs.end_frame.iter()).chain(refs.reference_images.iter().map(|r| &r.path))
    {
        if !path.is_file() {
            return Err(format!("media_generate: there is no file {}", path.display()));
        }
    }
    Ok(Some(refs))
}

pub struct VideoCapabilities;

impl Tool for VideoCapabilities {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "media_video_capabilities".into(),
            description: leeway_prompts::render("workbenches/studio/tools/media_video_capabilities.md", ()),
            parameters: json!({"type": "object", "properties": {
                "protocol": {"type": "string", "description": "Media API id (such as fal, gemini, runway, replicate or openai)."},
                "model": {"type": "string", "description": "Exact model or endpoint id. Give its protocol as well, or leave both out to list the registry."}
            }}),
        }
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        use leeway_studio::media::{self as m, Protocol};
        let protocol = str_arg(args, "protocol")
            .map(|p| Protocol::from_id(p).ok_or_else(|| format!("unknown media protocol {p}")))
            .transpose()?;
        let result = if let Some(model) = str_arg(args, "model") {
            let protocol = protocol.ok_or("media_video_capabilities: give the model's protocol")?;
            m::video_model_capabilities(protocol, model)?
        } else {
            let profiles: Vec<Value> = m::video_capabilities()?
                .into_iter()
                .filter(|p| protocol.is_none_or(|proto| p["protocol"].as_str() == Some(proto.id())))
                .collect();
            let mut result = crate::media::configured_video_capabilities(ctx.config);
            result["profiles"] = json!(profiles);
            result["note"] = json!("Models not listed are unknown, not necessarily unsupported. No live output quality test or account availability is implied.");
            result
        };
        serde_json::to_string_pretty(&result).map_err(|e| e.to_string())
    }
}

impl Tool for Generate {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "media_generate".into(),
            description: leeway_prompts::render("workbenches/studio/tools/media_generate.md", ()),
            parameters: json!({"type": "object", "properties": {
                "kind": {"type": "string", "enum": ["image", "video", "sound"]},
                "prompt": {"type": "string", "description": "What to make."},
                "image": {"type": "string", "description": "The picture to start from (PNG, JPEG or WebP), from the project folder, for a picture or a video."},
                "start_frame": {"type": "string", "description": "Video: the desired first frame, a local picture path."},
                "end_frame": {"type": "string", "description": "Video: the desired last frame, a local picture path."},
                "reference_images": {"type": "array", "description": "Video: role-labelled appearance pictures; check media_video_capabilities before choosing the model.", "items": {
                    "type": "object", "properties": {"path": {"type": "string"}, "role": {"type": "string", "enum": ["character", "environment", "object", "style"]}, "label": {"type": "string"}, "description": {"type": "string"}},
                    "required": ["path", "role", "label"], "additionalProperties": false
                }},
                "seconds": {"type": "number", "description": "How long, for video and sound; the model's own length when left out."},
                "aspect_ratio": {"type": "string", "description": "Its shape, such as 16:9, 9:16 or 1:1."},
                "name": {"type": "string", "description": "The file's name, without its extension; made from the prompt when left out."},
                "model": {"type": "string", "description": "Another exact model, for this call."},
                "provider": {"type": "string", "description": "Optional configured provider id for a structured video call; requires model. Does not change project or Studio settings."},
                "image_field": {"type": "string", "description": "For fal and Replicate models that name their picture input differently, such as image_url or start_image."},
                "options": {"type": "object", "description": "More of the model's own inputs, sent as they are."}
            }, "required": ["kind", "prompt"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        use leeway_studio::media::Ask;
        let video_refs = video_refs(args, ctx)?;
        let kind =
            made_kind(str_arg(args, "kind").unwrap_or(""), str_arg(args, "image").is_some() || video_refs.is_some())
                .ok_or("media_generate: kind is one of image, video or sound")?;
        if video_refs.is_some()
            && !matches!(kind, leeway_studio::media::Kind::TextToVideo | leeway_studio::media::Kind::ImageToVideo)
        {
            return Err("media_generate: start_frame, end_frame and reference_images are video-only inputs".into());
        }
        let prompt = str_arg(args, "prompt").unwrap_or("").to_string();
        let override_provider = str_arg(args, "provider");
        let model = str_arg(args, "model");
        if video_refs.is_some() {
            for (key, parsed) in [("provider", override_provider), ("model", model)] {
                if args.get(key).is_some_and(|v| !v.is_null()) && parsed.is_none() {
                    return Err(format!("media_generate: {key} must be a nonempty string"));
                }
            }
        }
        let (provider, u) = if video_refs.is_some() {
            crate::media::use_video_named(ctx.config, kind, override_provider, model)
        } else {
            if override_provider.is_some() {
                return Err("media_generate: provider overrides require structured video references".into());
            }
            crate::media::use_named(ctx.config, kind).map(|(provider, mut u)| {
                if let Some(m) = model {
                    u.model = m.to_string();
                }
                (provider, u)
            })
        }
        .map_err(|e| format!("media_generate: {e}"))?;
        let image = if video_refs.is_some() { None } else { str_arg(args, "image").map(|p| full(p, ctx)) };
        if let Some(p) = &image {
            if !p.is_file() {
                return Err(format!("media_generate: there is no file {}", p.display()));
            }
        }
        let ask = Ask {
            prompt: prompt.clone(),
            image,
            video_refs,
            seconds: num_arg(args, "seconds"),
            aspect: str_arg(args, "aspect_ratio").map(str::to_owned),
            image_field: str_arg(args, "image_field").map(str::to_owned),
            options: args.get("options").and_then(Value::as_object).cloned().unwrap_or_default(),
        };
        let stem = slug(str_arg(args, "name").unwrap_or(&prompt));
        let stem = if stem == "voice" { kind.folder().trim_end_matches('s').to_string() } else { stem };
        let place = crate::jobs::Place::new(ctx.session_dir, ctx.workdir, ctx.config);
        let mut job = crate::jobs::start(&place, ctx.config, kind, &provider, &u, &ask, &stem)
            .map_err(|e| format!("media_generate: {e}"))?;
        // A picture or a sound that the provider still works on is waited for a little.
        if job.running()
            && !matches!(kind, leeway_studio::media::Kind::TextToVideo | leeway_studio::media::Kind::ImageToVideo)
        {
            job = crate::jobs::wait(ctx.session_dir, std::slice::from_ref(&job.id), QUICK_S, &ctx.cancel)
                .into_iter()
                .next()
                .unwrap_or(job);
        }
        Ok(match job.status.as_str() {
            crate::jobs::DONE => format!(
                "{} ({}) made {}:\n{}\nImport with the full path to place it.",
                u.endpoint.name,
                u.model,
                if job.files.len() == 1 { "1 file".to_string() } else { format!("{} files", job.files.len()) },
                job.files.join("\n")
            ),
            crate::jobs::RUNNING => format!(
                "Started media job {} with {} ({}). Leeway follows it and saves the file to media/{}/ when it is done; carry on, \
                 and call media_wait with this id when you need it.",
                job.id,
                u.endpoint.name,
                u.model,
                kind.folder()
            ),
            _ => return Err(format!("media_generate: {}", job.error)),
        })
    }
}

pub struct Jobs;

impl Tool for Jobs {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "media_jobs".into(),
            description: leeway_prompts::render("workbenches/studio/tools/media_jobs.md", ()),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }

    fn call(&self, _args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        crate::jobs::resume(&crate::jobs::Place::new(ctx.session_dir, ctx.workdir, ctx.config), ctx.config);
        let jobs = crate::jobs::load(ctx.session_dir);
        Ok(if jobs.is_empty() { "No media jobs yet.".into() } else { job_lines(&jobs) })
    }
}

/// How long `media_wait` waits when no `seconds` is given, and the most it waits.
const WAIT_S: u32 = 300;
const WAIT_MAX_S: u32 = 1800;

pub struct Wait;

impl Tool for Wait {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "media_wait".into(),
            description: leeway_prompts::render(
                "workbenches/studio/tools/media_wait.md",
                leeway_prompts::context! { wait_s => WAIT_S, max_s => WAIT_MAX_S },
            ),
            parameters: json!({"type": "object", "properties": {
                "ids": {"type": "array", "items": {"type": "string"}, "description": "The jobs' ids, from media_generate or media_jobs."},
                "seconds": {"type": "number", "description": "The longest to wait."}
            }}),
        }
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        crate::jobs::resume(&crate::jobs::Place::new(ctx.session_dir, ctx.workdir, ctx.config), ctx.config);
        let ids: Vec<String> = args
            .get("ids")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default();
        let seconds = num_arg(args, "seconds").unwrap_or(f64::from(WAIT_S)).clamp(0.0, f64::from(WAIT_MAX_S));
        let jobs = crate::jobs::wait(ctx.session_dir, &ids, seconds, &ctx.cancel);
        if jobs.is_empty() {
            return Ok(if ids.is_empty() {
                "No media jobs are running.".into()
            } else {
                format!("There is no media job {}.", ids.join(", "))
            });
        }
        let still = jobs.iter().filter(|j| j.running()).count();
        let lines = job_lines(&jobs);
        Ok(if still > 0 { format!("{lines}\n{still} still running; they keep going.") } else { lines })
    }
}

pub struct Cancel;

impl Tool for Cancel {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "media_cancel".into(),
            description: leeway_prompts::render("workbenches/studio/tools/media_cancel.md", ()),
            parameters: json!({"type": "object", "properties": {"id": {"type": "string", "description": "The job's id."}}, "required": ["id"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let id = str_arg(args, "id").ok_or("media_cancel: give the job's id")?;
        let job = crate::jobs::stop(ctx.session_dir, ctx.config, id).map_err(|e| format!("media_cancel: {e}"))?;
        Ok(job_lines(&[job]))
    }
}

pub struct Describe;

impl Tool for Describe {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "studio_describe".into(),
            description: leeway_prompts::render("workbenches/studio/tools/studio_describe.md", ()),
            parameters: json!({"type": "object", "properties": {
                "path": {"type": "string", "description": "The video, from the project folder (MP4, MOV or WebM)."},
                "question": {"type": "string", "description": "What to ask about it; a description shot by shot when left out."},
                "model": {"type": "string", "description": "Another model of the same provider, for this call."}
            }, "required": ["path"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        use leeway_studio::media::{describe, Kind};
        let path = full(str_arg(args, "path").ok_or("studio_describe: give the video's path")?, ctx);
        if !path.is_file() {
            return Err(format!("studio_describe: there is no file {}", path.display()));
        }
        let mut u =
            crate::media::use_for(ctx.config, Kind::VideoToText).map_err(|e| format!("studio_describe: {e}"))?;
        if let Some(m) = str_arg(args, "model") {
            u.model = m.to_string();
        }
        let said = describe(&u, &path, str_arg(args, "question").unwrap_or(""), &ctx.cancel)
            .map_err(|e| format!("studio_describe: {e}"))?;
        Ok(format!("{} ({}) on {}:\n{said}", u.endpoint.name, u.model, path.display()))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

/// A file name from `text`: its first few words, lower case, joined by dashes.
fn slug(text: &str) -> String {
    let words: Vec<String> =
        text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).take(6).map(str::to_lowercase).collect();
    let s = words.join("-");
    if s.is_empty() {
        "voice".into()
    } else {
        s.chars().take(48).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn call(tool: &str, args: Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let t = all().into_iter().find(|t| t.spec().name == tool).unwrap_or_else(|| panic!("no tool {tool}"));
        t.call(&args, ctx)
    }

    #[test]
    fn an_edit_is_made_changed_looked_at_and_exported() {
        let (_one, _home) = crate::media::tests::home();
        let w = tempfile::tempdir().unwrap();
        std::env::set_var("LEEWAY_HOME", w.path().join("home"));
        let config = leeway_core::Config::default();
        let session = w.path().join("session");
        let ctx = ToolContext {
            workdir: w.path(),
            session_dir: &session,
            output_path: w.path().join("out.txt"),
            config: &config,
            cancel: Arc::new(AtomicBool::new(false)),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        assert!(call("studio_draft_query", json!({"query": "project"}), &ctx).unwrap_err().contains("no edit yet"));
        call("studio_edit_new", json!({"name": "Promo"}), &ctx).unwrap();
        assert!(call("studio_edit_list", json!({}), &ctx).unwrap().starts_with("Promo (edits/promo"));

        let read = call("studio_draft_query", json!({"query": "project"}), &ctx).unwrap();
        let revision: i64 =
            read.strip_prefix("revision=").and_then(|r| r.split_whitespace().next()).unwrap().parse().unwrap();
        let red = json!({"op": "add_color", "track_id": "tint", "segment_id": "red", "material_id": "red-colour", "start": 0, "duration": 1_000_000, "color": "#FF0000"});
        let tried = call(
            "studio_draft_apply",
            json!({"expected_revision": revision, "requests": [red], "dry_run": true}),
            &ctx,
        )
        .unwrap();
        assert!(!tried.contains("committed=true"), "{tried}");
        let applied = call(
            "studio_draft_apply",
            json!({"edit": "promo", "expected_revision": revision, "requests": [red]}),
            &ctx,
        )
        .unwrap();
        assert!(applied.contains("committed=true"), "{applied}");

        let looked = call("studio_look", json!({"time_us": 500_000, "size": 64}), &ctx).unwrap();
        assert!(looked.ends_with("the picture comes with the next message."), "{looked}");
        let pictures = std::fs::read_dir(session.join(".state/studio")).unwrap().count();
        assert_eq!(pictures, 1);

        let wrote = call("studio_export", json!({"path": "promo.mp4", "size": 480}), &ctx).unwrap();
        assert!(wrote.starts_with("Wrote ") && w.path().join("exports/promo.mp4").is_file(), "{wrote}");
        assert!(call("studio_export", json!({"path": "promo.mp4", "size": 480}), &ctx)
            .unwrap_err()
            .contains("already exists"));
        // Writing over it asks first, whatever the Auto mode's check says; a new file doesn't.
        let export = all().into_iter().find(|t| t.spec().name == "studio_export").unwrap();
        assert!(export
            .asks_first(&json!({"path": "promo.mp4", "replace": true}), w.path())
            .unwrap()
            .contains("promo.mp4"));
        assert!(export.asks_first(&json!({"path": "promo.mp4"}), w.path()).is_none());
        assert!(export.asks_first(&json!({"path": "new.mp4", "replace": true}), w.path()).is_none());
        call("studio_export", json!({"path": "exports/frame.png", "time_us": 100_000}), &ctx).unwrap();
        assert!(w.path().join("exports/frame.png").is_file());
        let probed = call("studio_media_probe", json!({"path": "exports/promo.mp4"}), &ctx).unwrap();
        assert!(probed.contains("height=480") && probed.contains("streams=video,audio"), "{probed}");

        let loud = call("studio_mix_loudness", json!({"lufs": -14}), &ctx).unwrap();
        assert!(loud.starts_with("loudness of the whole mix"), "{loud}");
        assert!(call("studio_catalog_search", json!({"query": "shake"}), &ctx).unwrap().contains("recipe/shake"));

        let now = revision + 1;
        let undone = call("studio_draft_undo", json!({"revision": now}), &ctx).unwrap();
        assert!(undone.contains(&format!("revision={}", now + 1)), "{undone}");

        // Hearing and speaking go through the provider picked in Settings > Studio, from those in Settings > Providers.
        if std::env::var("OPENAI_API_KEY").is_err() && std::env::var("ELEVENLABS_API_KEY").is_err() {
            assert!(call("studio_transcribe", json!({"length_us": 1_000_000}), &ctx)
                .unwrap_err()
                .contains("No provider makes speech to text yet"));
        }
        crate::media::pick(&config, "speech_to_text", "deepgram", "", "").unwrap();
        leeway_providers::http::set_api_key("DEEPGRAM_API_KEY", None);
        let heard = call("studio_transcribe", json!({"length_us": 1_000_000}), &ctx).unwrap_err();
        assert!(heard.contains("There's no Deepgram API key yet. Add one in Settings > Providers"), "{heard}");
        assert!(call("media_generate", json!({"kind": "speech_to_text", "prompt": "x"}), &ctx)
            .unwrap_err()
            .contains("kind is one of"));
        assert!(call("studio_describe", json!({"path": "exports/promo.mp4"}), &ctx)
            .unwrap_err()
            .contains("video to text"));
        assert_eq!(made_kind("image", true), Some(leeway_studio::media::Kind::ImageToImage));
        assert_eq!(made_kind("text_to_video", false), Some(leeway_studio::media::Kind::TextToVideo));
        // A picture made through an endpoint that speaks OpenAI's API lands in media/images.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut s, _) = listener.accept().unwrap();
            let mut got = vec![0u8; 65536];
            let _ = s.read(&mut got);
            let body = json!({"data": [{"b64_json": "UE5H"}]}).to_string();
            write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        let mut mine = config.clone();
        mine.providers.insert(
            "mine".into(),
            json!({"type": "openai-chat", "label": "Mine", "api_base": base, "api_key_env": "MINE_API_KEY", "media_api": "openai",
                   "models": {"my-image-model": {"input": ["text"], "output": "image"}}}),
        );
        crate::media::pick(&mine, "image", "mine", "my-image-model", "").unwrap();
        leeway_providers::http::set_api_key("MINE_API_KEY", Some("k".into()));
        let ctx = ToolContext { config: &mine, ..ctx };
        let made = call("media_generate", json!({"kind": "image", "prompt": "A red kite over hills"}), &ctx).unwrap();
        assert!(made.starts_with("Mine (my-image-model) made 1 file"), "{made}");
        assert_eq!(std::fs::read(w.path().join("media/images/a-red-kite-over-hills.png")).unwrap(), b"PNG");
        // It is kept as one of the chat's media jobs, done.
        let listed = call("media_jobs", json!({}), &ctx).unwrap();
        assert!(
            listed.contains("text to image \"A red kite over hills\" with mine (my-image-model): done"),
            "{listed}"
        );
        assert!(call("media_wait", json!({}), &ctx).unwrap().contains("No media jobs are running"));
        assert!(call("media_cancel", json!({"id": "nope"}), &ctx).unwrap_err().contains("there is no media job nope"));
        assert_eq!(slug("Welcome back, everyone! Today's plan"), "welcome-back-everyone-today-s-plan");
    }
}
