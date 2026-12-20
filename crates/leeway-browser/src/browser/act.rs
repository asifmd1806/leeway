//! What the agent does in a page: press, point, drag, type, pick from a list, press keys, scroll, answer a dialog,
//! run a script, take the size of a phone, take a picture. Presses and keys go to the page as real input at the
//! element's place on the page (found from its ref), the way a person's would, so the page can't tell them apart.
//!
//! Also here: who has the tab. While the agent works in a tab the panel says so; a press or a key from the person
//! (or Take control) hands the tab to them, and the agent's next action waits until they hand it back.

use super::{global, Browsers, Dialog, Tab};
use crate::cdp::Conn;
use crate::snapshot::Ref;
use anyhow::{anyhow, bail, Result};
use base64::Engine;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Where an element is on the page, in CSS pixels from the top left of what the page shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// The box around a quad (four corners, x then y).
    fn around(q: &[f64]) -> Option<Rect> {
        if q.len() < 8 {
            return None;
        }
        let xs = [q[0], q[2], q[4], q[6]];
        let ys = [q[1], q[3], q[5], q[7]];
        let (x0, x1) = (xs.iter().cloned().fold(f64::MAX, f64::min), xs.iter().cloned().fold(f64::MIN, f64::max));
        let (y0, y1) = (ys.iter().cloned().fold(f64::MAX, f64::min), ys.iter().cloned().fold(f64::MIN, f64::max));
        Some(Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
    }
}

/// A size the agent gave a page in place of the panel's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emulation {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub mobile: bool,
}

impl Emulation {
    pub fn phone() -> Emulation {
        Emulation { width: 390, height: 844, scale: 3.0, mobile: true }
    }

    pub fn tablet() -> Emulation {
        Emulation { width: 820, height: 1180, scale: 2.0, mobile: true }
    }
}

/// Selects what a field holds, so typing replaces it.
const SELECT_ALL: &str = "function () {
  if (typeof this.select === 'function' && this.type !== 'checkbox' && this.type !== 'radio') { this.select(); return; }
  const r = document.createRange(); r.selectNodeContents(this);
  const s = window.getSelection(); s.removeAllRanges(); s.addRange(r);
}";

/// Picks options in a `<select>` by value or by the words shown.
const PICK: &str = "function (values) {
  if (this.tagName !== 'SELECT') return { error: 'not a list' };
  const want = values.map((v) => String(v).trim().toLowerCase());
  const picked = [];
  for (const o of this.options) {
    const hit = want.includes(o.value.toLowerCase()) || want.includes(o.label.trim().toLowerCase());
    if (this.multiple) o.selected = hit;
    else if (hit && !picked.length) o.selected = true;
    if (hit && (this.multiple || !picked.length)) picked.push(o.label.trim());
  }
  if (!picked.length) return { error: 'none of those is an option; it has: ' + [...this.options].map((o) => o.label.trim()).join(', ') };
  this.dispatchEvent(new Event('input', { bubbles: true }));
  this.dispatchEvent(new Event('change', { bubbles: true }));
  return { picked };
}";

/// Whether a box or a switch is on.
const IS_ON: &str = "function () {
  if ('checked' in this && (this.type === 'checkbox' || this.type === 'radio')) return this.checked;
  return this.getAttribute('aria-checked') === 'true' || this.getAttribute('aria-pressed') === 'true';
}";

/// How long the agent waits for the person to hand a tab back before giving up on the action.
pub const CONTROL_WAIT: Duration = Duration::from_secs(15 * 60);
/// How long after the agent's last action the panel still says it's using the tab (it acts in quick runs).
const BUSY_LINGER: Duration = Duration::from_millis(2500);

/// While held, the panel says the agent is using the tab; dropping it says so a moment later, if no other action
/// started meanwhile.
pub struct Busy {
    tab: String,
    gen: u64,
}

impl Drop for Busy {
    fn drop(&mut self) {
        let (tab, gen) = (std::mem::take(&mut self.tab), self.gen);
        let _ = std::thread::Builder::new().name("leeway-browser-busy".into()).spawn(move || {
            std::thread::sleep(BUSY_LINGER);
            let b = global();
            let still = b.lock().busy_gen.get(&tab) == Some(&gen);
            if still {
                b.update(&tab, |t| {
                    t.busy = None;
                    t.mark = None;
                });
            }
        });
    }
}

fn err(e: String) -> anyhow::Error {
    anyhow!(e)
}

impl Browsers {
    // ---- who has the tab ---------------------------------------------------------------------------------------

    /// Say in the panel that the agent is `what`-ing in the tab, until the guard drops.
    pub fn busy(&self, tab: &str, what: &str) -> Busy {
        let gen = {
            let mut st = self.lock();
            let g = st.busy_gen.entry(tab.to_string()).or_insert(0);
            *g += 1;
            *g
        };
        let what = what.to_string();
        self.update(tab, |t| t.busy = Some(what));
        Busy { tab: tab.to_string(), gen }
    }

    /// The person takes control of the tab (true) or hands it back (false).
    pub fn set_control(&self, tab: &str, person: bool) -> Result<()> {
        if self.tab(tab).is_none() {
            bail!("That browser tab is closed.");
        }
        self.update(tab, |t| t.person = person);
        Ok(())
    }

    /// Wait while the person has the tab. Gives up when the turn stops or after [`CONTROL_WAIT`].
    pub fn wait_control(&self, tab: &str, cancel: &AtomicBool) -> Result<()> {
        let start = Instant::now();
        let mut st = self.lock();
        loop {
            match st.tabs.get(tab) {
                Some(t) if t.person => {}
                Some(_) => return Ok(()),
                None => bail!("The tab closed."),
            }
            if cancel.load(Ordering::Relaxed) {
                bail!("Stopped while the person had control of the tab.");
            }
            if start.elapsed() > CONTROL_WAIT {
                bail!("The person still has control of this tab. Ask them to press Hand back when they're done.");
            }
            st = self
                .changed
                .wait_timeout(st, Duration::from_millis(200))
                .map(|(g, _)| g)
                .unwrap_or_else(|e| e.into_inner().0);
        }
    }

    // ---- finding things --------------------------------------------------------------------------------------

    /// The ref from the tab's last snapshot.
    pub fn find_ref(&self, tab: &str, r: &str) -> Result<Ref> {
        let t = self.tab(tab).ok_or_else(|| anyhow!("That browser tab is closed."))?;
        let r = r.trim().trim_start_matches("ref=");
        t.refs.iter().find(|x| x.id == r).cloned().ok_or_else(|| {
            anyhow!("The page has no {r} now; read it again with browser_snapshot and use the refs it gives.")
        })
    }

    /// A dialog the page waits on stops other actions until it's answered.
    pub fn ensure_no_dialog(&self, tab: &str) -> Result<()> {
        if let Some(d) = self.tab(tab).and_then(|t| t.pending) {
            bail!("The page is waiting on a {}: \"{}\". Answer it with browser_dialog first.", d.kind, d.message);
        }
        Ok(())
    }

    fn object_of(&self, conn: &Conn, cdp: &str, backend: i64) -> Result<String> {
        let r = conn
            .call(Some(cdp), "DOM.resolveNode", json!({"backendNodeId": backend}))
            .map_err(|_| anyhow!("That element is gone from the page; read it again with browser_snapshot."))?;
        r["object"]["objectId"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| anyhow!("That element is gone from the page."))
    }

    /// Run `function` with the element as `this` and `args`, and return its value.
    fn on_element(&self, conn: &Conn, cdp: &str, backend: i64, function: &str, args: Vec<Value>) -> Result<Value> {
        let object = self.object_of(conn, cdp, backend)?;
        let args: Vec<Value> = args.into_iter().map(|v| json!({"value": v})).collect();
        let r = conn
            .call(Some(cdp), "Runtime.callFunctionOn", json!({"objectId": object, "functionDeclaration": function, "arguments": args, "returnByValue": true, "awaitPromise": true}))
            .map_err(err)?;
        if let Some(ex) = r.get("exceptionDetails") {
            let msg = ex["exception"]["description"].as_str().or(ex["text"].as_str()).unwrap_or("the script failed");
            bail!("{}", msg.lines().next().unwrap_or(msg));
        }
        Ok(r["result"]["value"].clone())
    }

    /// Scroll the ref into view and say where it is; the panel outlines it while the agent works.
    pub fn locate(&self, tab: &str, r: &str) -> Result<(Ref, Rect)> {
        self.find(tab, r, true)
    }

    fn find(&self, tab: &str, r: &str, mark: bool) -> Result<(Ref, Rect)> {
        let rf = self.find_ref(tab, r)?;
        let (conn, cdp) = self.conn_of(tab)?;
        let _ = conn.call(Some(&cdp), "DOM.scrollIntoViewIfNeeded", json!({"backendNodeId": rf.backend_node}));
        let quads = conn.call(Some(&cdp), "DOM.getContentQuads", json!({"backendNodeId": rf.backend_node})).ok();
        let rect = quads
            .as_ref()
            .and_then(|q| q["quads"].as_array().cloned())
            .into_iter()
            .flatten()
            .filter_map(|q| Rect::around(&q.as_array()?.iter().filter_map(Value::as_f64).collect::<Vec<_>>()))
            .find(|r| r.w >= 1.0 && r.h >= 1.0)
            .ok_or_else(|| {
                anyhow!("{} ({} \"{}\") isn't shown on the page, so it can't be reached.", rf.id, rf.role, rf.name)
            })?;
        if !mark {
            return Ok((rf, rect));
        }
        // Outlined in the panel while the agent works on it.
        let label = if rf.name.is_empty() { rf.role.clone() } else { rf.name.chars().take(40).collect() };
        self.update(tab, |t| t.mark = Some((rect, label)));
        Ok((rf, rect))
    }

    /// The part of the page shown now: where it starts on the page, and its size.
    fn viewport(&self, conn: &Conn, cdp: &str) -> Result<Rect> {
        let m = conn.call(Some(cdp), "Page.getLayoutMetrics", json!({})).map_err(err)?;
        let v = &m["cssVisualViewport"];
        Ok(Rect {
            x: v["pageX"].as_f64().unwrap_or(0.0),
            y: v["pageY"].as_f64().unwrap_or(0.0),
            w: v["clientWidth"].as_f64().unwrap_or(0.0),
            h: v["clientHeight"].as_f64().unwrap_or(0.0),
        })
    }

    // ---- the pointer -----------------------------------------------------------------------------------------

    /// Pass input to the page. A click or key that opens a confirm or prompt gets no answer from Chrome until the
    /// dialog closes, so stop waiting once the tab shows one.
    fn send_input(&self, tab: &str, conn: &Conn, cdp: &str, method: &str, params: Value) -> Result<()> {
        let open = || self.tab(tab).is_some_and(|t| t.pending.is_some());
        conn.call_unless(Some(cdp), method, params, &open).map_err(err)?;
        Ok(())
    }

    fn mouse(
        &self,
        tab: &str,
        kind: &str,
        (x, y): (f64, f64),
        button: &str,
        clicks: u32,
        modifiers: i64,
    ) -> Result<()> {
        let buttons = match (kind, button) {
            ("mousePressed", "left") => 1,
            ("mousePressed", "right") => 2,
            ("mousePressed", "middle") => 4,
            _ => 0,
        };
        let (conn, cdp) = self.conn_of(tab)?;
        self.send_input(tab, &conn, &cdp, "Input.dispatchMouseEvent", json!({"type": kind, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": clicks, "modifiers": modifiers}))
    }

    /// Press a ref: `clicks` 2 for a double click.
    pub fn click(&self, tab: &str, r: &str, button: &str, clicks: u32, modifiers: i64) -> Result<Ref> {
        let (rf, rect) = self.locate(tab, r)?;
        let at = rect.center();
        self.mouse(tab, "mouseMoved", at, "none", 0, modifiers)?;
        for n in 1..=clicks.clamp(1, 2) {
            self.mouse(tab, "mousePressed", at, button, n, modifiers)?;
            self.mouse(tab, "mouseReleased", at, button, n, modifiers)?;
        }
        Ok(rf)
    }

    pub fn hover(&self, tab: &str, r: &str) -> Result<Ref> {
        let (rf, rect) = self.locate(tab, r)?;
        self.mouse(tab, "mouseMoved", rect.center(), "none", 0, 0)?;
        Ok(rf)
    }

    /// Press on one ref, move to another in steps, let go there.
    pub fn drag(&self, tab: &str, from: &str, to: &str) -> Result<(Ref, Ref)> {
        let (a, ra) = self.locate(tab, from)?;
        let (conn, cdp) = self.conn_of(tab)?;
        let start = ra.center();
        self.mouse(tab, "mouseMoved", start, "none", 0, 0)?;
        self.mouse(tab, "mousePressed", start, "left", 1, 0)?;
        let (b, rb) = self.locate(tab, to)?;
        let end = rb.center();
        for i in 1..=8 {
            let f = i as f64 / 8.0;
            let p = (start.0 + (end.0 - start.0) * f, start.1 + (end.1 - start.1) * f);
            self.send_input(
                tab,
                &conn,
                &cdp,
                "Input.dispatchMouseEvent",
                json!({"type": "mouseMoved", "x": p.0, "y": p.1, "button": "left", "buttons": 1}),
            )?;
            std::thread::sleep(Duration::from_millis(16));
        }
        self.mouse(tab, "mouseReleased", end, "left", 1, 0)?;
        Ok((a, b))
    }

    /// Scroll the page (by pixels) at the middle of what it shows, or bring a ref into view. Says where the page is.
    pub fn scroll(&self, tab: &str, r: Option<&str>, dx: f64, dy: f64) -> Result<String> {
        if let Some(r) = r {
            let (rf, _) = self.locate(tab, r)?;
            return Ok(format!("Scrolled {} ({} \"{}\") into view.", rf.id, rf.role, rf.name));
        }
        let (conn, cdp) = self.conn_of(tab)?;
        let v = self.viewport(&conn, &cdp)?;
        let at = (v.w / 2.0, v.h / 2.0);
        conn.call(
            Some(&cdp),
            "Input.dispatchMouseEvent",
            json!({"type": "mouseWheel", "x": at.0, "y": at.1, "deltaX": dx, "deltaY": dy}),
        )
        .map_err(err)?;
        std::thread::sleep(Duration::from_millis(250));
        let where_ = self
            .eval(tab, "[Math.round(scrollY), Math.max(0, document.documentElement.scrollHeight - innerHeight)]")
            .unwrap_or(Value::Null);
        Ok(match (where_[0].as_i64(), where_[1].as_i64()) {
            (Some(y), Some(max)) if max > 0 => {
                format!("Scrolled; the page is {}% of the way down.", (y * 100 / max).clamp(0, 100))
            }
            _ => "Scrolled.".into(),
        })
    }

    // ---- keys and typing -------------------------------------------------------------------------------------

    /// Put text in a field: replace what it holds (or type it key by key with `slowly`), and press Enter after
    /// with `submit`.
    pub fn type_into(&self, tab: &str, r: &str, text: &str, slowly: bool, submit: bool) -> Result<Ref> {
        let (rf, rect) = self.locate(tab, r)?;
        let (conn, cdp) = self.conn_of(tab)?;
        if conn.call(Some(&cdp), "DOM.focus", json!({"backendNodeId": rf.backend_node})).is_err() {
            // Not focusable by itself (a box around an editor): press it instead.
            let at = rect.center();
            self.mouse(tab, "mousePressed", at, "left", 1, 0)?;
            self.mouse(tab, "mouseReleased", at, "left", 1, 0)?;
        }
        if !slowly {
            let _ = self.on_element(&conn, &cdp, rf.backend_node, SELECT_ALL, vec![]);
            if text.is_empty() {
                self.key(tab, &conn, &cdp, "Backspace", 0)?;
            } else {
                conn.call(Some(&cdp), "Input.insertText", json!({"text": text})).map_err(err)?;
            }
        } else {
            let total = text.chars().count();
            for (i, c) in text.chars().enumerate() {
                // The person took the tab: stop here rather than type over what they do.
                if self.tab(tab).is_some_and(|t| t.person) {
                    bail!(
                        "The person took control of the tab after {i} of {total} characters; nothing more was typed."
                    );
                }
                if c == '\n' {
                    self.key(tab, &conn, &cdp, "Enter", 0)?;
                } else {
                    self.key(tab, &conn, &cdp, &c.to_string(), 0)?;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        if submit {
            self.key(tab, &conn, &cdp, "Enter", 0)?;
        }
        Ok(rf)
    }

    /// Tick or untick a box, a radio button or a switch. Says whether it had to change.
    pub fn set_checked(&self, tab: &str, r: &str, on: bool) -> Result<(Ref, bool)> {
        let rf = self.find_ref(tab, r)?;
        let (conn, cdp) = self.conn_of(tab)?;
        let now = self.on_element(&conn, &cdp, rf.backend_node, IS_ON, vec![])?.as_bool().unwrap_or(false);
        if now == on {
            return Ok((rf, false));
        }
        self.click(tab, r, "left", 1, 0)?;
        Ok((rf, true))
    }

    /// Pick options in a list (`<select>`) by value or by the words shown; returns the ones picked.
    pub fn pick(&self, tab: &str, r: &str, values: &[String]) -> Result<(Ref, Vec<String>)> {
        let (rf, _) = self.locate(tab, r)?;
        let (conn, cdp) = self.conn_of(tab)?;
        let v = self.on_element(&conn, &cdp, rf.backend_node, PICK, vec![json!(values)])?;
        if let Some(e) = v["error"].as_str() {
            if e == "not a list" {
                bail!("{} isn't a list to pick from; press it with browser_click, then press the option.", rf.id);
            }
            bail!("{}: {e}", rf.id);
        }
        let picked =
            v["picked"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        Ok((rf, picked))
    }

    /// Press a key, or a combination like `Control+a` or `Shift+Tab`.
    pub fn press(&self, tab: &str, combo: &str) -> Result<()> {
        let (conn, cdp) = self.conn_of(tab)?;
        let (mods, key) = parse_combo(combo)?;
        let mut held = 0;
        for m in &mods {
            held |= modifier_bit(m);
            let (k, code, vk, _) = key_def(m).unwrap_or_default();
            self.send_input(
                tab,
                &conn,
                &cdp,
                "Input.dispatchKeyEvent",
                json!({"type": "rawKeyDown", "key": k, "code": code, "windowsVirtualKeyCode": vk, "modifiers": held}),
            )?;
        }
        self.key(tab, &conn, &cdp, &key, held)?;
        for m in mods.iter().rev() {
            held &= !modifier_bit(m);
            let (k, code, vk, _) = key_def(m).unwrap_or_default();
            self.send_input(
                tab,
                &conn,
                &cdp,
                "Input.dispatchKeyEvent",
                json!({"type": "keyUp", "key": k, "code": code, "windowsVirtualKeyCode": vk, "modifiers": held}),
            )?;
        }
        Ok(())
    }

    /// One key down and up, with `modifiers` held.
    fn key(&self, tab: &str, conn: &Conn, cdp: &str, name: &str, modifiers: i64) -> Result<()> {
        let (mut key, code, vk, mut text) = key_def(name).ok_or_else(|| {
            anyhow!("Unknown key {name:?}. Use names like Enter, Tab, Escape, ArrowDown, or one character.")
        })?;
        if modifiers & 8 != 0 && key.chars().count() == 1 {
            key = key.to_uppercase();
            if !text.is_empty() {
                text = text.to_uppercase();
            }
        }
        let shortcut = modifiers & (2 | 4) != 0;
        let mut down = json!({"type": if text.is_empty() || shortcut { "rawKeyDown" } else { "keyDown" }, "key": key, "code": code, "windowsVirtualKeyCode": vk, "nativeVirtualKeyCode": vk, "modifiers": modifiers});
        if !text.is_empty() && !shortcut {
            down["text"] = json!(text);
            down["unmodifiedText"] = json!(text);
        }
        if shortcut {
            let command = match key.to_lowercase().as_str() {
                "a" => Some("selectAll"),
                "c" => Some("copy"),
                "x" => Some("cut"),
                "v" => Some("paste"),
                "z" => Some("undo"),
                "y" => Some("redo"),
                _ => None,
            };
            if let Some(c) = command {
                down["commands"] = json!([c]);
            }
        }
        self.send_input(tab, conn, cdp, "Input.dispatchKeyEvent", down)?;
        self.send_input(tab, conn, cdp, "Input.dispatchKeyEvent", json!({"type": "keyUp", "key": key, "code": code, "windowsVirtualKeyCode": vk, "nativeVirtualKeyCode": vk, "modifiers": modifiers}))?;
        Ok(())
    }

    // ---- dialogs ---------------------------------------------------------------------------------------------

    /// Answer the confirm or prompt the page waits on: OK (with `text` for a prompt) or Cancel.
    pub fn answer_dialog(&self, tab: &str, accept: bool, text: Option<&str>) -> Result<Dialog> {
        let d = self.tab(tab).and_then(|t| t.pending).ok_or_else(|| anyhow!("The page isn't showing a dialog."))?;
        let (conn, cdp) = self.conn_of(tab)?;
        let mut params = json!({"accept": accept});
        if accept && d.kind == "prompt" {
            params["promptText"] = json!(text.unwrap_or(&d.default));
        }
        conn.call(Some(&cdp), "Page.handleJavaScriptDialog", params).map_err(err)?;
        let answer = if accept { "OK" } else { "Cancel" };
        let shown = format!("{}: {} (answered {answer})", d.kind, d.message);
        self.update(tab, |t| {
            t.pending = None;
            t.dialog = Some(shown);
        });
        Ok(d)
    }

    // ---- scripts ---------------------------------------------------------------------------------------------

    /// Run the agent's JavaScript: a function (called with the element when there's a ref) or an expression.
    pub fn run_script(&self, tab: &str, code: &str, r: Option<&str>) -> Result<Value> {
        let code = code.trim();
        let function = is_function(code);
        match r {
            None => self.eval(tab, &if function { format!("({code})()") } else { code.to_string() }),
            Some(r) => {
                let rf = self.find_ref(tab, r)?;
                let (conn, cdp) = self.conn_of(tab)?;
                let f = if function {
                    format!("function () {{ return ({code})(this); }}")
                } else {
                    format!("function () {{ const el = this; return ({code}); }}")
                };
                self.on_element(&conn, &cdp, rf.backend_node, &f, vec![])
            }
        }
    }

    /// Give the page a phone's or a tablet's size (or the panel's again, with None), and a light or dark look.
    pub fn emulate(&self, tab: &str, size: Option<Emulation>, scheme: Option<&str>) -> Result<()> {
        let (conn, cdp) = self.conn_of(tab)?;
        self.update(tab, |t| t.emulate = size);
        let _ = conn.call(
            Some(&cdp),
            "Emulation.setTouchEmulationEnabled",
            json!({"enabled": size.is_some_and(|s| s.mobile)}),
        );
        let panel = self.tab(tab).and_then(|t| t.panel);
        match (size, panel) {
            (_, Some((w, h, scale))) => self.show(tab, w, h, scale)?,
            (Some(e), None) => {
                conn.call(Some(&cdp), "Emulation.setDeviceMetricsOverride", json!({"width": e.width, "height": e.height, "deviceScaleFactor": e.scale, "mobile": e.mobile, "screenWidth": e.width, "screenHeight": e.height})).map_err(err)?;
            }
            (None, None) => {
                let _ = conn.call(Some(&cdp), "Emulation.clearDeviceMetricsOverride", json!({}));
            }
        }
        if let Some(s) = scheme {
            let value = if s == "light" || s == "dark" { s } else { "" };
            conn.call(
                Some(&cdp),
                "Emulation.setEmulatedMedia",
                json!({"features": [{"name": "prefers-color-scheme", "value": value}]}),
            )
            .map_err(err)?;
        }
        Ok(())
    }

    // ---- pictures --------------------------------------------------------------------------------------------

    /// A PNG of what the tab shows, of the whole page (`full`, at most 8000 pixels tall), or of one ref.
    pub fn screenshot(&self, tab: &str, r: Option<&str>, full: bool) -> Result<Vec<u8>> {
        let rect = match r {
            Some(r) => Some(self.locate(tab, r)?.1),
            None => None,
        };
        let (conn, cdp) = self.conn_of(tab)?;
        let mut params = json!({"format": "png"});
        if let Some(rc) = rect {
            let v = self.viewport(&conn, &cdp)?;
            params["clip"] =
                json!({"x": rc.x + v.x, "y": rc.y + v.y, "width": rc.w.max(1.0), "height": rc.h.max(1.0), "scale": 1});
        } else if full {
            let m = conn.call(Some(&cdp), "Page.getLayoutMetrics", json!({})).map_err(err)?;
            let size = &m["cssContentSize"];
            let (w, h) =
                (size["width"].as_f64().unwrap_or(1280.0), size["height"].as_f64().unwrap_or(800.0).min(8000.0));
            params["clip"] = json!({"x": 0, "y": 0, "width": w, "height": h, "scale": 1});
            params["captureBeyondViewport"] = json!(true);
        }
        let shot =
            conn.call_timeout(Some(&cdp), "Page.captureScreenshot", params, Duration::from_secs(30)).map_err(err)?;
        let data = shot["data"].as_str().ok_or_else(|| anyhow!("The browser sent no picture"))?;
        base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|e| anyhow!("The browser's picture didn't decode: {e}"))
    }

    /// A small picture of what the tab shows, with the box of `r` on it, for the card that asks the person.
    /// `{data (JPEG, base64), width, height (the page's, in CSS pixels), box: {x, y, w, h} | null}`.
    pub fn preview(&self, tab: &str, r: Option<&str>) -> Option<Value> {
        // Outlined on the live page too, while the person decides. The last action's strip and outline go now (and
        // its guard, when it lets go, leaves this outline alone).
        {
            let mut st = self.lock();
            *st.busy_gen.entry(tab.to_string()).or_insert(0) += 1;
        }
        self.update(tab, |t| {
            t.busy = None;
            t.mark = None;
        });
        let rect = r.and_then(|r| self.find(tab, r, true).ok()).map(|(_, rc)| rc);
        let (conn, cdp) = self.conn_of(tab).ok()?;
        let v = self.viewport(&conn, &cdp).ok()?;
        if v.w < 1.0 || v.h < 1.0 {
            return None;
        }
        let scale = (560.0 / v.w).min(1.0);
        // A tall panel makes a tall page: show a band around the element, no taller than 4:3.
        let band = v.h.min(v.w * 0.75);
        let top = rect.map_or(0.0, |r| (r.y + r.h / 2.0 - band / 2.0).clamp(0.0, (v.h - band).max(0.0)));
        let shot = conn
            .call_timeout(
                Some(&cdp),
                "Page.captureScreenshot",
                json!({"format": "jpeg", "quality": 70, "clip": {"x": v.x, "y": v.y + top, "width": v.w, "height": band, "scale": scale}}),
                Duration::from_secs(5),
            )
            .ok()?;
        Some(json!({
            "data": shot["data"],
            "width": v.w,
            "height": band,
            "box": rect.map(|r| json!({"x": r.x, "y": r.y - top, "w": r.w, "h": r.h})),
        }))
    }

    /// Take the outline off (the person declined what it showed).
    pub fn clear_mark(&self, tab: &str) {
        self.update(tab, |t| t.mark = None);
    }

    /// The tab, for the tools that describe what the agent is about to do.
    pub fn tab_of(&self, session: &str, args: &Value) -> Option<Tab> {
        let id = args
            .get("tab")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| self.current(session))?;
        self.tab(&id).filter(|t| t.owner.session == session)
    }
}

/// Whether the agent's code is a function to call rather than an expression.
fn is_function(code: &str) -> bool {
    let c = code.trim_start();
    c.starts_with("function") || c.starts_with("async ") || c.starts_with("async(") || {
        // `() => …`, `(el) => …`, `el => …`
        let head = c.split("=>").next().unwrap_or("");
        c.contains("=>")
            && (head.trim_start().starts_with('(')
                || head.trim().chars().all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$'))
    }
}

fn modifier_bit(m: &str) -> i64 {
    match m {
        "Alt" => 1,
        "Control" => 2,
        "Meta" => 4,
        "Shift" => 8,
        _ => 0,
    }
}

/// `Control+Shift+a` as its modifiers (in Chrome's names) and the key.
pub fn parse_combo(combo: &str) -> Result<(Vec<String>, String)> {
    let combo = combo.trim();
    if combo.is_empty() {
        bail!("Which key? Give a name like Enter or a combination like Control+a.");
    }
    let (rest, last) = if combo == "+" {
        ("", "+")
    } else if let Some(r) = combo.strip_suffix("++") {
        (r, "+")
    } else {
        match combo.rsplit_once('+') {
            Some((r, k)) => (r, k),
            None => ("", combo),
        }
    };
    let mut mods = vec![];
    for m in rest.split('+').map(str::trim).filter(|m| !m.is_empty()) {
        let name = match m.to_lowercase().as_str() {
            "control" | "ctrl" => "Control",
            "alt" | "option" | "opt" => "Alt",
            "meta" | "cmd" | "command" | "super" | "win" => "Meta",
            "shift" => "Shift",
            "controlormeta" | "mod" => {
                if cfg!(target_os = "macos") {
                    "Meta"
                } else {
                    "Control"
                }
            }
            _ => bail!("Unknown modifier {m:?}; use Control, Alt, Meta or Shift."),
        };
        mods.push(name.to_string());
    }
    if key_def(last).is_none() {
        bail!("Unknown key {last:?}. Use names like Enter, Tab, Escape, ArrowDown, PageDown, F5, or one character.");
    }
    Ok((mods, last.to_string()))
}

/// A key's name, code, Windows key code and the text it types.
pub fn key_def(name: &str) -> Option<(String, String, i64, String)> {
    let special =
        |key: &str, code: &str, vk: i64, text: &str| Some((key.to_string(), code.to_string(), vk, text.to_string()));
    let lower = name.to_lowercase();
    match lower.as_str() {
        "enter" | "return" => return special("Enter", "Enter", 13, "\r"),
        "tab" => return special("Tab", "Tab", 9, ""),
        "escape" | "esc" => return special("Escape", "Escape", 27, ""),
        "backspace" => return special("Backspace", "Backspace", 8, ""),
        "delete" | "del" => return special("Delete", "Delete", 46, ""),
        "space" => return special(" ", "Space", 32, " "),
        "arrowleft" | "left" => return special("ArrowLeft", "ArrowLeft", 37, ""),
        "arrowup" | "up" => return special("ArrowUp", "ArrowUp", 38, ""),
        "arrowright" | "right" => return special("ArrowRight", "ArrowRight", 39, ""),
        "arrowdown" | "down" => return special("ArrowDown", "ArrowDown", 40, ""),
        "home" => return special("Home", "Home", 36, ""),
        "end" => return special("End", "End", 35, ""),
        "pageup" => return special("PageUp", "PageUp", 33, ""),
        "pagedown" => return special("PageDown", "PageDown", 34, ""),
        "insert" => return special("Insert", "Insert", 45, ""),
        "control" | "ctrl" => return special("Control", "ControlLeft", 17, ""),
        "shift" => return special("Shift", "ShiftLeft", 16, ""),
        "alt" => return special("Alt", "AltLeft", 18, ""),
        "meta" => return special("Meta", "MetaLeft", 91, ""),
        _ => {}
    }
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<i64>().ok()).filter(|n| (1..=12).contains(n)) {
        let k = format!("F{n}");
        return Some((k.clone(), k, 111 + n, String::new()));
    }
    let mut chars = name.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let (code, vk) = if c.is_ascii_alphabetic() {
        (format!("Key{}", c.to_ascii_uppercase()), c.to_ascii_uppercase() as i64)
    } else if c.is_ascii_digit() {
        (format!("Digit{c}"), c as i64)
    } else {
        let (code, vk) = match c {
            ' ' => ("Space", 32),
            '-' => ("Minus", 189),
            '=' => ("Equal", 187),
            ',' => ("Comma", 188),
            '.' => ("Period", 190),
            '/' => ("Slash", 191),
            ';' => ("Semicolon", 186),
            '\'' => ("Quote", 222),
            '[' => ("BracketLeft", 219),
            ']' => ("BracketRight", 221),
            '\\' => ("Backslash", 220),
            '`' => ("Backquote", 192),
            _ => ("", 0),
        };
        (code.to_string(), vk)
    };
    Some((c.to_string(), code, vk, c.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combinations_split_into_modifiers_and_a_key() {
        assert_eq!(parse_combo("Enter").unwrap(), (vec![], "Enter".into()));
        assert_eq!(parse_combo("Control+a").unwrap(), (vec!["Control".into()], "a".into()));
        assert_eq!(parse_combo("ctrl+shift+Tab").unwrap(), (vec!["Control".into(), "Shift".into()], "Tab".into()));
        assert_eq!(parse_combo("Shift++").unwrap(), (vec!["Shift".into()], "+".into()));
        assert_eq!(parse_combo("+").unwrap(), (vec![], "+".into()));
        assert!(parse_combo("Hyper+a").is_err());
        assert!(parse_combo("Banana").is_err());
    }

    #[test]
    fn keys_have_codes() {
        assert_eq!(key_def("enter").unwrap(), ("Enter".into(), "Enter".into(), 13, "\r".into()));
        assert_eq!(key_def("a").unwrap(), ("a".into(), "KeyA".into(), 65, "a".into()));
        assert_eq!(key_def("7").unwrap().1, "Digit7");
        assert_eq!(key_def("F5").unwrap(), ("F5".into(), "F5".into(), 116, String::new()));
        assert!(key_def("F13").is_none());
    }

    #[test]
    fn functions_are_told_from_expressions() {
        assert!(is_function("() => document.title"));
        assert!(is_function("(el) => el.value"));
        assert!(is_function("el => el.value"));
        assert!(is_function("async () => 1"));
        assert!(is_function("function () { return 1 }"));
        assert!(!is_function("document.title"));
        assert!(!is_function("[...document.links].map(a => a.href)"));
    }

    #[test]
    fn quads_become_boxes() {
        let r = Rect::around(&[10.0, 20.0, 110.0, 20.0, 110.0, 60.0, 10.0, 60.0]).unwrap();
        assert_eq!(r, Rect { x: 10.0, y: 20.0, w: 100.0, h: 40.0 });
        assert_eq!(r.center(), (60.0, 40.0));
        assert!(Rect::around(&[1.0, 2.0]).is_none());
    }
}
