//! The agent's browser tools. They work in the same tabs the person sees in the side panel, one chat's tabs at a
//! time, and every page they read comes back marked as the website's words, not the person's.

use crate::browser::{global, Owner, LOAD_WAIT};
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The tools for an agent session.
pub fn tools() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(Navigate),
        Arc::new(History("browser_back")),
        Arc::new(History("browser_forward")),
        Arc::new(History("browser_reload")),
        Arc::new(Snapshot),
        Arc::new(Text),
        Arc::new(Wait),
        Arc::new(Tabs),
    ]
}

/// Names of the tools, for prompts and settings.
pub const NAMES: &[&str] = &["browser_navigate", "browser_back", "browser_forward", "browser_reload", "browser_snapshot", "browser_text", "browser_wait", "browser_tabs"];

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
    b.current(&owner.session).ok_or_else(|| "No browser tab is open in this chat; open a page with browser_navigate first.".into())
}

fn tab_param() -> Value {
    json!({"type": "string", "description": "A tab id from browser_tabs. Leave out for the tab in use."})
}

/// After moving to a page: wait for it, then hand back what it shows.
fn after_load(tab: &str, ctx: &ToolContext<'_>) -> Result<String, String> {
    let b = global();
    b.wait_loaded(tab, LOAD_WAIT, &ctx.cancel);
    let t = b.tab(tab).ok_or("The tab closed.")?;
    let head = if t.loading { format!("Tab {}: {} is still loading; this is what it shows so far.\n", t.id, t.url) } else { format!("Tab {}: {}\n", t.id, t.url) };
    Ok(format!("{head}{}", b.snapshot(tab).map_err(|e| e.to_string())?))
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
        let url = args.get("url").and_then(Value::as_str).map(str::trim).filter(|u| !u.is_empty()).ok_or("browser_navigate needs a url")?;
        let owner = owner(ctx)?;
        let b = global();
        let new_tab = args.get("new_tab").and_then(Value::as_bool).unwrap_or(false);
        let tab = match tab_for(args, &owner) {
            Ok(t) if !new_tab => t,
            _ => b.open(&owner, None).map_err(|e| e.to_string())?.id,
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
        ToolSpec { name: self.0.into(), description: format!("{what}, and read the page it shows."), parameters: json!({"type": "object", "properties": {"tab": tab_param()}}) }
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
        let secs = args.get("seconds").and_then(Value::as_f64).unwrap_or(if appear.is_some() || gone.is_some() { 10.0 } else { 2.0 }).clamp(0.0, 30.0);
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
                let t = b.open(&owner, None).map_err(|e| e.to_string())?;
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
                        format!("{id}{mark}: {} — {}", t["title"].as_str().unwrap_or(""), t["url"].as_str().unwrap_or(""))
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
