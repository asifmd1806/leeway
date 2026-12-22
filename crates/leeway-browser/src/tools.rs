//! The agent's browser tools. They work in the same tabs the person sees in the side panel, one chat's tabs at a
//! time, and every page they read comes back marked as the website's words, not the person's.

use crate::browser::{global, Owner, LOAD_WAIT};
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// The longest a browser tool runs. Past it the agent gets its turn back with a message, and the call is told to stop.
pub const TOOL_LIMIT: Duration = Duration::from_secs(120);

/// The tools for an agent session. While the person has the browser turned off (Settings > Browser), they aren't
/// offered to the model, running chats included, and a call to one is refused.
pub fn tools() -> Vec<Arc<dyn Tool>> {
    all().into_iter().map(|t| Arc::new(Gated(t)) as Arc<dyn Tool>).collect()
}

/// A browser tool that is there only while the browser is turned on.
struct Gated(Arc<dyn Tool>);

impl Tool for Gated {
    fn spec(&self) -> ToolSpec {
        self.0.spec()
    }
    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        if !crate::sites::current().enabled {
            return Err(crate::system::OFF.into());
        }
        within(self.0.clone(), args, ctx, TOOL_LIMIT)
    }
    fn runs_commands(&self) -> bool {
        self.0.runs_commands()
    }
    fn reads_only(&self, args: &Value) -> bool {
        self.0.reads_only(args)
    }
    fn offered(&self) -> bool {
        crate::sites::current().enabled
    }
}

/// Run `tool` on a thread of its own and wait at most `limit` for it, so a browser that stops answering, a page that
/// never settles or a wait that goes wrong can't hold the turn. Stopping the turn reaches the call as before; at the
/// limit the call is told to stop too, and the agent hears that it timed out.
fn within(tool: Arc<dyn Tool>, args: &Value, ctx: &ToolContext<'_>, limit: Duration) -> Result<String, String> {
    let name = tool.spec().name;
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let (workdir, session_dir, config) = (ctx.workdir.to_path_buf(), ctx.session_dir.to_path_buf(), ctx.config.clone());
    let (output_path, env, budget, sandbox) =
        (ctx.output_path.clone(), ctx.env.clone(), ctx.budget.clone(), ctx.sandbox.clone());
    let (args, cancel) = (args.clone(), stop.clone());
    std::thread::Builder::new()
        .name("leeway-browser-tool".into())
        .spawn(move || {
            let ctx = ToolContext {
                workdir: &workdir,
                session_dir: &session_dir,
                output_path,
                config: &config,
                cancel,
                env,
                budget,
                sandbox,
            };
            let _ = tx.send(tool.call(&args, &ctx));
        })
        .map_err(|e| format!("{name} couldn't start: {e}"))?;
    let until = Instant::now() + limit;
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(result) => return result,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(format!("{name} stopped with no answer.")),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if ctx.cancel.load(Ordering::Relaxed) {
                    stop.store(true, Ordering::Relaxed);
                }
                if Instant::now() >= until {
                    stop.store(true, Ordering::Relaxed);
                    return Err(timed_out(&name, limit));
                }
            }
        }
    }
}

/// What the agent hears when a browser tool runs past its limit.
fn timed_out(name: &str, limit: Duration) -> String {
    format!(
        "{name} didn't finish within {} s, so Leeway stopped it. The page or the browser may be stuck: read the tab \
         with browser_snapshot, or open the page again with browser_navigate.",
        limit.as_secs()
    )
}

fn all() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(Navigate),
        Arc::new(History("browser_back")),
        Arc::new(History("browser_forward")),
        Arc::new(History("browser_reload")),
        Arc::new(Snapshot),
        Arc::new(Text),
        Arc::new(Wait),
        Arc::new(Tabs),
        Arc::new(Act("browser_click")),
        Arc::new(Act("browser_hover")),
        Arc::new(Act("browser_drag")),
        Arc::new(Act("browser_type")),
        Arc::new(Act("browser_fill_form")),
        Arc::new(Act("browser_select")),
        Arc::new(Act("browser_press_key")),
        Arc::new(Act("browser_scroll")),
        Arc::new(Act("browser_dialog")),
        Arc::new(Upload),
        Arc::new(Downloads),
        Arc::new(Script),
        Arc::new(Emulate),
        Arc::new(Screenshot),
        Arc::new(Console),
        Arc::new(Network),
    ]
}

/// Names of the tools, for prompts and settings.
pub const NAMES: &[&str] = &[
    "browser_navigate",
    "browser_back",
    "browser_forward",
    "browser_reload",
    "browser_snapshot",
    "browser_text",
    "browser_wait",
    "browser_tabs",
    "browser_click",
    "browser_hover",
    "browser_drag",
    "browser_type",
    "browser_fill_form",
    "browser_select",
    "browser_press_key",
    "browser_scroll",
    "browser_dialog",
    "browser_upload",
    "browser_downloads",
    "browser_eval",
    "browser_emulate",
    "browser_screenshot",
    "browser_console",
    "browser_network",
];

fn owner(ctx: &ToolContext<'_>) -> Result<Owner, String> {
    let session = ctx.session_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let meta = leeway_core::session::Session::open(ctx.session_dir).and_then(|s| s.load_meta()).ok();
    let project = meta.as_ref().and_then(|m| m.project.clone()).filter(|p| !p.is_empty());
    if project.is_none() {
        return Err("The browser works in project chats; this chat has no project.".into());
    }
    let mut folders = vec![ctx.workdir.to_path_buf()];
    if let Some(m) = meta {
        if m.cwd != ctx.workdir {
            folders.push(m.cwd);
        }
    }
    Ok(Owner { session, project, folders })
}

/// The chat's tab the tools act on: the one named, or the one in use.
fn tab_for(args: &Value, owner: &Owner) -> Result<String, String> {
    let b = global();
    if let Some(id) = args.get("tab").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        b.select(&owner.session, id).map_err(|e| e.to_string())?;
        return Ok(id.to_string());
    }
    b.current(&owner.session)
        .ok_or_else(|| "No browser tab is open in this chat; open a page with browser_navigate first.".into())
}

fn tab_param() -> Value {
    json!({"type": "string", "description": "A tab id from browser_tabs. Leave out for the tab in use."})
}

/// After moving to a page: wait for it, then hand back what it shows.
fn after_load(tab: &str, ctx: &ToolContext<'_>) -> Result<String, String> {
    let b = global();
    b.wait_loaded(tab, LOAD_WAIT, &ctx.cancel);
    let t = b.tab(tab).ok_or("The tab closed.")?;
    let head = if t.loading {
        format!("Tab {}: {} is still loading; this is what it shows so far.\n", t.id, t.url)
    } else {
        format!("Tab {}: {}\n", t.id, t.url)
    };
    Ok(format!("{head}{}{}", downloaded(tab, ctx), b.snapshot(tab).map_err(|e| e.to_string())?))
}

/// Lines on files the tab downloaded since the agent last heard (waiting a while for ones still coming in), or
/// nothing. One that Chrome hasn't announced yet comes with the next call.
fn downloaded(tab: &str, ctx: &ToolContext<'_>) -> String {
    let new = global().new_downloads(tab, Duration::ZERO, Duration::from_secs(30), &ctx.cancel);
    new.iter()
        .map(|d| format!("Downloaded: {}. Copy it into the project with browser_downloads.\n", d.line()))
        .collect()
}

/// After acting in a page: wait for a page it opened, or a moment for the page to answer, then read it.
fn after_act(tab: &str, ctx: &ToolContext<'_>, done: &str) -> Result<String, String> {
    let b = global();
    std::thread::sleep(Duration::from_millis(250));
    if b.tab(tab).is_some_and(|t| t.loading) {
        b.wait_loaded(tab, LOAD_WAIT, &ctx.cancel);
    }
    let files = downloaded(tab, ctx);
    let t = b.tab(tab).ok_or("The tab closed.")?;
    Ok(format!("{done}\n{files}Tab {}: {}\n{}", t.id, t.url, b.snapshot(tab).map_err(|e| e.to_string())?))
}

/// The tab to act in, once the person has handed it back and no dialog is in the way, with the panel saying
/// what the agent does there.
fn act_on(
    args: &Value,
    ctx: &ToolContext<'_>,
    name: &str,
    dialog_ok: bool,
) -> Result<(String, crate::browser::Busy), String> {
    let owner = owner(ctx)?;
    let tab = tab_for(args, &owner)?;
    let b = global();
    b.wait_control(&tab, &ctx.cancel).map_err(|e| e.to_string())?;
    if !dialog_ok {
        b.ensure_no_dialog(&tab).map_err(|e| e.to_string())?;
    }
    let what = describe_text(&owner.session, name, args).map(|w| doing(&w)).unwrap_or_else(|| "Working".into());
    let busy = b.busy(&tab, &what);
    Ok((tab, busy))
}

fn ref_param(what: &str) -> Value {
    json!({"type": "string", "description": format!("The ref of {what}, from the last browser_snapshot (like e3).")})
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| format!("needs {key}"))
}

fn said(r: &crate::snapshot::Ref) -> String {
    if r.name.is_empty() {
        format!("{} ({})", r.id, r.role)
    } else {
        format!("{} ({} \"{}\")", r.id, r.role, r.name)
    }
}

struct Navigate;

impl Tool for Navigate {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "browser_navigate".into(),
            description: "Open a web page in the browser the person sees in the side panel, and read it. Opens a tab \
                          if this chat has none (or with new_tab). Returns the page as an outline: things you can act \
                          on carry a ref like [ref=e3]. Sites the person blocked in Settings don't open."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "The address; https:// is added if left out (http:// for localhost)."},
                    "new_tab": {"type": "boolean", "description": "Open it in a new tab rather than the one in use."},
                    "tab": tab_param()
                },
                "required": ["url"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let url = args
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .ok_or("browser_navigate needs a url")?;
        let owner = owner(ctx)?;
        let b = global();
        let new_tab = args.get("new_tab").and_then(Value::as_bool).unwrap_or(false);
        let tab = match tab_for(args, &owner) {
            Ok(t) if !new_tab => t,
            _ => b.open(&owner, None).map_err(|e| crate::system::for_agent(e.to_string()))?.id,
        };
        b.go(&tab, url).map_err(|e| e.to_string())?;
        after_load(&tab, ctx)
    }
}

struct History(&'static str);

impl Tool for History {
    fn spec(&self) -> ToolSpec {
        let what = match self.0 {
            "browser_back" => "Go back to the previous page in a browser tab",
            "browser_forward" => "Go forward again in a browser tab",
            _ => "Reload the page in a browser tab",
        };
        ToolSpec {
            name: self.0.into(),
            description: format!("{what}, and read the page it shows."),
            parameters: json!({"type": "object", "properties": {"tab": tab_param()}}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let owner = owner(ctx)?;
        let tab = tab_for(args, &owner)?;
        let action = self.0.trim_start_matches("browser_");
        global().history(&tab, action).map_err(|e| e.to_string())?;
        after_load(&tab, ctx)
    }
}

struct Snapshot;

impl Tool for Snapshot {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "browser_snapshot".into(),
            description: "Read the page in a browser tab as an outline of what's on it (headings, text, links, \
                          buttons, fields), with refs like [ref=e3] on what can be acted on. Use it again after the \
                          page changes: refs are only good for the snapshot that gave them."
                .into(),
            parameters: json!({"type": "object", "properties": {"tab": tab_param()}}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let owner = owner(ctx)?;
        let tab = tab_for(args, &owner)?;
        let b = global();
        let t = b.tab(&tab).ok_or("The tab closed.")?;
        Ok(format!("Tab {}: {}\n{}", t.id, t.url, b.snapshot(&tab).map_err(|e| e.to_string())?))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

struct Text;

impl Tool for Text {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "browser_text".into(),
            description: "Read all the visible text of the page in a browser tab, as plain text (for long articles \
                          and docs; browser_snapshot shows the page's parts and what can be acted on)."
                .into(),
            parameters: json!({"type": "object", "properties": {"tab": tab_param()}}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let owner = owner(ctx)?;
        let tab = tab_for(args, &owner)?;
        global().text(&tab).map_err(|e| e.to_string())
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

struct Wait;

impl Tool for Wait {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "browser_wait".into(),
            description: "Wait in a browser tab until some text shows on the page, until some text goes, or for a \
                          number of seconds (at most 30), then read the page."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "text": {"type": "string", "description": "Wait until the page shows this text."},
                    "gone": {"type": "string", "description": "Wait until this text is no longer on the page."},
                    "seconds": {"type": "number", "description": "Wait this long (at most 30); with text or gone, the most to wait (10 if left out)."},
                    "tab": tab_param()
                }
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let owner = owner(ctx)?;
        let tab = tab_for(args, &owner)?;
        let b = global();
        let appear = args.get("text").and_then(Value::as_str).filter(|s| !s.is_empty());
        let gone = args.get("gone").and_then(Value::as_str).filter(|s| !s.is_empty());
        let secs = args
            .get("seconds")
            .and_then(Value::as_f64)
            .unwrap_or(if appear.is_some() || gone.is_some() { 10.0 } else { 2.0 })
            .clamp(0.0, 30.0);
        let deadline = Instant::now() + Duration::from_secs_f64(secs);
        let mut met = appear.is_none() && gone.is_none();
        while Instant::now() < deadline && !ctx.cancel.load(Ordering::Relaxed) {
            if let Some(want) = appear.or(gone) {
                let probe = format!("(document.body ? document.body.innerText : '').includes({})", json!(want));
                let has = b.eval(&tab, &probe).map_err(|e| e.to_string())?.as_bool().unwrap_or(false);
                if has == appear.is_some() {
                    met = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        let t = b.tab(&tab).ok_or("The tab closed.")?;
        let head = match (appear, gone, met) {
            (Some(w), _, false) => format!("The page didn't show {w:?} within {secs} s.\n"),
            (_, Some(w), false) => format!("{w:?} was still on the page after {secs} s.\n"),
            _ => String::new(),
        };
        Ok(format!("{head}Tab {}: {}\n{}", t.id, t.url, b.snapshot(&tab).map_err(|e| e.to_string())?))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

struct Tabs;

impl Tool for Tabs {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "browser_tabs".into(),
            description: "List this chat's browser tabs, open a new one, pick the one to work in, or close one.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["list", "new", "select", "close"]},
                    "tab": {"type": "string", "description": "The tab to pick or close."},
                    "url": {"type": "string", "description": "For new: the page to open."}
                },
                "required": ["action"]
            }),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let owner = owner(ctx)?;
        let b = global();
        let tab_arg = args.get("tab").and_then(Value::as_str).unwrap_or("");
        match args.get("action").and_then(Value::as_str).unwrap_or("list") {
            "new" => {
                let t = b.open(&owner, None).map_err(|e| crate::system::for_agent(e.to_string()))?;
                match args.get("url").and_then(Value::as_str).filter(|u| !u.trim().is_empty()) {
                    Some(u) => {
                        b.go(&t.id, u).map_err(|e| e.to_string())?;
                        after_load(&t.id, ctx)
                    }
                    None => Ok(format!("Opened tab {} (empty). It's the tab in use now.", t.id)),
                }
            }
            "select" => {
                b.select(&owner.session, tab_arg).map_err(|e| e.to_string())?;
                let t = b.tab(tab_arg).ok_or("The tab closed.")?;
                Ok(format!("Tab {} is in use now: {} ({})", t.id, t.title, t.url))
            }
            "close" => {
                let id = if tab_arg.is_empty() { tab_for(args, &owner)? } else { tab_arg.to_string() };
                if !b.tab(&id).is_some_and(|t| t.owner.session == owner.session) {
                    return Err(format!("This chat has no browser tab {id}."));
                }
                b.close(&id).map_err(|e| e.to_string())?;
                Ok(format!("Closed tab {id}."))
            }
            _ => {
                let tabs = b.tabs(&owner.session);
                if tabs.is_empty() {
                    return Ok("This chat has no browser tabs open.".into());
                }
                let current = b.current(&owner.session);
                Ok(tabs
                    .iter()
                    .map(|t| {
                        let id = t["id"].as_str().unwrap_or("");
                        let mark = if current.as_deref() == Some(id) { " (in use)" } else { "" };
                        format!(
                            "{id}{mark}: {} — {}",
                            t["title"].as_str().unwrap_or(""),
                            t["url"].as_str().unwrap_or("")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
        }
    }

    fn reads_only(&self, args: &Value) -> bool {
        matches!(args.get("action").and_then(Value::as_str).unwrap_or("list"), "list" | "select")
    }
}

// ---- acting in a page ----------------------------------------------------------------------------------------------

/// The tools that press, type and pick in a page (one struct, told apart by name).
struct Act(&'static str);

impl Tool for Act {
    fn spec(&self) -> ToolSpec {
        let tab = tab_param();
        let (description, parameters) = match self.0 {
            "browser_click" => (
                "Press a button, link or other element on the page in a browser tab, the way a person would. Then \
                 read the page.",
                json!({"type": "object", "properties": {
                    "ref": ref_param("what to press"),
                    "double": {"type": "boolean", "description": "Double-click."},
                    "button": {"type": "string", "enum": ["left", "right", "middle"], "description": "Which mouse button (left if left out)."},
                    "modifiers": {"type": "array", "items": {"type": "string", "enum": ["Alt", "Control", "Meta", "Shift"]}, "description": "Keys held while pressing."},
                    "tab": tab
                }, "required": ["ref"]}),
            ),
            "browser_hover" => (
                "Point at an element on the page without pressing it (to open a menu or show a tip). Then read the page.",
                json!({"type": "object", "properties": {"ref": ref_param("what to point at"), "tab": tab}, "required": ["ref"]}),
            ),
            "browser_drag" => (
                "Drag one element onto another on the page (sortable lists, sliders, boards). Then read the page.",
                json!({"type": "object", "properties": {"from": ref_param("what to drag"), "to": ref_param("where to drop it"), "tab": tab}, "required": ["from", "to"]}),
            ),
            "browser_type" => (
                "Type into a field on the page. Replaces what the field holds, unless slowly is set (then it types key by \
                 key after what's there, for fields that react to each key). Then read the page.",
                json!({"type": "object", "properties": {
                    "ref": ref_param("the field"),
                    "text": {"type": "string", "description": "What to type."},
                    "submit": {"type": "boolean", "description": "Press Enter after typing."},
                    "slowly": {"type": "boolean", "description": "Type one key at a time."},
                    "tab": tab
                }, "required": ["ref", "text"]}),
            ),
            "browser_fill_form" => (
                "Fill several fields of a form at once: text fields get the text, boxes and switches take true or \
                 false, lists take the option to pick. Doesn't send the form. Then read the page.",
                json!({"type": "object", "properties": {
                    "fields": {"type": "array", "items": {"type": "object", "properties": {
                        "ref": ref_param("the field"),
                        "value": {"type": "string", "description": "The text, true or false, or the option."}
                    }, "required": ["ref", "value"]}},
                    "tab": tab
                }, "required": ["fields"]}),
            ),
            "browser_select" => (
                "Pick one or more options in a list (a select element) on the page, by value or by the words shown. \
                 Then read the page.",
                json!({"type": "object", "properties": {
                    "ref": ref_param("the list"),
                    "values": {"type": "array", "items": {"type": "string"}, "description": "The options to pick."},
                    "tab": tab
                }, "required": ["ref", "values"]}),
            ),
            "browser_press_key" => (
                "Press a key or a combination in a browser tab, where the page has its focus: Enter, Tab, Escape, \
                 ArrowDown, PageDown, a character, or a combination like Control+a or Shift+Tab. Then read the page.",
                json!({"type": "object", "properties": {"key": {"type": "string", "description": "The key or combination."}, "tab": tab}, "required": ["key"]}),
            ),
            "browser_scroll" => (
                "Scroll the page in a browser tab, or bring an element into view. Says how far down the page is.",
                json!({"type": "object", "properties": {
                    "ref": ref_param("an element to bring into view"),
                    "direction": {"type": "string", "enum": ["down", "up", "left", "right"], "description": "Which way (down if left out)."},
                    "pixels": {"type": "number", "description": "How far (most of a screen if left out)."},
                    "tab": tab
                }}),
            ),
            _ => (
                "Answer the confirm or prompt a page in a browser tab is waiting on: OK or Cancel, with the text to \
                 enter for a prompt. Then read the page.",
                json!({"type": "object", "properties": {
                    "accept": {"type": "boolean", "description": "OK (true) or Cancel (false)."},
                    "text": {"type": "string", "description": "For a prompt: what to enter."},
                    "tab": tab
                }, "required": ["accept"]}),
            ),
        };
        ToolSpec { name: self.0.into(), description: description.into(), parameters }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let name = self.0;
        let (tab, _busy) = act_on(args, ctx, name, name == "browser_dialog")?;
        let b = global();
        let e = |e: anyhow::Error| e.to_string();
        // What was done, and whether the page should follow it.
        let run = || -> Result<(String, bool), String> {
            let done = match name {
                "browser_click" => {
                    let button = args.get("button").and_then(Value::as_str).unwrap_or("left");
                    let button = if ["left", "right", "middle"].contains(&button) { button } else { "left" };
                    let double = args.get("double").and_then(Value::as_bool).unwrap_or(false);
                    let mods = args
                        .get("modifiers")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .fold(0, |m, k| {
                            m | match k {
                                "Alt" => 1,
                                "Control" => 2,
                                "Meta" => 4,
                                "Shift" => 8,
                                _ => 0,
                            }
                        });
                    let r =
                        b.click(&tab, str_arg(args, "ref")?, button, if double { 2 } else { 1 }, mods).map_err(e)?;
                    format!("{} {}.", if double { "Double-clicked" } else { "Clicked" }, said(&r))
                }
                "browser_hover" => format!("Pointing at {}.", said(&b.hover(&tab, str_arg(args, "ref")?).map_err(e)?)),
                "browser_drag" => {
                    let (a, z) = b.drag(&tab, str_arg(args, "from")?, str_arg(args, "to")?).map_err(e)?;
                    format!("Dragged {} onto {}.", said(&a), said(&z))
                }
                "browser_type" => {
                    let text = args.get("text").and_then(Value::as_str).unwrap_or("");
                    let submit = args.get("submit").and_then(Value::as_bool).unwrap_or(false);
                    let slowly = args.get("slowly").and_then(Value::as_bool).unwrap_or(false);
                    let r = b.type_into(&tab, str_arg(args, "ref")?, text, slowly, submit).map_err(e)?;
                    format!("Typed into {}{}.", said(&r), if submit { " and pressed Enter" } else { "" })
                }
                "browser_fill_form" => {
                    let fields = args.get("fields").and_then(Value::as_array).cloned().unwrap_or_default();
                    if fields.is_empty() {
                        return Err("browser_fill_form needs fields".into());
                    }
                    let mut lines = vec![];
                    for f in &fields {
                        let r = str_arg(f, "ref")?;
                        let value = match &f["value"] {
                            Value::String(s) => s.clone(),
                            Value::Null => String::new(),
                            v => v.to_string(),
                        };
                        let rf = b.find_ref(&tab, r).map_err(e)?;
                        let line = match rf.role.as_str() {
                            "checkbox" | "radio" | "switch" | "menuitemcheckbox" | "menuitemradio" => {
                                let on = matches!(
                                    value.trim().to_lowercase().as_str(),
                                    "true" | "yes" | "on" | "1" | "checked"
                                );
                                let (rf, changed) = b.set_checked(&tab, r, on).map_err(e)?;
                                format!(
                                    "{} {}{}",
                                    if on { "ticked" } else { "unticked" },
                                    said(&rf),
                                    if changed { "" } else { " (already)" }
                                )
                            }
                            "combobox" | "listbox" | "PopUpButton" => {
                                match b.pick(&tab, r, std::slice::from_ref(&value)) {
                                    Ok((rf, picked)) => format!("picked {:?} in {}", picked.join(", "), said(&rf)),
                                    // A combobox that's a text field with suggestions: type into it.
                                    Err(_) => format!(
                                        "filled {}",
                                        said(&b.type_into(&tab, r, &value, false, false).map_err(e)?)
                                    ),
                                }
                            }
                            _ => format!("filled {}", said(&b.type_into(&tab, r, &value, false, false).map_err(e)?)),
                        };
                        lines.push(line);
                    }
                    format!("Filled in the form: {}.", lines.join("; "))
                }
                "browser_select" => {
                    let values: Vec<String> = args
                        .get("values")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))
                        .collect();
                    if values.is_empty() {
                        return Err("browser_select needs values".into());
                    }
                    let (r, picked) = b.pick(&tab, str_arg(args, "ref")?, &values).map_err(e)?;
                    format!(
                        "Picked {} in {}.",
                        picked.iter().map(|p| format!("{p:?}")).collect::<Vec<_>>().join(", "),
                        said(&r)
                    )
                }
                "browser_press_key" => {
                    let key = str_arg(args, "key")?;
                    b.press(&tab, key).map_err(e)?;
                    format!("Pressed {key}.")
                }
                "browser_scroll" => {
                    let px = args.get("pixels").and_then(Value::as_f64).unwrap_or(600.0).clamp(1.0, 20_000.0);
                    let (dx, dy) = match args.get("direction").and_then(Value::as_str).unwrap_or("down") {
                        "up" => (0.0, -px),
                        "left" => (-px, 0.0),
                        "right" => (px, 0.0),
                        _ => (0.0, px),
                    };
                    let r = args.get("ref").and_then(Value::as_str).filter(|s| !s.trim().is_empty());
                    return Ok((b.scroll(&tab, r, dx, dy).map_err(e)?, false));
                }
                _ => {
                    let accept = args.get("accept").and_then(Value::as_bool).unwrap_or(false);
                    let d = b.answer_dialog(&tab, accept, args.get("text").and_then(Value::as_str)).map_err(e)?;
                    format!("Answered the {} \"{}\" with {}.", d.kind, d.message, if accept { "OK" } else { "Cancel" })
                }
            };
            Ok((done, true))
        };
        let outcome = run();
        // The person took the tab partway: wait for them to hand it back, then show the page as they left it.
        if b.tab(&tab).is_some_and(|t| t.person) {
            let what = match &outcome {
                Ok((done, _)) => done.clone(),
                Err(err) => format!("Stopped: {err}"),
            };
            b.wait_control(&tab, &ctx.cancel).map_err(|e| e.to_string())?;
            let note = format!("{what}\nThe person took control of the tab while you worked, and has handed it back. They may have changed the page, so check it before going on.");
            return after_act(&tab, ctx, &note);
        }
        match outcome? {
            (done, true) => after_act(&tab, ctx, &done),
            (done, false) => Ok(done),
        }
    }
}

// ---- files in and out --------------------------------------------------------------------------------------------

/// The files to upload: in the project's folders or this chat's downloads, and only those.
fn upload_files(args: &Value, owner: &Owner, ctx: &ToolContext<'_>) -> Result<Vec<std::path::PathBuf>, String> {
    let names: Vec<&str> = args
        .get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .collect();
    if names.is_empty() {
        return Err("browser_upload needs files".into());
    }
    let downloads = crate::browser::files_folder(&owner.session);
    let roots: Vec<std::path::PathBuf> =
        owner.folders.iter().chain(std::iter::once(&downloads)).filter_map(|d| d.canonicalize().ok()).collect();
    names
        .iter()
        .map(|f| {
            let p = std::path::Path::new(f);
            let p = if p.is_absolute() { p.to_path_buf() } else { ctx.workdir.join(p) };
            let c = p.canonicalize().map_err(|_| format!("There's no file {f}."))?;
            if !c.is_file() {
                return Err(format!("{f} isn't a file."));
            }
            if !roots.iter().any(|r| c.starts_with(r)) {
                return Err(format!("{f} is outside the project's folder and this chat's downloads; browser_upload only takes files from those."));
            }
            Ok(c)
        })
        .collect()
}

struct Upload;

impl Tool for Upload {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "browser_upload".into(),
            description: "Upload files into a page in a browser tab: give the ref of the file field, or of the button \
                          that opens the page's file picker (leave ref out when the page already opened one). Files \
                          come from the project's folder (paths relative to it) or this chat's downloads. Doesn't \
                          send the form. Then read the page."
                .into(),
            parameters: json!({"type": "object", "properties": {
                "files": {"type": "array", "items": {"type": "string"}, "description": "The files to upload."},
                "ref": ref_param("the file field or the button that opens the picker"),
                "tab": tab_param()
            }, "required": ["files"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let owner = owner(ctx)?;
        let files = upload_files(args, &owner, ctx)?;
        let (tab, _busy) = act_on(args, ctx, "browser_upload", false)?;
        let r = args.get("ref").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let b = global();
        let done = b.upload(&tab, r, &files, &ctx.cancel).map_err(|e| e.to_string());
        if b.tab(&tab).is_some_and(|t| t.person) {
            let what = done.clone().unwrap_or_else(|e| format!("Stopped: {e}"));
            b.wait_control(&tab, &ctx.cancel).map_err(|e| e.to_string())?;
            let note = format!("{what}\nThe person took control of the tab while you worked, and has handed it back. They may have changed the page, so check it before going on.");
            return after_act(&tab, ctx, &note);
        }
        after_act(&tab, ctx, &done?)
    }
}

struct Downloads;

impl Tool for Downloads {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "browser_downloads".into(),
            description:
                "The files pages downloaded in this chat (they're kept in the chat's own folder, up to 200 MB \
                          each), or copy one into the project with action save."
                    .into(),
            parameters: json!({"type": "object", "properties": {
                "action": {"type": "string", "enum": ["list", "save"], "description": "list (if left out) or save."},
                "name": {"type": "string", "description": "For save: the download's name, as the list gives it."},
                "to": {"type": "string", "description": "For save: where in the project, relative to its folder (the download's name at the top if left out)."}
            }}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let owner = owner(ctx)?;
        let all = global().downloads(&owner.session);
        if args.get("action").and_then(Value::as_str) != Some("save") {
            if all.is_empty() {
                return Ok("No downloads in this chat yet.".into());
            }
            return Ok(all.iter().map(|d| format!("- {}", d.line())).collect::<Vec<_>>().join("\n"));
        }
        let name = str_arg(args, "name")?;
        let d = all.iter().rev().find(|d| {
            d.state == "done"
                && (d.name == name || d.path.as_ref().is_some_and(|p| p.file_name().is_some_and(|n| n == name)))
        });
        let from = d
            .and_then(|d| d.path.clone())
            .filter(|p| p.is_file())
            .ok_or_else(|| format!("No finished download named {name}; browser_downloads lists them."))?;
        let to = args.get("to").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).unwrap_or(name);
        let rel = std::path::Path::new(to);
        if rel.is_absolute()
            || rel.components().any(|c| !matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir))
        {
            return Err("to is a path inside the project's folder, like docs/report.pdf.".into());
        }
        let dest = ctx.workdir.join(rel);
        if dest.exists() {
            return Err(format!("{to} already exists in the project; pick another name."));
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(&from, &dest).map_err(|e| format!("Couldn't copy it: {e}"))?;
        Ok(format!(
            "Copied {} to {to} in the project.",
            from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        ))
    }

    fn reads_only(&self, args: &Value) -> bool {
        args.get("action").and_then(Value::as_str) != Some("save")
    }
}

// ---- scripts, sizes, pictures, logs -------------------------------------------------------------------------------

struct Script;

impl Tool for Script {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "browser_eval".into(),
            description: "Run JavaScript in the page in a browser tab and get its value back as JSON. Give an \
                          expression (document.title) or a function (() => ...); with a ref, the function gets that \
                          element ((el) => el.value). The person can turn this off in Settings > Browser."
                .into(),
            parameters: json!({"type": "object", "properties": {
                "function": {"type": "string", "description": "The expression or function."},
                "ref": ref_param("an element to hand the function"),
                "tab": tab_param()
            }, "required": ["function"]}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        if !crate::sites::current().javascript {
            return Err("The person turned off running JavaScript in pages (Settings > Browser).".into());
        }
        let code = str_arg(args, "function")?;
        let (tab, _busy) = act_on(args, ctx, "browser_eval", false)?;
        let b = global();
        let r = args.get("ref").and_then(Value::as_str).filter(|s| !s.trim().is_empty());
        let v = b.run_script(&tab, code, r).map_err(|e| format!("The script failed: {e}"))?;
        let mut out = if v.is_null() {
            "undefined (or null)".to_string()
        } else {
            serde_json::to_string_pretty(&v).unwrap_or_default()
        };
        if out.len() > 20_000 {
            let mut cut = 20_000;
            while !out.is_char_boundary(cut) {
                cut -= 1;
            }
            out.truncate(cut);
            out.push_str("\n… (cut at 20,000 characters)");
        }
        let t = b.tab(&tab).ok_or("The tab closed.")?;
        Ok(crate::snapshot::wrap(&t.url, &t.title, &format!("{out}\n")))
    }
}

struct Emulate;

impl Tool for Emulate {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "browser_emulate".into(),
            description: "Show the page in a browser tab at a phone's or a tablet's size (or a width and height of \
                          your own), back at the panel's size (desktop), or with a light or dark color scheme."
                .into(),
            parameters: json!({"type": "object", "properties": {
                "device": {"type": "string", "enum": ["phone", "tablet", "desktop"]},
                "width": {"type": "number"},
                "height": {"type": "number"},
                "color_scheme": {"type": "string", "enum": ["light", "dark", "auto"]},
                "tab": tab_param()
            }}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        use crate::browser::Emulation;
        let (tab, _busy) = act_on(args, ctx, "browser_emulate", false)?;
        let b = global();
        let w = args.get("width").and_then(Value::as_f64);
        let h = args.get("height").and_then(Value::as_f64);
        let device = args.get("device").and_then(Value::as_str);
        let current = b.tab(&tab).and_then(|t| t.emulate);
        let size = match (device, w, h) {
            (Some("desktop"), None, None) => None,
            (Some("phone"), None, None) => Some(Emulation::phone()),
            (Some("tablet"), None, None) => Some(Emulation::tablet()),
            (d, Some(w), Some(h)) => {
                let base = match d {
                    Some("phone") => Emulation::phone(),
                    Some("tablet") => Emulation::tablet(),
                    _ => Emulation { width: 0, height: 0, scale: 1.0, mobile: false },
                };
                Some(Emulation { width: (w as u32).clamp(200, 4000), height: (h as u32).clamp(150, 8000), ..base })
            }
            (None, None, None) => current,
            _ => return Err("Give a device, or both width and height.".into()),
        };
        let scheme = args.get("color_scheme").and_then(Value::as_str);
        b.emulate(&tab, size, scheme).map_err(|e| e.to_string())?;
        let mut done = match size {
            Some(s) => format!(
                "The page is {}×{}{} now.",
                s.width,
                s.height,
                if s.mobile { " with touch, like a phone or tablet" } else { "" }
            ),
            None => "The page takes the panel's size again.".into(),
        };
        if let Some(s) = scheme {
            done.push_str(&format!(" Color scheme: {s}."));
        }
        after_act(&tab, ctx, &done)
    }
}

struct Screenshot;

impl Tool for Screenshot {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "browser_screenshot".into(),
            description: "Take a picture of the page in a browser tab (what it shows, the whole page, or one \
                          element) and look at it: it comes with the next message. For checking how a page looks; \
                          browser_snapshot is better for reading it."
                .into(),
            parameters: json!({"type": "object", "properties": {
                "ref": ref_param("one element to picture"),
                "full_page": {"type": "boolean", "description": "The whole page, not just what it shows."},
                "tab": tab_param()
            }}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let owner = owner(ctx)?;
        let tab = tab_for(args, &owner)?;
        let b = global();
        b.ensure_no_dialog(&tab).map_err(|e| e.to_string())?;
        let r = args.get("ref").and_then(Value::as_str).filter(|s| !s.trim().is_empty());
        let full = args.get("full_page").and_then(Value::as_bool).unwrap_or(false);
        let png = b.screenshot(&tab, r, full).map_err(|e| e.to_string())?;
        // Under .state, so the picture isn't kept as one of the chat's artifacts.
        let dir = ctx.session_dir.join(".state").join("browser");
        std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't keep the picture: {e}"))?;
        let stamp =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let path = dir.join(format!("{tab}-{stamp}.png"));
        std::fs::write(&path, &png).map_err(|e| format!("couldn't keep the picture: {e}"))?;
        leeway_core::artifact::attach(ctx.session_dir, &[path.display().to_string()])
            .map_err(|e| format!("couldn't show the picture: {e}"))?;
        let (w, h) = png_size(&png).unwrap_or((0, 0));
        let t = b.tab(&tab).ok_or("The tab closed.")?;
        let what = match (r, full) {
            (Some(r), _) => format!("{r} on "),
            (None, true) => "the whole page of ".into(),
            (None, false) => String::new(),
        };
        Ok(format!("Took a picture of {what}tab {} ({}, {w}×{h} pixels); it comes with the next message.", t.id, t.url))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

/// A PNG's width and height, from its header.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || &png[1..4] != b"PNG" {
        return None;
    }
    let w = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(png[20..24].try_into().ok()?);
    Some((w, h))
}

struct Console;

impl Tool for Console {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "browser_console".into(),
            description: "Read what the pages in a browser tab wrote to the console (logs, warnings, errors), oldest \
                          first."
                .into(),
            parameters: json!({"type": "object", "properties": {
                "problems": {"type": "boolean", "description": "Only errors and warnings."},
                "clear": {"type": "boolean", "description": "Empty the list after reading it."},
                "tab": tab_param()
            }}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let owner = owner(ctx)?;
        let tab = tab_for(args, &owner)?;
        let b = global();
        let problems = args.get("problems").and_then(Value::as_bool).unwrap_or(false);
        let clear = args.get("clear").and_then(Value::as_bool).unwrap_or(false);
        let lines = b.console(&tab, problems, clear);
        let t = b.tab(&tab).ok_or("The tab closed.")?;
        if lines.is_empty() {
            return Ok(format!("Tab {}: nothing in the console{}.", t.id, if problems { " but logs" } else { "" }));
        }
        Ok(crate::snapshot::wrap(&t.url, &t.title, &format!("{}\n", lines.join("\n"))))
    }

    fn reads_only(&self, args: &Value) -> bool {
        !args.get("clear").and_then(Value::as_bool).unwrap_or(false)
    }
}

struct Network;

impl Tool for Network {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "browser_network".into(),
            description: "List the requests the pages in a browser tab made (method, status, address), or show one \
                          request in full with what came back. Cookies and authorization headers are left out."
                .into(),
            parameters: json!({"type": "object", "properties": {
                "filter": {"type": "string", "description": "Only requests whose address contains this."},
                "request": {"type": "string", "description": "The id of one request from the list, to show in full."},
                "tab": tab_param()
            }}),
        }
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        let owner = owner(ctx)?;
        let tab = tab_for(args, &owner)?;
        let b = global();
        let t = b.tab(&tab).ok_or("The tab closed.")?;
        if let Some(id) = args.get("request").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
            let full = b.request(&tab, id).map_err(|e| e.to_string())?;
            return Ok(crate::snapshot::wrap(&t.url, &t.title, &full));
        }
        let filter = args.get("filter").and_then(Value::as_str).unwrap_or("");
        let lines = b.network(&tab, filter);
        if lines.is_empty() {
            return Ok(format!(
                "Tab {}: no requests{}.",
                t.id,
                if filter.is_empty() { String::new() } else { format!(" to addresses with {filter:?}") }
            ));
        }
        let shown = lines.len().min(150);
        let mut out = lines[lines.len() - shown..].join("\n");
        if shown < lines.len() {
            out = format!("(the last {shown} of {})\n{out}", lines.len());
        }
        Ok(crate::snapshot::wrap(&t.url, &t.title, &format!("{out}\n")))
    }

    fn reads_only(&self, _args: &Value) -> bool {
        true
    }
}

// ---- what a call is about to do, in words --------------------------------------------------------------------------

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| {
            u.host_str().map(|h| match u.port() {
                Some(p) => format!("{h}:{p}"),
                None => h.to_string(),
            })
        })
        .unwrap_or_else(|| url.to_string())
}

fn quoted(s: &str, n: usize) -> String {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= n {
        s
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

/// A browser call in words, with the element's name in **bold**: "Click **Pay $24.00** on shop.example". None for
/// tools that aren't the browser's.
pub fn describe_text(session: &str, tool: &str, args: &Value) -> Option<String> {
    if !tool.starts_with("browser_") {
        return None;
    }
    let b = global();
    let t = b.tab_of(session, args);
    let host = t.as_ref().map(|t| host_of(&t.url)).filter(|h| !h.is_empty() && h != "about:blank");
    let on = host.as_ref().map(|h| format!(" on {h}")).unwrap_or_default();
    let name = |key: &str| -> String {
        let r = args.get(key).and_then(Value::as_str).unwrap_or("");
        match t.as_ref().and_then(|t| t.refs.iter().find(|x| x.id == r.trim_start_matches("ref="))) {
            Some(x) if !x.name.is_empty() => format!("**{}**", quoted(&x.name, 60)),
            Some(x) => format!("the {} {}", x.role, x.id),
            None => r.to_string(),
        }
    };
    let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("");
    Some(match tool {
        "browser_navigate" => format!(
            "Open **{}**{}",
            quoted(s("url"), 120),
            if args.get("new_tab").and_then(Value::as_bool).unwrap_or(false) { " in a new tab" } else { "" }
        ),
        "browser_back" => format!("Go back{on}"),
        "browser_forward" => format!("Go forward{on}"),
        "browser_reload" => format!("Reload the page{on}"),
        "browser_snapshot" | "browser_text" | "browser_wait" => format!("Read the page{on}"),
        "browser_screenshot" => format!("Take a picture of the page{on}"),
        "browser_console" => format!("Read the console{on}"),
        "browser_network" => format!("Read the page's requests{on}"),
        "browser_tabs" => match s("action") {
            "new" if !s("url").is_empty() => format!("Open **{}** in a new tab", quoted(s("url"), 120)),
            "new" => "Open a new tab".into(),
            "close" => "Close a browser tab".into(),
            _ => "Look at this chat's browser tabs".into(),
        },
        "browser_click" => {
            let verb = if args.get("double").and_then(Value::as_bool).unwrap_or(false) {
                "Double-click"
            } else if s("button") == "right" {
                "Right-click"
            } else {
                "Click"
            };
            format!("{verb} {}{on}", name("ref"))
        }
        "browser_hover" => format!("Point at {}{on}", name("ref")),
        "browser_drag" => format!("Drag {} onto {}{on}", name("from"), name("to")),
        "browser_type" => format!(
            "Type “{}” into {}{on}{}",
            quoted(s("text"), 60),
            name("ref"),
            if args.get("submit").and_then(Value::as_bool).unwrap_or(false) { ", then press Enter" } else { "" }
        ),
        "browser_fill_form" => {
            let names: Vec<String> = args
                .get("fields")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|f| {
                    let r = f["ref"].as_str().unwrap_or("");
                    t.as_ref()
                        .and_then(|t| t.refs.iter().find(|x| x.id == r))
                        .map(|x| if x.name.is_empty() { x.id.clone() } else { quoted(&x.name, 40) })
                        .unwrap_or_else(|| r.to_string())
                })
                .collect();
            format!(
                "Fill in {}{on}",
                if names.is_empty() { "a form".into() } else { format!("**{}**", names.join(", ")) }
            )
        }
        "browser_select" => {
            let v: Vec<String> = args
                .get("values")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|v| quoted(v, 40))
                .collect();
            format!("Pick **{}** in {}{on}", v.join(", "), name("ref"))
        }
        "browser_press_key" => format!("Press **{}**{on}", quoted(s("key"), 30)),
        "browser_scroll" => format!("Scroll the page{on}"),
        "browser_dialog" => {
            let kind =
                t.as_ref().and_then(|t| t.pending.as_ref()).map(|d| d.kind.clone()).unwrap_or_else(|| "dialog".into());
            format!(
                "Answer the page's {kind} with **{}**{on}",
                if args.get("accept").and_then(Value::as_bool).unwrap_or(false) { "OK" } else { "Cancel" }
            )
        }
        "browser_upload" => {
            let files: Vec<String> = args
                .get("files")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|f| {
                    quoted(
                        std::path::Path::new(f)
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .as_deref()
                            .unwrap_or(f),
                        40,
                    )
                })
                .collect();
            let into = if s("ref").is_empty() { String::new() } else { format!(" into {}", name("ref")) };
            format!("Upload **{}**{into}{on}", files.join(", "))
        }
        "browser_downloads" => match s("action") {
            "save" => format!(
                "Copy the download **{}** into the project{}",
                quoted(s("name"), 60),
                if s("to").is_empty() { String::new() } else { format!(" as {}", quoted(s("to"), 80)) }
            ),
            _ => "Look at this chat's downloads".into(),
        },
        "browser_eval" => format!("Run JavaScript in the page{on}"),
        "browser_emulate" => match s("device") {
            "phone" => format!("Show the page{on} at a phone's size"),
            "tablet" => format!("Show the page{on} at a tablet's size"),
            _ => format!("Change how the page{on} is shown"),
        },
        _ => return None,
    })
}

/// A call in words as the panel's strip says it, while it runs in the tab: "Clicking Pay $24.00".
pub fn doing(words: &str) -> String {
    // The strip is short: what's typed stays on the card, the strip names the field.
    if let Some(after) = words.strip_prefix("Type “").and_then(|w| w.find("” into ").map(|i| &w[i + "” into ".len()..]))
    {
        return doing(&format!("Type into {after}"));
    }
    let plain = words.replace("**", "");
    let (plain, enter) = match plain.strip_suffix(", then press Enter") {
        Some(p) => (p.to_string(), " and pressing Enter"),
        None => (plain, ""),
    };
    let plain = match plain.rfind(" on ") {
        Some(i) if !plain[i + 4..].contains(' ') => plain[..i].to_string(),
        _ => plain,
    };
    let (verb, rest) = plain.split_once(' ').unwrap_or((&plain, ""));
    let ing = match verb {
        "Double-click" => "Double-clicking".to_string(),
        "Right-click" => "Right-clicking".to_string(),
        "Drag" => "Dragging".to_string(),
        "Run" => "Running".to_string(),
        "Go" => "Going".to_string(),
        v if v.ends_with('e') && v != "See" => format!("{}ing", &v[..v.len() - 1]),
        v => format!("{v}ing"),
    };
    if rest.is_empty() {
        format!("{ing}{enter}")
    } else {
        format!("{ing} {rest}{enter}")
    }
}

/// For the card that asks the person about a browser call: the call in words, and a small picture of the page
/// with the element it acts on outlined (see [`crate::browser::Browsers::preview`]).
pub fn describe(session: &str, tool: &str, args: &Value) -> (Option<String>, Option<Value>) {
    let text = describe_text(session, tool, args);
    if text.is_none()
        || tool == "browser_navigate"
        || (tool == "browser_tabs" && args.get("action").and_then(Value::as_str) == Some("new"))
    {
        return (text, None);
    }
    let b = global();
    let Some(t) = b.tab_of(session, args) else { return (text, None) };
    if t.blocked.is_some() || t.url == "about:blank" {
        return (text, None);
    }
    let r = ["ref", "from"]
        .iter()
        .find_map(|k| args.get(*k).and_then(Value::as_str))
        .or_else(|| args.get("fields").and_then(|f| f[0]["ref"].as_str()));
    (text, b.preview(&t.id, r))
}

/// Before the card that asks about a browser call: while the person has control of the tab, wait for them to
/// hand it back (or for `stop`), so the card doesn't ask about a page they're still using.
pub fn before_ask(session: &str, tool: &str, args: &Value, stop: &dyn Fn() -> bool) {
    if !tool.starts_with("browser_") {
        return;
    }
    let b = global();
    let start = Instant::now();
    while !stop() && start.elapsed() < crate::browser::CONTROL_WAIT && b.tab_of(session, args).is_some_and(|t| t.person)
    {
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// After the card: a declined call leaves no outline on the page.
pub fn after_ask(session: &str, tool: &str, args: &Value, allowed: bool) {
    if allowed || !tool.starts_with("browser_") {
        return;
    }
    let b = global();
    if let Some(t) = b.tab_of(session, args) {
        b.clear_mark(&t.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tool that runs until it's told to stop, then says whether it was.
    struct Hangs(Arc<AtomicBool>);

    impl Tool for Hangs {
        fn spec(&self) -> ToolSpec {
            ToolSpec { name: "browser_hangs".into(), description: String::new(), parameters: json!({}) }
        }
        fn call(&self, _args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
            while !ctx.cancel.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
            }
            self.0.store(true, Ordering::Relaxed);
            Ok("stopped".into())
        }
    }

    #[test]
    fn a_tool_that_hangs_times_out_and_is_told_to_stop() {
        let dir = tempfile::tempdir().unwrap();
        let config = leeway_core::config::Config::default();
        let ctx = ToolContext {
            workdir: dir.path(),
            session_dir: dir.path(),
            output_path: dir.path().join("out.txt"),
            config: &config,
            cancel: Arc::new(AtomicBool::new(false)),
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        let stopped = Arc::new(AtomicBool::new(false));
        let start = Instant::now();
        let r = within(Arc::new(Hangs(stopped.clone())), &json!({}), &ctx, Duration::from_millis(300));
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(r.unwrap_err().starts_with("browser_hangs didn't finish within"));
        let until = Instant::now() + Duration::from_secs(2);
        while !stopped.load(Ordering::Relaxed) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(stopped.load(Ordering::Relaxed));
    }

    #[test]
    fn stopping_the_turn_reaches_the_tool() {
        let dir = tempfile::tempdir().unwrap();
        let config = leeway_core::config::Config::default();
        let cancel = Arc::new(AtomicBool::new(true));
        let ctx = ToolContext {
            workdir: dir.path(),
            session_dir: dir.path(),
            output_path: dir.path().join("out.txt"),
            config: &config,
            cancel,
            env: Default::default(),
            budget: Default::default(),
            sandbox: None,
        };
        let stopped = Arc::new(AtomicBool::new(false));
        let r = within(Arc::new(Hangs(stopped.clone())), &json!({}), &ctx, Duration::from_secs(30));
        assert_eq!(r.as_deref(), Ok("stopped"));
        assert!(stopped.load(Ordering::Relaxed));
    }

    #[test]
    fn png_headers_give_the_size() {
        let mut png = vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
        png.extend(1280u32.to_be_bytes());
        png.extend(720u32.to_be_bytes());
        assert_eq!(png_size(&png), Some((1280, 720)));
        assert_eq!(png_size(b"nope"), None);
    }

    #[test]
    fn reading_tools_skip_the_check() {
        let by_name = |n: &str| tools().into_iter().find(|t| t.spec().name == n).unwrap();
        assert!(by_name("browser_snapshot").reads_only(&json!({})));
        assert!(by_name("browser_tabs").reads_only(&json!({"action": "list"})));
        assert!(!by_name("browser_tabs").reads_only(&json!({"action": "close"})));
        assert!(!by_name("browser_click").reads_only(&json!({"ref": "e1"})));
        assert!(!by_name("browser_navigate").reads_only(&json!({"url": "example.com"})));
        assert!(!by_name("browser_console").reads_only(&json!({"clear": true})));
        assert!(by_name("browser_downloads").reads_only(&json!({})));
        assert!(!by_name("browser_downloads").reads_only(&json!({"action": "save", "name": "a.pdf"})));
        assert!(!by_name("browser_upload").reads_only(&json!({"files": ["a.pdf"]})));
    }

    #[test]
    fn the_strip_says_what_is_going_on() {
        assert_eq!(doing("Click **Pay $24.00** on localhost:5173"), "Clicking Pay $24.00");
        assert_eq!(
            doing("Type “hi” into **Email** on shop.example, then press Enter"),
            "Typing into Email and pressing Enter"
        );
        assert_eq!(doing("Type “a on b” into **Email** on shop.example"), "Typing into Email");
        assert_eq!(doing("Drag **A** onto **B** on x.dev"), "Dragging A onto B");
        assert_eq!(doing("Run JavaScript in the page on x.dev"), "Running JavaScript in the page");
        assert_eq!(doing("Take a picture of the page"), "Taking a picture of the page");
        assert_eq!(doing("Scroll the page on x.dev"), "Scrolling the page");
    }

    #[test]
    fn calls_read_as_words_without_a_tab() {
        assert_eq!(
            describe_text("nobody", "browser_navigate", &json!({"url": "example.com"})).unwrap(),
            "Open **example.com**"
        );
        assert_eq!(describe_text("nobody", "browser_press_key", &json!({"key": "Enter"})).unwrap(), "Press **Enter**");
        assert_eq!(describe_text("nobody", "bash", &json!({})), None);
        assert_eq!(
            describe_text("nobody", "browser_upload", &json!({"files": ["docs/cv.pdf"]})).unwrap(),
            "Upload **cv.pdf**"
        );
        assert_eq!(
            describe_text(
                "nobody",
                "browser_downloads",
                &json!({"action": "save", "name": "a.pdf", "to": "docs/a.pdf"})
            )
            .unwrap(),
            "Copy the download **a.pdf** into the project as docs/a.pdf"
        );
    }

    #[test]
    fn every_tool_is_named_and_described() {
        let names: Vec<String> = tools().iter().map(|t| t.spec().name).collect();
        assert_eq!(names, NAMES);
        for t in tools() {
            let s = t.spec();
            assert!(!s.description.is_empty());
            assert_eq!(s.parameters["type"], "object");
        }
    }
}
