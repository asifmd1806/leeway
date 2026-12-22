//! Talking to a running browser: Chrome, Chromium, Edge and Brave over the Chrome DevTools Protocol ([`Cdp`]),
//! Firefox over WebDriver BiDi ([`Bidi`]). Each run of the `browser` command connects, does one thing and lets go; the
//! browser keeps running between runs.

use crate::cdp::Conn;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a page gets to load before the command reads it as it is.
pub const LOAD_WAIT: Duration = Duration::from_secs(20);
/// How long a script in the page may run. A page stuck on a dialog answers nothing until it's answered.
const EVAL_WAIT: Duration = Duration::from_secs(15);

/// A tab: its id, address and title.
#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub id: String,
    pub url: String,
    pub title: String,
}

/// What the command does with a browser, whichever protocol it speaks.
pub trait Drive: Send + Sync {
    fn tabs(&self) -> Result<Vec<Tab>, String>;
    /// Open a tab (at `url`, without waiting for it) and give its id.
    fn new_tab(&self, url: &str) -> Result<String, String>;
    fn close_tab(&self, tab: &str) -> Result<(), String>;
    /// Bring the tab to the front.
    fn activate(&self, tab: &str) -> Result<(), String>;
    /// Go to `url`, waiting up to [`LOAD_WAIT`] for it to load.
    fn navigate(&self, tab: &str, url: &str) -> Result<(), String>;
    /// Run a script in the page and give its value as JSON.
    fn eval(&self, tab: &str, expr: &str) -> Result<Value, String>;
    /// Press (`count` times) or, with `count` 0, only point at the place `x`, `y` of the view.
    fn mouse(&self, tab: &str, x: f64, y: f64, button: &str, count: u32) -> Result<(), String>;
    /// Press a key (a name [`crate::keys::key_def`] knows) with the modifiers held.
    fn key(&self, tab: &str, mods: &[String], key: &str) -> Result<(), String>;
    /// Type text where the focus is.
    fn insert(&self, tab: &str, text: &str) -> Result<(), String>;
    /// A PNG of what the tab shows, or of the page `size` (width, height) when given.
    fn screenshot(&self, tab: &str, size: Option<(f64, f64)>) -> Result<Vec<u8>, String>;
    /// Answer the alert, confirm or prompt the page waits on.
    fn dialog(&self, tab: &str, accept: bool, text: Option<&str>) -> Result<(), String>;
    /// Close the browser.
    fn quit(&self) -> Result<(), String>;
    /// Let go of the browser, which keeps running.
    fn end(&self) {}
}

/// What a connection does with the browser's events and its closing: nothing, since each run only calls.
type Quiet = (Box<dyn Fn(crate::cdp::Event) + Send>, Box<dyn FnOnce() + Send>);

fn quiet() -> Quiet {
    (Box::new(|_| {}), Box::new(|| {}))
}

// ---------------------------------------------------------------------------------------------------------------
// Chrome and the rest of its family

pub struct Cdp {
    conn: Conn,
    /// Each tab's CDP session, attached on first use.
    sessions: Mutex<HashMap<String, String>>,
}

impl Cdp {
    /// Connect to the browser at `ws://127.0.0.1:port{path}`.
    pub fn connect(port: u16, path: &str) -> Result<Cdp, String> {
        let (tx, rx) = crate::ws::connect("127.0.0.1", port, path).map_err(|e| e.to_string())?;
        let (on_event, on_close) = quiet();
        let conn = Conn::start(Box::new(tx), Box::new(rx), on_event, on_close);
        conn.call_timeout(None, "Browser.getVersion", json!({}), Duration::from_secs(5))?;
        Ok(Cdp { conn, sessions: Mutex::new(HashMap::new()) })
    }

    fn session(&self, tab: &str) -> Result<String, String> {
        if let Some(s) = self.sessions.lock().map_err(|e| e.to_string())?.get(tab) {
            return Ok(s.clone());
        }
        let r = self
            .conn
            .call(None, "Target.attachToTarget", json!({"targetId": tab, "flatten": true}))
            .map_err(|e| format!("couldn't reach tab {tab}: {e}"))?;
        let s = r["sessionId"].as_str().ok_or("the browser didn't attach to the tab")?.to_string();
        self.sessions.lock().map_err(|e| e.to_string())?.insert(tab.to_string(), s.clone());
        Ok(s)
    }

    fn call(&self, tab: &str, method: &str, params: Value) -> Result<Value, String> {
        let s = self.session(tab)?;
        self.conn.call(Some(&s), method, params)
    }

    fn post(&self, tab: &str, method: &str, params: Value) -> Result<(), String> {
        let s = self.session(tab)?;
        self.conn.post(Some(&s), method, params);
        Ok(())
    }
}

/// CDP's modifier bits for the keys held.
fn modifier_bits(mods: &[String]) -> i64 {
    mods.iter()
        .map(|m| match m.as_str() {
            "Alt" => 1,
            "Control" => 2,
            "Meta" => 4,
            "Shift" => 8,
            _ => 0,
        })
        .sum()
}

impl Drive for Cdp {
    fn tabs(&self) -> Result<Vec<Tab>, String> {
        let r = self.conn.call(None, "Target.getTargets", json!({}))?;
        Ok(r["targetInfos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["type"] == "page" && !t["url"].as_str().unwrap_or("").starts_with("devtools://"))
            .map(|t| Tab {
                id: t["targetId"].as_str().unwrap_or("").to_string(),
                url: t["url"].as_str().unwrap_or("").to_string(),
                title: t["title"].as_str().unwrap_or("").to_string(),
            })
            .collect())
    }

    fn new_tab(&self, url: &str) -> Result<String, String> {
        let r = self.conn.call(None, "Target.createTarget", json!({"url": url}))?;
        r["targetId"].as_str().map(str::to_string).ok_or_else(|| "the browser didn't open a tab".into())
    }

    fn close_tab(&self, tab: &str) -> Result<(), String> {
        self.conn.call(None, "Target.closeTarget", json!({"targetId": tab})).map(|_| ())
    }

    fn activate(&self, tab: &str) -> Result<(), String> {
        self.conn.call(None, "Target.activateTarget", json!({"targetId": tab})).map(|_| ())
    }

    fn navigate(&self, tab: &str, url: &str) -> Result<(), String> {
        let r = self.call(tab, "Page.navigate", json!({"url": url}))?;
        if let Some(e) = r["errorText"].as_str().filter(|e| !e.is_empty()) {
            return Err(format!("{url} didn't open: {e}"));
        }
        let until = Instant::now() + LOAD_WAIT;
        while Instant::now() < until {
            if self.eval(tab, "document.readyState").ok().as_ref().and_then(Value::as_str) == Some("complete") {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Ok(())
    }

    fn eval(&self, tab: &str, expr: &str) -> Result<Value, String> {
        let s = self.session(tab)?;
        let r = self.conn.call_timeout(
            Some(&s),
            "Runtime.evaluate",
            json!({"expression": expr, "returnByValue": true, "awaitPromise": true, "userGesture": true}),
            EVAL_WAIT,
        )?;
        if let Some(d) = r.get("exceptionDetails") {
            let msg = d["exception"]["description"].as_str().or(d["text"].as_str()).unwrap_or("the script failed");
            return Err(msg.lines().next().unwrap_or(msg).trim_start_matches("Error: ").to_string());
        }
        Ok(r["result"]["value"].clone())
    }

    fn mouse(&self, tab: &str, x: f64, y: f64, button: &str, count: u32) -> Result<(), String> {
        self.call(tab, "Input.dispatchMouseEvent", json!({"type": "mouseMoved", "x": x, "y": y}))?;
        for n in 1..=count {
            let e = json!({"x": x, "y": y, "button": button, "clickCount": n});
            let mut down = e.clone();
            down["type"] = json!("mousePressed");
            self.call(tab, "Input.dispatchMouseEvent", down)?;
            // Released without waiting: a press that opens a dialog gets no answer until the dialog goes.
            let mut up = e;
            up["type"] = json!("mouseReleased");
            self.post(tab, "Input.dispatchMouseEvent", up)?;
        }
        Ok(())
    }

    fn key(&self, tab: &str, mods: &[String], key: &str) -> Result<(), String> {
        let def = |k: &str| crate::keys::key_def(k).ok_or_else(|| format!("Unknown key {k:?}."));
        let bits = modifier_bits(mods);
        for m in mods {
            let (k, code, vk, _) = def(m)?;
            self.post(
                tab,
                "Input.dispatchKeyEvent",
                json!({"type": "rawKeyDown", "key": k, "code": code, "windowsVirtualKeyCode": vk, "modifiers": bits}),
            )?;
        }
        let (k, code, vk, text) = def(key)?;
        let typed = !text.is_empty() && bits & !8 == 0;
        let mut down = json!({"type": if typed { "keyDown" } else { "rawKeyDown" }, "key": k, "code": code, "windowsVirtualKeyCode": vk, "modifiers": bits});
        if typed {
            down["text"] = json!(text);
        }
        self.post(tab, "Input.dispatchKeyEvent", down)?;
        self.post(
            tab,
            "Input.dispatchKeyEvent",
            json!({"type": "keyUp", "key": k, "code": code, "windowsVirtualKeyCode": vk, "modifiers": bits}),
        )?;
        for m in mods.iter().rev() {
            let (k, code, vk, _) = def(m)?;
            self.post(
                tab,
                "Input.dispatchKeyEvent",
                json!({"type": "keyUp", "key": k, "code": code, "windowsVirtualKeyCode": vk, "modifiers": 0}),
            )?;
        }
        Ok(())
    }

    fn insert(&self, tab: &str, text: &str) -> Result<(), String> {
        self.call(tab, "Input.insertText", json!({"text": text})).map(|_| ())
    }

    fn screenshot(&self, tab: &str, size: Option<(f64, f64)>) -> Result<Vec<u8>, String> {
        let mut p = json!({"format": "png"});
        if let Some((w, h)) = size {
            p["captureBeyondViewport"] = json!(true);
            p["clip"] = json!({"x": 0, "y": 0, "width": w, "height": h.min(16_000.0), "scale": 1});
        }
        let s = self.session(tab)?;
        let r = self.conn.call_timeout(Some(&s), "Page.captureScreenshot", p, Duration::from_secs(20))?;
        decode(&r["data"])
    }

    fn dialog(&self, tab: &str, accept: bool, text: Option<&str>) -> Result<(), String> {
        let mut p = json!({"accept": accept});
        if let Some(t) = text {
            p["promptText"] = json!(t);
        }
        self.call(tab, "Page.handleJavaScriptDialog", p).map(|_| ())
    }

    fn quit(&self) -> Result<(), String> {
        self.conn.call_timeout(None, "Browser.close", json!({}), Duration::from_secs(5)).map(|_| ())
    }
}

fn decode(data: &Value) -> Result<Vec<u8>, String> {
    use base64::Engine as _;
    let b64 = data.as_str().ok_or("the browser sent no picture")?;
    base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| format!("the picture didn't decode: {e}"))
}

// ---------------------------------------------------------------------------------------------------------------
// Firefox

pub struct Bidi {
    conn: Conn,
}

impl Bidi {
    /// Connect to Firefox at `ws://127.0.0.1:port/session` and start a session, which ends with [`Drive::end`] or
    /// when the connection closes.
    pub fn connect(port: u16) -> Result<Bidi, String> {
        let (tx, rx) = crate::ws::connect("127.0.0.1", port, "/session").map_err(|e| e.to_string())?;
        let (on_event, on_close) = quiet();
        let conn = Conn::start(Box::new(tx), Box::new(rx), on_event, on_close);
        conn.call_timeout(
            None,
            "session.new",
            json!({"capabilities": {"alwaysMatch": {"unhandledPromptBehavior": {"default": "ignore"}}}}),
            Duration::from_secs(5),
        )
        .map_err(|e| format!("Firefox didn't start a session: {e}"))?;
        Ok(Bidi { conn })
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        self.conn.call(None, method, params)
    }

    fn actions(&self, tab: &str, actions: Value) -> Result<(), String> {
        self.call("input.performActions", json!({"context": tab, "actions": actions})).map(|_| ())
    }
}

impl Drive for Bidi {
    fn tabs(&self) -> Result<Vec<Tab>, String> {
        let r = self.call("browsingContext.getTree", json!({"maxDepth": 0}))?;
        Ok(r["contexts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                let id = c["context"].as_str().unwrap_or("").to_string();
                let title = self.eval(&id, "document.title").ok().and_then(|v| v.as_str().map(str::to_string));
                Tab { url: c["url"].as_str().unwrap_or("").to_string(), title: title.unwrap_or_default(), id }
            })
            .collect())
    }

    fn new_tab(&self, url: &str) -> Result<String, String> {
        let r = self.call("browsingContext.create", json!({"type": "tab"}))?;
        let id = r["context"].as_str().ok_or("Firefox didn't open a tab")?.to_string();
        if url != "about:blank" {
            self.call("browsingContext.navigate", json!({"context": id, "url": url, "wait": "none"}))?;
        }
        Ok(id)
    }

    fn close_tab(&self, tab: &str) -> Result<(), String> {
        self.call("browsingContext.close", json!({"context": tab})).map(|_| ())
    }

    fn activate(&self, tab: &str) -> Result<(), String> {
        self.call("browsingContext.activate", json!({"context": tab})).map(|_| ())
    }

    fn navigate(&self, tab: &str, url: &str) -> Result<(), String> {
        let p = json!({"context": tab, "url": url, "wait": "complete"});
        match self.conn.call_timeout(None, "browsingContext.navigate", p, LOAD_WAIT) {
            Ok(_) => Ok(()),
            // Still loading: the page is read as it is.
            Err(e) if e.contains("didn't answer") => Ok(()),
            Err(e) => Err(format!("{url} didn't open: {e}")),
        }
    }

    fn eval(&self, tab: &str, expr: &str) -> Result<Value, String> {
        let r = self.conn.call_timeout(
            None,
            "script.evaluate",
            json!({"expression": expr, "target": {"context": tab}, "awaitPromise": true, "resultOwnership": "none", "userActivation": true}),
            EVAL_WAIT,
        )?;
        if r["type"] == "exception" {
            let d = &r["exceptionDetails"];
            let msg = d["text"].as_str().unwrap_or("the script failed");
            return Err(msg.trim_start_matches("Error: ").to_string());
        }
        Ok(plain(&r["result"]))
    }

    fn mouse(&self, tab: &str, x: f64, y: f64, button: &str, count: u32) -> Result<(), String> {
        let b = match button {
            "right" => 2,
            "middle" => 1,
            _ => 0,
        };
        let mut acts =
            vec![json!({"type": "pointerMove", "x": x.round() as i64, "y": y.round() as i64, "origin": "viewport"})];
        for _ in 0..count {
            acts.push(json!({"type": "pointerDown", "button": b}));
            acts.push(json!({"type": "pointerUp", "button": b}));
        }
        self.actions(
            tab,
            json!([{"type": "pointer", "id": "mouse", "parameters": {"pointerType": "mouse"}, "actions": acts}]),
        )
    }

    fn key(&self, tab: &str, mods: &[String], key: &str) -> Result<(), String> {
        let value = |k: &str| {
            let name = crate::keys::key_def(k).map(|d| d.0).unwrap_or_else(|| k.to_string());
            crate::keys::key_value(&name).ok_or_else(|| format!("Unknown key {k:?}."))
        };
        let mut acts = vec![];
        for m in mods {
            acts.push(json!({"type": "keyDown", "value": value(m)?}));
        }
        let v = value(key)?;
        acts.push(json!({"type": "keyDown", "value": v}));
        acts.push(json!({"type": "keyUp", "value": v}));
        for m in mods.iter().rev() {
            acts.push(json!({"type": "keyUp", "value": value(m)?}));
        }
        self.actions(tab, json!([{"type": "key", "id": "keyboard", "actions": acts}]))
    }

    fn insert(&self, tab: &str, text: &str) -> Result<(), String> {
        let acts: Vec<Value> = text
            .chars()
            .flat_map(|c| {
                [json!({"type": "keyDown", "value": c.to_string()}), json!({"type": "keyUp", "value": c.to_string()})]
            })
            .collect();
        self.actions(tab, json!([{"type": "key", "id": "keyboard", "actions": acts}]))
    }

    fn screenshot(&self, tab: &str, size: Option<(f64, f64)>) -> Result<Vec<u8>, String> {
        let origin = if size.is_some() { "document" } else { "viewport" };
        let r = self.conn.call_timeout(
            None,
            "browsingContext.captureScreenshot",
            json!({"context": tab, "origin": origin}),
            Duration::from_secs(20),
        )?;
        decode(&r["data"])
    }

    fn dialog(&self, tab: &str, accept: bool, text: Option<&str>) -> Result<(), String> {
        let mut p = json!({"context": tab, "accept": accept});
        if let Some(t) = text {
            p["userText"] = json!(t);
        }
        self.call("browsingContext.handleUserPrompt", p).map(|_| ())
    }

    fn quit(&self) -> Result<(), String> {
        self.conn.call_timeout(None, "browser.close", json!({}), Duration::from_secs(5)).map(|_| ())
    }

    fn end(&self) {
        let _ = self.conn.call_timeout(None, "session.end", json!({}), Duration::from_secs(2));
    }
}

/// A value from the page (BiDi's remote value) as plain JSON, as CDP's `returnByValue` gives it: elements, functions
/// and the like as empty objects.
pub fn plain(v: &Value) -> Value {
    match v["type"].as_str().unwrap_or("") {
        "undefined" | "null" => Value::Null,
        "string" | "boolean" | "bigint" | "date" => v["value"].clone(),
        "number" => match &v["value"] {
            Value::Number(n) => Value::Number(n.clone()),
            // NaN, Infinity and -0 come as words.
            Value::String(s) if s == "-0" => json!(0),
            _ => Value::Null,
        },
        "regexp" => json!(format!(
            "/{}/{}",
            v["value"]["pattern"].as_str().unwrap_or(""),
            v["value"]["flags"].as_str().unwrap_or("")
        )),
        "array" | "set" | "nodelist" | "htmlcollection" => {
            Value::Array(v["value"].as_array().into_iter().flatten().map(plain).collect())
        }
        "object" | "map" => {
            let mut out = Map::new();
            for pair in v["value"].as_array().into_iter().flatten() {
                let key = match &pair[0] {
                    Value::String(s) => s.clone(),
                    k => plain(k).as_str().map(str::to_string).unwrap_or_else(|| plain(k).to_string()),
                };
                out.insert(key, plain(&pair[1]));
            }
            Value::Object(out)
        }
        _ => json!({}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_values_come_back_plain() {
        let v = json!({"type": "object", "value": [
            ["a", {"type": "number", "value": 1}],
            ["b", {"type": "array", "value": [{"type": "string", "value": "x"}, {"type": "null"}, {"type": "number", "value": "NaN"}]}],
            ["c", {"type": "node", "sharedId": "s1"}],
            ["d", {"type": "boolean", "value": true}],
        ]});
        assert_eq!(plain(&v), json!({"a": 1, "b": ["x", null, null], "c": {}, "d": true}));
        assert_eq!(plain(&json!({"type": "undefined"})), Value::Null);
    }

    #[test]
    fn modifiers_become_cdp_bits() {
        assert_eq!(modifier_bits(&["Control".into(), "Shift".into()]), 10);
        assert_eq!(modifier_bits(&[]), 0);
    }
}
