//! Firefox, driven over WebDriver BiDi under the same browser as Chrome.
//!
//! The browser (tabs, the side panel, the agent's tools) talks the Chrome DevTools Protocol to whatever it runs. For
//! Firefox, a [`Bridge`] stands where Chrome's pipe would be: it takes each CDP command the browser sends, does it
//! with WebDriver BiDi, and answers in CDP's shape; and it turns Firefox's BiDi events into the CDP events the browser
//! listens for. So one browser serves both, and what Firefox can't do comes back as a plain error.
//!
//! How the pieces map:
//!
//! - A tab is a top-level browsing context; its id is both the CDP target and the CDP session.
//! - The site list holds through a network intercept on every request (`network.addIntercept`), answered as CDP's
//!   `Fetch.requestPaused`. Without the intercept the bridge doesn't start.
//! - The agent's outline of a page, which Chrome reads from its accessibility tree, is built by a script in the page
//!   ([`OUTLINE`]): roles and names as the ARIA rules give them, each element a node the acting tools can reach.
//! - Presses, keys and the wheel go in as `input.performActions`, at the same places Chrome's would.
//! - The side panel's live picture is a screenshot every fifth of a second while the panel shows the tab.
//! - A download is moved, once done, to where Chrome would have left it, so the browser's downloads work the same.

use crate::cdp::{Conn, Event, Receiver, Sender};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Duration;

/// The events the bridge listens for. Firefox refuses a whole subscription that names one it doesn't know, so the
/// ones newer Firefox added go one at a time ([`OPTIONAL_EVENTS`]).
const EVENTS: &[&str] = &[
    "browsingContext.contextCreated",
    "browsingContext.contextDestroyed",
    "browsingContext.navigationStarted",
    "browsingContext.fragmentNavigated",
    "browsingContext.load",
    "browsingContext.userPromptOpened",
    "browsingContext.userPromptClosed",
    "log.entryAdded",
    "network.beforeRequestSent",
    "network.responseCompleted",
    "network.fetchError",
];
const OPTIONAL_EVENTS: &[&str] = &[
    "browsingContext.navigationFailed",
    "browsingContext.historyUpdated",
    "browsingContext.downloadWillBegin",
    "browsingContext.downloadEnd",
    "input.fileDialogOpened",
];

/// How often the side panel gets a new picture of a tab it shows.
const FRAME_EVERY: Duration = Duration::from_millis(200);
/// Element handles kept for refs; past this many the oldest page's go (their refs ask for a new snapshot).
const MAX_NODES: usize = 50_000;

#[derive(Default)]
struct State {
    /// A frame's browsing context -> its parent's.
    parents: HashMap<String, String>,
    /// Top-level browsing contexts (tabs).
    tops: HashSet<String>,
    /// Element handles behind the numbers CDP calls backend node ids: number -> BiDi shared id, and back.
    nodes: HashMap<i64, String>,
    shared: HashMap<String, i64>,
    next_node: i64,
    /// Tabs the side panel shows: their picture loop runs while the flag is up.
    screencasts: HashMap<String, Arc<AtomicBool>>,
    /// Where Chrome would have put downloads (`Browser.setDownloadBehavior`).
    downloads_dir: Option<PathBuf>,
}

/// Firefox's side of the browser: CDP in, BiDi out.
pub struct Bridge {
    /// The BiDi connection to Firefox.
    bidi: OnceLock<Conn>,
    /// CDP answers and events for the browser.
    out: Mutex<Option<mpsc::Sender<String>>>,
    state: Mutex<State>,
    version: OnceLock<String>,
    /// Keeps the agent's and the person's input in order, per tab.
    input: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    frames: AtomicU64,
}

/// What the browser writes CDP to.
pub struct BridgeSender(Arc<Bridge>);
/// What the browser reads CDP from.
pub struct BridgeReceiver(mpsc::Receiver<String>);

impl Sender for BridgeSender {
    fn send(&mut self, message: &str) -> io::Result<()> {
        let v: Value = serde_json::from_str(message).map_err(io::Error::other)?;
        let bridge = self.0.clone();
        let method = v["method"].as_str().unwrap_or("").to_string();
        // Input goes in the order it came, one tab at a time; everything else may run alongside (an answer to a
        // dialog mustn't wait behind the press that opened it).
        let lane = (method.starts_with("Input.")).then(|| bridge.lane(v["sessionId"].as_str().unwrap_or("")));
        let run = move || {
            let _held = lane.as_ref().map(|l| l.lock().unwrap_or_else(|e| e.into_inner()));
            let id = v["id"].clone();
            let answer = match bridge.command(&method, v["sessionId"].as_str(), &v["params"]) {
                Ok(result) => json!({"id": id, "result": result}),
                Err(e) => json!({"id": id, "error": {"message": e}}),
            };
            bridge.emit(answer);
        };
        std::thread::Builder::new().name("leeway-bidi-command".into()).spawn(run).map(|_| ())
    }
}

impl Receiver for BridgeReceiver {
    fn recv(&mut self) -> io::Result<Option<String>> {
        Ok(self.0.recv().ok())
    }
}

/// Connect to Firefox's BiDi server on `port` (127.0.0.1), start a session, listen for its events and hold every
/// request to the site list. Returns the two ends the browser's [`Conn`] runs on.
pub fn connect(port: u16) -> anyhow::Result<(BridgeSender, BridgeReceiver)> {
    let (tx, rx) = crate::ws::connect("127.0.0.1", port, "/session")?;
    let (out_tx, out_rx) = mpsc::channel();
    let bridge = Arc::new(Bridge::new(out_tx));
    let b1 = bridge.clone();
    let b2 = bridge.clone();
    let conn =
        Conn::start(Box::new(tx), Box::new(rx), Box::new(move |ev| b1.on_event(ev)), Box::new(move || b2.closed()));
    let _ = bridge.bidi.set(conn.clone());
    let session = conn
        .call(None, "session.new", json!({"capabilities": {"alwaysMatch": {"acceptInsecureCerts": false, "unhandledPromptBehavior": {"default": "ignore"}}}}))
        .map_err(|e| anyhow::anyhow!("Firefox didn't start a session: {e}"))?;
    let _ = bridge.version.set(session["capabilities"]["browserVersion"].as_str().unwrap_or("").to_string());
    conn.call(None, "session.subscribe", json!({"events": EVENTS}))
        .map_err(|e| anyhow::anyhow!("Firefox didn't take the events: {e}"))?;
    for ev in OPTIONAL_EVENTS {
        let _ = conn.call(None, "session.subscribe", json!({"events": [ev]}));
    }
    // The site list: no request goes without Leeway's answer.
    conn.call(None, "network.addIntercept", json!({"phases": ["beforeRequestSent"]}))
        .map_err(|e| anyhow::anyhow!("Firefox can't hold requests to the site list: {e}"))?;
    Ok((BridgeSender(bridge), BridgeReceiver(out_rx)))
}

impl Bridge {
    fn new(out: mpsc::Sender<String>) -> Bridge {
        Bridge {
            bidi: OnceLock::new(),
            out: Mutex::new(Some(out)),
            state: Mutex::new(State::default()),
            version: OnceLock::new(),
            input: Mutex::new(HashMap::new()),
            frames: AtomicU64::new(0),
        }
    }

    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lane(&self, session: &str) -> Arc<Mutex<()>> {
        self.input.lock().unwrap_or_else(|e| e.into_inner()).entry(session.to_string()).or_default().clone()
    }

    fn emit(&self, v: Value) {
        if let Some(out) = self.out.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = out.send(v.to_string());
        }
    }

    fn event(&self, method: &str, session: Option<&str>, params: Value) {
        let mut v = json!({"method": method, "params": params});
        if let Some(s) = session {
            v["sessionId"] = json!(s);
        }
        self.emit(v);
    }

    fn closed(&self) {
        for (_, flag) in self.st().screencasts.drain() {
            flag.store(false, Ordering::SeqCst);
        }
        self.out.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        self.bidi.get().ok_or("Firefox isn't connected")?.call(None, method, params)
    }

    fn call_timeout(&self, method: &str, params: Value, t: Duration) -> Result<Value, String> {
        self.bidi.get().ok_or("Firefox isn't connected")?.call_timeout(None, method, params, t)
    }

    /// The tab a browsing context is in (a frame's top-level context, or itself).
    fn top(&self, context: &str) -> String {
        let st = self.st();
        let mut c = context.to_string();
        for _ in 0..64 {
            match st.parents.get(&c) {
                Some(p) => c = p.clone(),
                None => break,
            }
        }
        c
    }

    // ---- element handles -----------------------------------------------------------------------------------------

    fn node_id(&self, shared: &str) -> i64 {
        let mut st = self.st();
        if let Some(n) = st.shared.get(shared) {
            return *n;
        }
        if st.nodes.len() >= MAX_NODES {
            st.nodes.clear();
            st.shared.clear();
        }
        st.next_node += 1;
        let n = st.next_node;
        st.nodes.insert(n, shared.to_string());
        st.shared.insert(shared.to_string(), n);
        n
    }

    fn shared_of(&self, node: &Value) -> Result<String, String> {
        let n = node.as_i64().ok_or("no element given")?;
        self.st()
            .nodes
            .get(&n)
            .cloned()
            .ok_or_else(|| "That element is gone from the page; read it again with browser_snapshot.".to_string())
    }

    // ---- scripts -------------------------------------------------------------------------------------------------

    /// The value of a script result, as CDP's `returnByValue` would give it; an exception as CDP's
    /// `exceptionDetails`.
    fn script_answer(&self, r: Value) -> Value {
        if r["type"] == "exception" {
            let text = r["exceptionDetails"]["text"].as_str().unwrap_or("the script failed").to_string();
            return json!({"exceptionDetails": {"text": text, "exception": {"description": text}}});
        }
        json!({"result": {"value": plain(&r["result"])}})
    }

    fn evaluate(&self, context: &str, expression: &str, wait: bool) -> Result<Value, String> {
        self.call(
            "script.evaluate",
            json!({"expression": expression, "target": {"context": context}, "awaitPromise": wait, "resultOwnership": "none", "userActivation": true}),
        )
    }

    /// Call `function` in the page with `this` set to the element `shared` (or nothing) and plain `args`.
    fn call_function(
        &self,
        context: &str,
        function: &str,
        this: Option<&str>,
        args: &[Value],
        dom_depth: Option<u32>,
    ) -> Result<Value, String> {
        let mut p = json!({
            "functionDeclaration": function,
            "target": {"context": context},
            "arguments": args.iter().map(local).collect::<Vec<_>>(),
            "awaitPromise": true,
            "resultOwnership": "none",
            "userActivation": true,
        });
        if let Some(s) = this {
            p["this"] = json!({"sharedId": s});
        }
        if let Some(d) = dom_depth {
            p["serializationOptions"] = json!({"maxDomDepth": d});
        }
        self.call("script.callFunction", p)
    }

    /// Call `function` on an element and hand back its plain value, or the page's error.
    fn on_element(&self, context: &str, node: &Value, function: &str, args: &[Value]) -> Result<Value, String> {
        let shared = self.shared_of(node)?;
        let r = self.call_function(context, function, Some(&shared), args, None).map_err(|e| gone(&e))?;
        if r["type"] == "exception" {
            return Err(r["exceptionDetails"]["text"].as_str().unwrap_or("the script failed").to_string());
        }
        Ok(plain(&r["result"]))
    }

    // ---- commands ------------------------------------------------------------------------------------------------

    /// Do one CDP command with BiDi. `session` is the tab's browsing context.
    fn command(self: &Arc<Self>, method: &str, session: Option<&str>, p: &Value) -> Result<Value, String> {
        let ctx = || session.map(str::to_string).ok_or_else(|| format!("{method} needs a tab"));
        match method {
            // Set up as Chrome needs it; Firefox's session has it all from the start.
            "Target.setDiscoverTargets"
            | "Target.setAutoAttach"
            | "Target.detachFromTarget"
            | "Runtime.runIfWaitingForDebugger"
            | "Fetch.enable"
            | "Page.enable"
            | "Runtime.enable"
            | "Log.enable"
            | "Network.enable"
            | "Page.setInterceptFileChooserDialog"
            | "Emulation.setScrollbarsHidden"
            | "Emulation.setFocusEmulationEnabled"
            | "Emulation.setTouchEmulationEnabled"
            | "Page.screencastFrameAck" => Ok(json!({})),

            "Browser.getVersion" => {
                Ok(json!({"product": format!("Firefox/{}", self.version.get().map(String::as_str).unwrap_or(""))}))
            }
            "Browser.close" => {
                let _ = self.call_timeout("browser.close", json!({}), Duration::from_secs(3));
                Ok(json!({}))
            }
            "Browser.setDownloadBehavior" => {
                let dir = p["downloadPath"].as_str().map(PathBuf::from);
                if let Some(d) = &dir {
                    // Newer Firefox takes the folder here; older ones have it from the profile (see `firefox`).
                    let _ = self.call(
                        "browser.setDownloadBehavior",
                        json!({"downloadBehavior": {"type": "allowed", "destinationFolder": d.display().to_string()}}),
                    );
                }
                self.st().downloads_dir = dir;
                Ok(json!({}))
            }
            "Browser.cancelDownload" => Err("Firefox can't stop a download partway".into()),

            "Target.getTargets" => {
                let tree = self.call("browsingContext.getTree", json!({"maxDepth": 0}))?;
                let infos: Vec<Value> = tree["contexts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| json!({"type": "page", "targetId": c["context"], "url": c["url"], "title": ""}))
                    .collect();
                Ok(json!({"targetInfos": infos}))
            }
            "Target.createTarget" => {
                let r = self.call("browsingContext.create", json!({"type": "tab", "background": false}))?;
                let context = r["context"].as_str().ok_or("Firefox didn't open a tab")?.to_string();
                self.st().tops.insert(context.clone());
                Ok(json!({"targetId": context}))
            }
            "Target.attachToTarget" => Ok(json!({"sessionId": p["targetId"]})),
            "Target.closeTarget" => {
                self.call("browsingContext.close", json!({"context": p["targetId"], "promptUnload": false}))?;
                Ok(json!({"success": true}))
            }
            "Target.activateTarget" => {
                self.call("browsingContext.activate", json!({"context": p["targetId"]}))?;
                Ok(json!({}))
            }
            "Target.getTargetInfo" => {
                let context = p["targetId"].as_str().ok_or("which tab?")?;
                let url = self.url_of(context)?;
                Ok(
                    json!({"targetInfo": {"type": "page", "targetId": context, "url": url, "title": self.title_of(context)}}),
                )
            }

            "Page.navigate" => {
                let url = p["url"].as_str().unwrap_or("about:blank");
                match self.call("browsingContext.navigate", json!({"context": ctx()?, "url": url, "wait": "none"})) {
                    // A jump within the page has no navigation to wait for.
                    Ok(r) => Ok(json!({"frameId": session, "loaderId": r["navigation"]})),
                    Err(e) => Ok(json!({"frameId": session, "errorText": e})),
                }
            }
            "Page.reload" => {
                self.call("browsingContext.reload", json!({"context": ctx()?, "wait": "none"}))?;
                Ok(json!({}))
            }
            // Firefox says nothing of the history list, only steps through it: the entries are steps back (-1) and
            // forward (1) from the page shown (0).
            "Page.getNavigationHistory" => {
                Ok(json!({"currentIndex": 1, "entries": [{"id": -1}, {"id": 0}, {"id": 1}]}))
            }
            "Page.navigateToHistoryEntry" => {
                let delta = p["entryId"].as_i64().unwrap_or(0);
                self.call("browsingContext.traverseHistory", json!({"context": ctx()?, "delta": delta}))
                    .map_err(|_| format!("There's no page to go {} to.", if delta < 0 { "back" } else { "forward" }))?;
                Ok(json!({}))
            }
            "Page.getLayoutMetrics" => {
                let r = self.evaluate(
                    &ctx()?,
                    "({x: scrollX, y: scrollY, w: document.documentElement.clientWidth || innerWidth, h: document.documentElement.clientHeight || innerHeight, \
                     cw: Math.max(document.documentElement.scrollWidth, document.body ? document.body.scrollWidth : 0), \
                     ch: Math.max(document.documentElement.scrollHeight, document.body ? document.body.scrollHeight : 0)})",
                    false,
                )?;
                let v = plain(&r["result"]);
                Ok(json!({
                    "cssVisualViewport": {"pageX": v["x"], "pageY": v["y"], "clientWidth": v["w"], "clientHeight": v["h"]},
                    "cssContentSize": {"x": 0, "y": 0, "width": v["cw"], "height": v["ch"]},
                }))
            }
            "Page.captureScreenshot" => self.screenshot(&ctx()?, p).map(|data| json!({"data": data})),
            "Page.startScreencast" => {
                self.start_screencast(&ctx()?, p);
                Ok(json!({}))
            }
            "Page.stopScreencast" => {
                if let Some(flag) = self.st().screencasts.remove(&ctx()?) {
                    flag.store(false, Ordering::SeqCst);
                }
                Ok(json!({}))
            }
            "Page.handleJavaScriptDialog" => {
                let mut q = json!({"context": ctx()?, "accept": p["accept"].as_bool().unwrap_or(true)});
                if let Some(t) = p["promptText"].as_str() {
                    q["userText"] = json!(t);
                }
                self.call("browsingContext.handleUserPrompt", q)?;
                Ok(json!({}))
            }

            "Runtime.evaluate" => {
                let r = self.evaluate(
                    &ctx()?,
                    p["expression"].as_str().unwrap_or(""),
                    p["awaitPromise"].as_bool().unwrap_or(false),
                )?;
                Ok(self.script_answer(r))
            }
            "DOM.resolveNode" => Ok(json!({"object": {"objectId": self.shared_of(&p["backendNodeId"])?}})),
            "Runtime.callFunctionOn" => {
                let args: Vec<Value> =
                    p["arguments"].as_array().into_iter().flatten().map(|a| a["value"].clone()).collect();
                let r = self
                    .call_function(
                        &ctx()?,
                        p["functionDeclaration"].as_str().unwrap_or(""),
                        p["objectId"].as_str(),
                        &args,
                        None,
                    )
                    .map_err(|e| gone(&e))?;
                Ok(self.script_answer(r))
            }
            "DOM.scrollIntoViewIfNeeded" => {
                self.on_element(&ctx()?, &p["backendNodeId"], SCROLL_INTO_VIEW, &[])?;
                Ok(json!({}))
            }
            "DOM.getContentQuads" => {
                let rects = self.on_element(&ctx()?, &p["backendNodeId"], RECTS, &[])?;
                let quads: Vec<Value> = rects.as_array().into_iter().flatten().map(quad).collect();
                Ok(json!({"quads": quads}))
            }
            "DOM.focus" => {
                self.on_element(&ctx()?, &p["backendNodeId"], FOCUS, &[])?;
                Ok(json!({}))
            }
            "DOM.describeNode" => Ok(json!({"node": self.on_element(&ctx()?, &p["backendNodeId"], DESCRIBE, &[])?})),
            "DOM.setFileInputFiles" => {
                let shared = self.shared_of(&p["backendNodeId"])?;
                self.call(
                    "input.setFiles",
                    json!({"context": ctx()?, "element": {"sharedId": shared}, "files": p["files"]}),
                )?;
                Ok(json!({}))
            }
            "Accessibility.getFullAXTree" => self.outline(&ctx()?),

            "Input.dispatchMouseEvent" => self.mouse(&ctx()?, p),
            "Input.dispatchKeyEvent" => self.key(&ctx()?, p),
            "Input.insertText" => self.insert_text(&ctx()?, p["text"].as_str().unwrap_or("")),

            "Emulation.setDeviceMetricsOverride" => {
                let viewport = json!({"width": p["width"].as_u64().unwrap_or(1280), "height": p["height"].as_u64().unwrap_or(800)});
                self.call("browsingContext.setViewport", json!({"context": ctx()?, "viewport": viewport, "devicePixelRatio": p["deviceScaleFactor"].as_f64().filter(|s| *s > 0.0)}))?;
                Ok(json!({}))
            }
            "Emulation.clearDeviceMetricsOverride" => {
                self.call(
                    "browsingContext.setViewport",
                    json!({"context": ctx()?, "viewport": null, "devicePixelRatio": null}),
                )?;
                Ok(json!({}))
            }
            "Emulation.setEmulatedMedia" => Err("Firefox can't switch a page between light and dark".into()),

            "Fetch.continueRequest" => {
                self.call("network.continueRequest", json!({"request": p["requestId"]}))?;
                Ok(json!({}))
            }
            "Fetch.failRequest" => {
                self.call("network.failRequest", json!({"request": p["requestId"]}))?;
                Ok(json!({}))
            }
            "Network.getResponseBody" => {
                Err("Firefox doesn't hand over response bodies; read the page, or fetch the address with browser_eval"
                    .into())
            }
            other => Err(format!("Firefox can't do {other}")),
        }
    }

    fn url_of(&self, context: &str) -> Result<String, String> {
        let tree = self.call("browsingContext.getTree", json!({"root": context, "maxDepth": 0}))?;
        Ok(tree["contexts"][0]["url"].as_str().unwrap_or("").to_string())
    }

    fn title_of(&self, context: &str) -> String {
        let p = json!({"expression": "document.title", "target": {"context": context}, "awaitPromise": false, "resultOwnership": "none"});
        self.call_timeout("script.evaluate", p, Duration::from_secs(3))
            .ok()
            .and_then(|r| r["result"]["value"].as_str().map(str::to_string))
            .unwrap_or_default()
    }

    fn screenshot(&self, context: &str, p: &Value) -> Result<String, String> {
        let mut q = json!({"context": context, "origin": "viewport"});
        let format = p["format"].as_str().unwrap_or("png");
        q["format"] = if format == "jpeg" {
            json!({"type": "image/jpeg", "quality": p["quality"].as_f64().unwrap_or(80.0) / 100.0})
        } else {
            json!({"type": "image/png"})
        };
        // CDP's clip is on the page, from its top left: so is BiDi's from the document's origin.
        if let Some(c) = p["clip"].as_object() {
            q["origin"] = json!("document");
            q["clip"] = json!({"type": "box", "x": c["x"], "y": c["y"], "width": c["width"], "height": c["height"]});
        } else if p["captureBeyondViewport"] == true {
            q["origin"] = json!("document");
        }
        let r = self.call_timeout("browsingContext.captureScreenshot", q, Duration::from_secs(30))?;
        r["data"].as_str().map(str::to_string).ok_or_else(|| "Firefox sent no picture".into())
    }

    /// Pictures of the tab for the side panel, while it shows the tab.
    fn start_screencast(self: &Arc<Self>, context: &str, p: &Value) {
        let flag = Arc::new(AtomicBool::new(true));
        if let Some(old) = self.st().screencasts.insert(context.to_string(), flag.clone()) {
            old.store(false, Ordering::SeqCst);
        }
        let quality = p["quality"].as_f64().unwrap_or(80.0);
        let context = context.to_string();
        // The loop stops when the panel hides the tab, the tab closes, or Firefox does (see `closed`).
        let me = self.clone();
        let _ = std::thread::Builder::new().name("leeway-bidi-frames".into()).spawn(move || {
            let mut last = String::new();
            let mut size = (0.0, 0.0);
            let mut n = 0u32;
            while flag.load(Ordering::SeqCst) {
                if n.is_multiple_of(5) {
                    if let Ok(r) = me.evaluate(&context, "[innerWidth, innerHeight]", false) {
                        let v = plain(&r["result"]);
                        size = (v[0].as_f64().unwrap_or(0.0), v[1].as_f64().unwrap_or(0.0));
                    }
                }
                n = n.wrapping_add(1);
                match me.screenshot(&context, &json!({"format": "jpeg", "quality": quality})) {
                    Ok(data) if data != last => {
                        let id = me.frames.fetch_add(1, Ordering::SeqCst) + 1;
                        me.event("Page.screencastFrame", Some(&context), json!({"data": data, "sessionId": id, "metadata": {"deviceWidth": size.0, "deviceHeight": size.1}}));
                        last = data;
                    }
                    Ok(_) => {}
                    // A dialog is up, or the page is between documents: try again next time.
                    Err(e) if e.contains("closed") || e.contains("no such frame") => break,
                    Err(_) => {}
                }
                std::thread::sleep(FRAME_EVERY);
            }
        });
    }

    /// The page as nodes in the shape of Chrome's `Accessibility.getFullAXTree`, from [`OUTLINE`].
    fn outline(&self, context: &str) -> Result<Value, String> {
        let r = self.call_function(context, OUTLINE, None, &[], Some(0))?;
        if r["type"] == "exception" {
            return Err(r["exceptionDetails"]["text"].as_str().unwrap_or("couldn't read the page").to_string());
        }
        let parts = r["result"]["value"].as_array().cloned().unwrap_or_default();
        let rows = parts.first().map(plain).unwrap_or(Value::Null);
        let elements: Vec<Option<String>> = parts
            .get(1)
            .and_then(|e| e["value"].as_array())
            .into_iter()
            .flatten()
            .map(|n| n["sharedId"].as_str().map(str::to_string))
            .collect();
        let rows = rows.as_array().cloned().unwrap_or_default();
        let mut parent: HashMap<usize, usize> = HashMap::new();
        for (i, row) in rows.iter().enumerate() {
            for c in row[3].as_array().into_iter().flatten().filter_map(Value::as_u64) {
                parent.insert(c as usize, i);
            }
        }
        let mut nodes = Vec::with_capacity(rows.len());
        for (i, row) in rows.iter().enumerate() {
            let props: Vec<Value> = row[2]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(k, _)| *k != "value")
                .map(|(k, v)| json!({"name": k, "value": {"value": v}}))
                .collect();
            let mut n = json!({
                "nodeId": i.to_string(),
                "role": {"type": "role", "value": row[0]},
                "name": {"value": row[1]},
                "properties": props,
                "childIds": row[3].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|c| c.to_string()).collect::<Vec<_>>(),
                "ignored": false,
            });
            if let Some(v) = row[2].get("value") {
                n["value"] = json!({"value": v});
            }
            if let Some(p) = parent.get(&i) {
                n["parentId"] = json!(p.to_string());
            }
            let element = row[4].as_i64().filter(|e| *e >= 0).and_then(|e| elements.get(e as usize).cloned().flatten());
            if let Some(shared) = element {
                n["backendDOMNodeId"] = json!(self.node_id(&shared));
            }
            nodes.push(n);
        }
        Ok(json!({"nodes": nodes}))
    }

    // ---- input ---------------------------------------------------------------------------------------------------

    fn perform(&self, context: &str, actions: Value) -> Result<Value, String> {
        self.call("input.performActions", json!({"context": context, "actions": actions}))?;
        Ok(json!({}))
    }

    fn modifiers(&self, context: &str, bits: i64, down: bool) -> Result<(), String> {
        let keys: Vec<Value> = [(1, "\u{E00A}"), (2, "\u{E009}"), (4, "\u{E03D}"), (8, "\u{E008}")]
            .iter()
            .filter(|(b, _)| bits & b != 0)
            .map(|(_, k)| json!({"type": if down { "keyDown" } else { "keyUp" }, "value": k}))
            .collect();
        if !keys.is_empty() {
            self.perform(context, json!([{"type": "key", "id": "leeway-keys", "actions": keys}]))?;
        }
        Ok(())
    }

    fn mouse(&self, context: &str, p: &Value) -> Result<Value, String> {
        let (x, y) = (
            p["x"].as_f64().unwrap_or(0.0).max(0.0).round() as i64,
            p["y"].as_f64().unwrap_or(0.0).max(0.0).round() as i64,
        );
        let button = match p["button"].as_str() {
            Some("middle") => 1,
            Some("right") => 2,
            _ => 0,
        };
        let mods = p["modifiers"].as_i64().unwrap_or(0);
        let mv = json!({"type": "pointerMove", "x": x, "y": y, "origin": "viewport", "duration": 0});
        let actions = match p["type"].as_str().unwrap_or("") {
            "mouseMoved" => vec![mv],
            "mousePressed" => vec![mv, json!({"type": "pointerDown", "button": button})],
            "mouseReleased" => vec![mv, json!({"type": "pointerUp", "button": button})],
            "mouseWheel" => {
                let (dx, dy) = (
                    p["deltaX"].as_f64().unwrap_or(0.0).round() as i64,
                    p["deltaY"].as_f64().unwrap_or(0.0).round() as i64,
                );
                let wheel = json!([{"type": "wheel", "id": "leeway-wheel", "actions": [{"type": "scroll", "x": x, "y": y, "deltaX": dx, "deltaY": dy, "origin": "viewport"}]}]);
                self.modifiers(context, mods, true)?;
                let r = self.perform(context, wheel);
                self.modifiers(context, mods, false)?;
                return r;
            }
            other => return Err(format!("Firefox can't do a {other} mouse event")),
        };
        self.modifiers(context, mods, true)?;
        let r = self.perform(context, json!([{"type": "pointer", "id": "leeway-mouse", "parameters": {"pointerType": "mouse"}, "actions": actions}]));
        self.modifiers(context, mods, false)?;
        r
    }

    fn key(&self, context: &str, p: &Value) -> Result<Value, String> {
        let kind = match p["type"].as_str().unwrap_or("") {
            "keyDown" | "rawKeyDown" => "keyDown",
            "keyUp" => "keyUp",
            // Chrome's separate typed character: the key down already typed it.
            "char" => return Ok(json!({})),
            other => return Err(format!("Firefox can't do a {other} key event")),
        };
        let name = p["key"].as_str().unwrap_or("");
        let value = key_value(name)
            .or_else(|| p["text"].as_str().filter(|t| t.chars().count() == 1).map(str::to_string))
            .ok_or_else(|| format!("Firefox can't press {name:?}"))?;
        self.perform(
            context,
            json!([{"type": "key", "id": "leeway-keys", "actions": [{"type": kind, "value": value}]}]),
        )
    }

    fn insert_text(&self, context: &str, text: &str) -> Result<Value, String> {
        let r = self.call_function(context, INSERT_TEXT, None, &[json!(text)], None)?;
        if r["result"]["value"] == true {
            return Ok(json!({}));
        }
        // Nothing focused takes text that way: type it key by key.
        let keys: Vec<Value> = text
            .chars()
            .flat_map(|c| {
                let v = c.to_string();
                [json!({"type": "keyDown", "value": v}), json!({"type": "keyUp", "value": v})]
            })
            .collect();
        self.perform(context, json!([{"type": "key", "id": "leeway-keys", "actions": keys}]))
    }

    // ---- events --------------------------------------------------------------------------------------------------

    fn on_event(self: &Arc<Self>, ev: Event) {
        let p = &ev.params;
        let context = p["context"].as_str().unwrap_or("").to_string();
        match ev.method.as_str() {
            "browsingContext.contextCreated" => {
                if let Some(parent) = p["parent"].as_str() {
                    self.st().parents.insert(context, parent.to_string());
                    return;
                }
                self.st().tops.insert(context.clone());
                let mut info = json!({"type": "page", "targetId": context, "url": p["url"], "title": ""});
                if let Some(o) = p["originalOpener"].as_str() {
                    info["openerId"] = json!(self.top(o));
                }
                self.event(
                    "Target.attachedToTarget",
                    None,
                    json!({"sessionId": context, "targetInfo": info, "waitingForDebugger": false}),
                );
            }
            "browsingContext.contextDestroyed" => {
                let top = {
                    let mut st = self.st();
                    st.parents.remove(&context);
                    if let Some(f) = st.screencasts.remove(&context) {
                        f.store(false, Ordering::SeqCst);
                    }
                    st.tops.remove(&context)
                };
                if top {
                    self.input.lock().unwrap_or_else(|e| e.into_inner()).remove(&context);
                    self.event("Target.targetDestroyed", None, json!({"targetId": context}));
                }
            }
            "browsingContext.navigationStarted" if self.is_top(&context) => {
                self.event("Page.frameStartedLoading", Some(&context), json!({"frameId": context}));
            }
            "browsingContext.load" | "browsingContext.navigationFailed" if self.is_top(&context) => {
                if ev.method == "browsingContext.load" {
                    self.event("Page.loadEventFired", Some(&context), json!({}));
                }
                self.event("Page.frameStoppedLoading", Some(&context), json!({"frameId": context}));
                self.changed(&context, p["url"].as_str());
            }
            "browsingContext.fragmentNavigated" | "browsingContext.historyUpdated" if self.is_top(&context) => {
                self.changed(&context, p["url"].as_str())
            }
            "browsingContext.userPromptOpened" => {
                let top = self.top(&context);
                let message: String = p["message"].as_str().unwrap_or("").to_string();
                self.event("Page.javascriptDialogOpening", Some(&top), json!({"type": p["type"], "message": message, "defaultPrompt": p["defaultValue"].as_str().unwrap_or("")}));
            }
            "browsingContext.userPromptClosed" => {
                let top = self.top(&context);
                self.event("Page.javascriptDialogClosed", Some(&top), json!({"result": p["accepted"]}));
            }
            "log.entryAdded" => {
                let Some(c) = p["source"]["context"].as_str() else { return };
                let top = self.top(c);
                let text = p["text"].as_str().unwrap_or("");
                if p["type"] == "javascript" {
                    self.event("Runtime.exceptionThrown", Some(&top), json!({"exceptionDetails": {"text": text}}));
                } else {
                    let kind = p["method"].as_str().unwrap_or("log");
                    self.event(
                        "Runtime.consoleAPICalled",
                        Some(&top),
                        json!({"type": kind, "args": [{"type": "string", "value": text}]}),
                    );
                }
            }
            "network.beforeRequestSent" => self.on_request(p),
            "network.responseCompleted" => {
                let Some(c) = p["context"].as_str() else { return };
                let r = &p["response"];
                self.event(
                    "Network.responseReceived",
                    Some(&self.top(c)),
                    json!({"requestId": p["request"]["request"], "response": {"url": r["url"], "status": r["status"], "mimeType": r["mimeType"], "headers": headers(&r["headers"])}}),
                );
            }
            "network.fetchError" => {
                let Some(c) = p["context"].as_str() else { return };
                self.event(
                    "Network.loadingFailed",
                    Some(&self.top(c)),
                    json!({"requestId": p["request"]["request"], "errorText": p["errorText"]}),
                );
            }
            "input.fileDialogOpened" => {
                let Some(shared) = p["element"]["sharedId"].as_str() else { return };
                let node = self.node_id(shared);
                let mode = if p["multiple"] == true { "selectMultiple" } else { "selectSingle" };
                self.event(
                    "Page.fileChooserOpened",
                    Some(&self.top(&context)),
                    json!({"backendNodeId": node, "mode": mode}),
                );
            }
            "browsingContext.downloadWillBegin" => {
                let guid = p["navigation"].as_str().unwrap_or("").to_string();
                self.event("Browser.downloadWillBegin", None, json!({"guid": guid, "url": p["url"], "suggestedFilename": p["suggestedFilename"], "frameId": self.top(&context)}));
            }
            "browsingContext.downloadEnd" => self.on_download_end(p),
            _ => {}
        }
    }

    fn is_top(&self, context: &str) -> bool {
        self.st().tops.contains(context)
    }

    /// The tab's address or title changed: tell the browser, with the title read from the page.
    fn changed(self: &Arc<Self>, context: &str, url: Option<&str>) {
        let (me, context, url) = (self.clone(), context.to_string(), url.map(str::to_string));
        let _ = std::thread::Builder::new().name("leeway-bidi-title".into()).spawn(move || {
            let url = url.or_else(|| me.url_of(&context).ok()).unwrap_or_default();
            let title = me.title_of(&context);
            me.event(
                "Target.targetInfoChanged",
                None,
                json!({"targetInfo": {"type": "page", "targetId": context, "url": url, "title": title}}),
            );
        });
    }

    /// A request: in the request log, and, held by the intercept, to the site list.
    fn on_request(self: &Arc<Self>, p: &Value) {
        let id = p["request"]["request"].clone();
        let url = p["request"]["url"].as_str().unwrap_or("").to_string();
        let context = p["context"].as_str().map(|c| self.top(c));
        if let Some(c) = &context {
            let kind = if p["navigation"].is_string() { "Document" } else { "Other" };
            self.event(
                "Network.requestWillBeSent",
                Some(c),
                json!({"requestId": id, "type": kind, "request": {"url": url, "method": p["request"]["method"], "headers": headers(&p["request"]["headers"])}}),
            );
        }
        if p["isBlocked"] != true {
            return;
        }
        match context {
            Some(c) => {
                let frame = p["context"].clone();
                let kind = if p["navigation"].is_string() { "Document" } else { "Other" };
                self.event(
                    "Fetch.requestPaused",
                    Some(&c),
                    json!({"requestId": id, "request": {"url": url}, "resourceType": kind, "frameId": frame}),
                );
            }
            // A request no tab made (a worker's): judged here, with no chat's folders.
            None => {
                let me = self.clone();
                let _ = std::thread::Builder::new().name("leeway-bidi-request".into()).spawn(move || {
                    let ok = match crate::sites::check(&url, &crate::sites::current(), &[]) {
                        crate::sites::Verdict::Allow => true,
                        crate::sites::Verdict::Block(_) => false,
                        crate::sites::Verdict::Resolve(host) => {
                            let port =
                                url::Url::parse(&url).ok().and_then(|u| u.port_or_known_default()).unwrap_or(443);
                            crate::sites::resolves_outside(&host, port)
                        }
                    };
                    let method = if ok { "network.continueRequest" } else { "network.failRequest" };
                    let _ = me.call(method, json!({"request": id}));
                });
            }
        }
    }

    /// A finished download goes where Chrome would have left it (the downloads folder, named by its id), then the
    /// browser hears it's done.
    fn on_download_end(&self, p: &Value) {
        let guid = p["navigation"].as_str().unwrap_or("").to_string();
        if p["status"] != "complete" {
            self.event(
                "Browser.downloadProgress",
                None,
                json!({"guid": guid, "state": "canceled", "receivedBytes": 0, "totalBytes": 0}),
            );
            return;
        }
        let Some(dir) = self.st().downloads_dir.clone() else { return };
        let Some(from) = p["filepath"].as_str().map(PathBuf::from) else { return };
        let to = dir.join(&guid);
        if std::fs::rename(&from, &to).is_err() && std::fs::copy(&from, &to).is_ok() {
            let _ = std::fs::remove_file(&from);
        }
        let size = std::fs::metadata(&to).map(|m| m.len()).unwrap_or(0);
        // Too big: the browser stops it and deletes the file.
        let state = if size > crate::browser::MAX_DOWNLOAD { "inProgress" } else { "completed" };
        self.event(
            "Browser.downloadProgress",
            None,
            json!({"guid": guid, "state": state, "receivedBytes": size, "totalBytes": size}),
        );
    }
}

/// A BiDi error as the acting tools say it when the element is gone.
fn gone(e: &str) -> String {
    if e.contains("no such node") || e.contains("stale") {
        "That element is gone from the page; read it again with browser_snapshot.".into()
    } else {
        e.to_string()
    }
}

/// A box (x, y, width, height) as CDP's quad: its four corners.
fn quad(r: &Value) -> Value {
    let (x, y, w, h) = (
        r[0].as_f64().unwrap_or(0.0),
        r[1].as_f64().unwrap_or(0.0),
        r[2].as_f64().unwrap_or(0.0),
        r[3].as_f64().unwrap_or(0.0),
    );
    json!([x, y, x + w, y, x + w, y + h, x, y + h])
}

/// BiDi's header list as CDP's object of names and values.
fn headers(list: &Value) -> Value {
    let mut out = Map::new();
    for h in list.as_array().into_iter().flatten() {
        if let (Some(name), Some(value)) = (h["name"].as_str(), h["value"]["value"].as_str()) {
            out.insert(name.to_string(), json!(value));
        }
    }
    Value::Object(out)
}

/// A value from the page (BiDi's remote value) as plain JSON, as CDP's `returnByValue` gives it: elements, functions
/// and the like as empty objects.
pub fn plain(v: &Value) -> Value {
    match v["type"].as_str().unwrap_or("") {
        "undefined" | "null" => Value::Null,
        "string" | "boolean" => v["value"].clone(),
        "number" => match &v["value"] {
            Value::Number(n) => Value::Number(n.clone()),
            // NaN, Infinity and -0 come as words.
            Value::String(s) if s == "-0" => json!(0),
            _ => Value::Null,
        },
        "bigint" => v["value"].clone(),
        "date" => v["value"].clone(),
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

/// Plain JSON as a value to hand a script (BiDi's local value).
pub fn local(v: &Value) -> Value {
    match v {
        Value::Null => json!({"type": "null"}),
        Value::Bool(b) => json!({"type": "boolean", "value": b}),
        Value::Number(n) => json!({"type": "number", "value": n}),
        Value::String(s) => json!({"type": "string", "value": s}),
        Value::Array(a) => json!({"type": "array", "value": a.iter().map(local).collect::<Vec<_>>()}),
        Value::Object(o) => {
            json!({"type": "object", "value": o.iter().map(|(k, v)| json!([k, local(v)])).collect::<Vec<_>>()})
        }
    }
}

/// A key's name (as Chrome and the panel give it) as WebDriver's key value.
pub fn key_value(name: &str) -> Option<String> {
    let special = match name {
        "Enter" => "\u{E007}",
        "Tab" => "\u{E004}",
        "Escape" => "\u{E00C}",
        "Backspace" => "\u{E003}",
        "Delete" => "\u{E017}",
        "Insert" => "\u{E016}",
        "Home" => "\u{E011}",
        "End" => "\u{E010}",
        "PageUp" => "\u{E00E}",
        "PageDown" => "\u{E00F}",
        "ArrowLeft" => "\u{E012}",
        "ArrowUp" => "\u{E013}",
        "ArrowRight" => "\u{E014}",
        "ArrowDown" => "\u{E015}",
        "Shift" => "\u{E008}",
        "Control" => "\u{E009}",
        "Alt" => "\u{E00A}",
        "Meta" => "\u{E03D}",
        _ => "",
    };
    if !special.is_empty() {
        return Some(special.to_string());
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=12).contains(n)) {
        return char::from_u32(0xE031 + n - 1).map(|c| c.to_string());
    }
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c.to_string()),
        _ => None,
    }
}

/// Scrolls the element to the middle of the view when it isn't in view.
const SCROLL_INTO_VIEW: &str = "function () {
  const r = this.getBoundingClientRect();
  if (r.top < 0 || r.left < 0 || r.bottom > innerHeight || r.right > innerWidth) this.scrollIntoView({ block: 'center', inline: 'center' });
}";

/// The element's boxes on the view, as [x, y, width, height].
const RECTS: &str = "function () { return [...this.getClientRects()].map((r) => [r.x, r.y, r.width, r.height]); }";

/// Focuses the element, and says so when it can't take focus (as Chrome's `DOM.focus` does).
const FOCUS: &str = "function () {
  this.focus();
  const a = document.activeElement;
  if (a !== this && !(a && this.contains(a))) throw new Error('not focusable');
}";

/// The element's tag and attributes, in CDP's shape.
const DESCRIBE: &str = "function () {
  const attributes = [];
  for (const a of this.attributes || []) attributes.push(a.name, a.value);
  return { nodeName: this.nodeName, localName: this.localName || '', attributes };
}";

/// Puts text where the focus is, as typing would.
const INSERT_TEXT: &str = "function (text) {
  const el = document.activeElement;
  if (!el || el === document.body) return false;
  if (document.execCommand && document.execCommand('insertText', false, text)) return true;
  if ('value' in el && typeof el.setRangeText === 'function') {
    try { el.setRangeText(text, el.selectionStart ?? el.value.length, el.selectionEnd ?? el.value.length, 'end'); } catch (e) { return false; }
    el.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: text }));
    return true;
  }
  return false;
}";

/// The page's outline, for the agent: one row per node, `[role, name, properties, child rows, element]`, and the
/// elements the rows name. Roles and names follow the ARIA rules for the elements people act on and read; what's
/// hidden is left out.
pub const OUTLINE: &str = r#"function () {
  const rows = [], els = [];
  const MAX = 20000;
  const SKIP = new Set(['script', 'style', 'noscript', 'template', 'head', 'meta', 'link', 'title', 'svg']);
  const INPUT = { button: 'button', submit: 'button', reset: 'button', image: 'button', checkbox: 'checkbox', radio: 'radio',
    range: 'slider', number: 'spinbutton', search: 'searchbox', email: 'textbox', tel: 'textbox', url: 'textbox', text: 'textbox',
    password: 'textbox', date: 'textbox', 'datetime-local': 'textbox', month: 'textbox', time: 'textbox', week: 'textbox', file: 'button', color: 'button' };
  const TAGS = { a: (e) => (e.hasAttribute('href') ? 'link' : 'generic'), button: () => 'button', select: (e) => (e.multiple || e.size > 1 ? 'listbox' : 'combobox'),
    option: () => 'option', textarea: () => 'textbox', img: (e) => (e.getAttribute('alt') === '' ? 'presentation' : 'img'),
    h1: () => 'heading', h2: () => 'heading', h3: () => 'heading', h4: () => 'heading', h5: () => 'heading', h6: () => 'heading',
    nav: () => 'navigation', main: () => 'main', header: () => 'banner', footer: () => 'contentinfo', aside: () => 'complementary',
    form: () => 'form', ul: () => 'list', ol: () => 'list', li: () => 'listitem', table: () => 'table', tr: () => 'row',
    td: () => 'cell', th: () => 'columnheader', dialog: () => 'dialog', summary: () => 'button', p: () => 'paragraph',
    label: () => 'generic', article: () => 'article', section: () => 'generic', fieldset: () => 'group', legend: () => 'generic',
    progress: () => 'progressbar', iframe: () => 'Iframe' };
  const FROM_CONTENT = new Set(['button', 'link', 'heading', 'option', 'tab', 'menuitem', 'menuitemcheckbox', 'menuitemradio', 'treeitem',
    'cell', 'columnheader', 'rowheader', 'switch', 'checkbox', 'radio', 'listitem', 'tooltip']);
  const text = (s) => (s || '').replace(/\s+/g, ' ').trim();
  const role = (e) => {
    const r = (e.getAttribute('role') || '').trim().split(/\s+/)[0];
    if (r) return r;
    const t = e.localName;
    if (t === 'input') return e.type === 'hidden' ? '' : INPUT[e.type] || 'textbox';
    if (e.isContentEditable && !(e.parentElement && e.parentElement.isContentEditable)) return 'textbox';
    return TAGS[t] ? TAGS[t](e) : 'generic';
  };
  const hidden = (e) => {
    if (e.hidden || e.getAttribute('aria-hidden') === 'true') return true;
    const s = getComputedStyle(e);
    return s.display === 'none' || s.visibility === 'hidden' || s.visibility === 'collapse';
  };
  const name = (e, r) => {
    const by = e.getAttribute('aria-labelledby');
    if (by) {
      const t = text(by.split(/\s+/).map((id) => { const l = document.getElementById(id); return l ? l.textContent : ''; }).join(' '));
      if (t) return t;
    }
    const aria = text(e.getAttribute('aria-label'));
    if (aria) return aria;
    const t = e.localName;
    if (t === 'input' || t === 'textarea' || t === 'select') {
      if (t === 'input' && ['button', 'submit', 'reset'].includes(e.type)) return text(e.value) || (e.type === 'submit' ? 'Submit' : e.type === 'reset' ? 'Reset' : '');
      if (t === 'input' && e.type === 'image') return text(e.alt);
      const l = e.labels && e.labels[0];
      if (l) return text(l.textContent);
      return text(e.getAttribute('placeholder')) || text(e.title);
    }
    if (t === 'img') return text(e.alt) || text(e.title);
    if (t === 'fieldset') { const g = e.querySelector('legend'); if (g) return text(g.textContent); }
    if (FROM_CONTENT.has(r)) return text(e.innerText || e.textContent).slice(0, 400) || text(e.title);
    return text(e.title);
  };
  const props = (e, r) => {
    const p = {};
    const lvl = /^h([1-6])$/.exec(e.localName);
    if (r === 'heading') p.level = Number(e.getAttribute('aria-level')) || (lvl ? Number(lvl[1]) : 2);
    if (r === 'link' && e.href) p.url = e.href;
    if ('checked' in e && (e.type === 'checkbox' || e.type === 'radio')) p.checked = e.indeterminate ? 'mixed' : e.checked;
    else if (e.hasAttribute('aria-checked')) p.checked = e.getAttribute('aria-checked');
    if (e.hasAttribute('aria-pressed')) p.pressed = e.getAttribute('aria-pressed');
    if (e.hasAttribute('aria-expanded')) p.expanded = e.getAttribute('aria-expanded') === 'true';
    else if (e.localName === 'details') p.expanded = e.open;
    if (e.localName === 'option') p.selected = e.selected;
    else if (e.hasAttribute('aria-selected')) p.selected = e.getAttribute('aria-selected') === 'true';
    if (e.disabled || e.getAttribute('aria-disabled') === 'true') p.disabled = true;
    if (e.required || e.getAttribute('aria-required') === 'true') p.required = true;
    if (e.readOnly) p.readonly = true;
    if (e === document.activeElement) p.focused = true;
    if (['textbox', 'searchbox', 'spinbutton', 'combobox', 'slider'].includes(r)) {
      if (e.localName === 'select') p.value = text(e.selectedOptions[0] ? e.selectedOptions[0].label : '');
      else if ('value' in e && e.type !== 'password') p.value = String(e.value).slice(0, 400);
      else if (e.isContentEditable) p.value = text(e.innerText).slice(0, 400);
    }
    return p;
  };
  const add = (r, n, p, el, parent) => {
    const i = rows.length;
    rows.push([r, n, p, [], el ? els.push(el) - 1 : -1]);
    if (parent >= 0) rows[parent][3].push(i);
    return i;
  };
  const walk = (node, parent) => {
    for (const c of node.childNodes) {
      if (rows.length > MAX) return;
      if (c.nodeType === 3) {
        const t = text(c.data);
        if (t) add('StaticText', t, {}, null, parent);
        continue;
      }
      if (c.nodeType !== 1 || SKIP.has(c.localName) || hidden(c)) continue;
      const r = role(c);
      if (!r) continue;
      const i = add(r, name(c, r), props(c, r), c, parent);
      if (c.shadowRoot) walk(c.shadowRoot, i);
      if (!['textbox', 'searchbox', 'combobox', 'listbox'].includes(r) || c.localName === 'select') walk(c, i);
    }
  };
  const root = add('RootWebArea', document.title, {}, null, -1);
  if (document.body) walk(document.body, root);
  return [rows, els];
}"#;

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
        assert_eq!(
            local(&json!(["a", {"k": 2}])),
            json!({"type": "array", "value": [
                {"type": "string", "value": "a"},
                {"type": "object", "value": [["k", {"type": "number", "value": 2}]]},
            ]})
        );
    }

    #[test]
    fn keys_become_webdriver_values() {
        assert_eq!(key_value("Enter").as_deref(), Some("\u{E007}"));
        assert_eq!(key_value("F5").as_deref(), Some("\u{E035}"));
        assert_eq!(key_value("a").as_deref(), Some("a"));
        assert_eq!(key_value(" ").as_deref(), Some(" "));
        assert_eq!(key_value("Unidentified"), None);
    }

    /// A pretend Firefox: a BiDi server on a port that answers the commands the bridge sends and sends events as
    /// Firefox would. Every command it gets is kept.
    fn fake_firefox() -> (u16, Arc<Mutex<Vec<Value>>>) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let got = Arc::new(Mutex::new(Vec::new()));
        let kept = got.clone();
        std::thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let w = Arc::new(Mutex::new(s));
            let mut key = String::new();
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(v) = line.strip_prefix("Sec-WebSocket-Key:") {
                    key = v.trim().to_string();
                }
            }
            write!(w.lock().unwrap(), "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n", crate::ws::accept_for(&key)).unwrap();
            let send = |v: Value| {
                let b = v.to_string().into_bytes();
                let mut f = vec![0x81u8];
                if b.len() < 126 {
                    f.push(b.len() as u8);
                } else {
                    f.push(126);
                    f.extend_from_slice(&(b.len() as u16).to_be_bytes());
                }
                f.extend_from_slice(&b);
                w.lock().unwrap().write_all(&f).unwrap();
            };
            while let Ok((_, op, msg)) = crate::ws::read_frame(&mut r) {
                if op != 1 {
                    continue;
                }
                let v: Value = serde_json::from_slice(&msg).unwrap();
                kept.lock().unwrap().push(v.clone());
                let result = match v["method"].as_str().unwrap() {
                    "session.new" => json!({"sessionId": "s", "capabilities": {"browserVersion": "133.0"}}),
                    "browsingContext.create" => {
                        send(
                            json!({"type": "event", "method": "browsingContext.contextCreated", "params": {"context": "C1", "url": "about:blank", "parent": null, "children": []}}),
                        );
                        json!({"context": "C1"})
                    }
                    "browsingContext.navigate" => {
                        send(json!({"type": "event", "method": "network.beforeRequestSent", "params": {
                            "context": "C1", "isBlocked": true, "navigation": "N1",
                            "request": {"request": "R1", "url": v["params"]["url"], "method": "GET", "headers": []},
                        }}));
                        json!({"navigation": "N1", "url": v["params"]["url"]})
                    }
                    "script.evaluate" => json!({"type": "success", "result": {"type": "number", "value": 42}}),
                    "script.callFunction" => json!({"type": "success", "result": {"type": "array", "value": [
                        {"type": "array", "value": [
                            {"type": "array", "value": [{"type": "string", "value": "RootWebArea"}, {"type": "string", "value": "Shop"}, {"type": "object", "value": []}, {"type": "array", "value": [{"type": "number", "value": 1}]}, {"type": "number", "value": -1}]},
                            {"type": "array", "value": [{"type": "string", "value": "button"}, {"type": "string", "value": "Buy"}, {"type": "object", "value": []}, {"type": "array", "value": []}, {"type": "number", "value": 0}]},
                        ]},
                        {"type": "array", "value": [{"type": "node", "sharedId": "S-buy"}]},
                    ]}}),
                    _ => json!({}),
                };
                send(json!({"type": "success", "id": v["id"], "result": result}));
            }
        });
        (port, got)
    }

    #[test]
    fn the_bridge_answers_the_browser_in_cdp_with_bidi() {
        let (port, got) = fake_firefox();
        let (tx, rx) = connect(port).unwrap();
        let events = Arc::new(Mutex::new(Vec::<Event>::new()));
        let seen = events.clone();
        let conn =
            Conn::start(Box::new(tx), Box::new(rx), Box::new(move |e| seen.lock().unwrap().push(e)), Box::new(|| {}));
        let sent = |m: &str| got.lock().unwrap().iter().filter(|v| v["method"] == m).cloned().collect::<Vec<_>>();
        // Every request waits for the site list.
        assert_eq!(sent("network.addIntercept")[0]["params"]["phases"], json!(["beforeRequestSent"]));

        assert_eq!(conn.call(None, "Browser.getVersion", json!({})).unwrap()["product"], "Firefox/133.0");
        assert_eq!(conn.call(None, "Target.createTarget", json!({"url": "about:blank"})).unwrap()["targetId"], "C1");
        let nav = conn.call(Some("C1"), "Page.navigate", json!({"url": "https://shop.test/"})).unwrap();
        assert_eq!(nav["loaderId"], "N1");
        assert_eq!(
            sent("browsingContext.navigate")[0]["params"],
            json!({"context": "C1", "url": "https://shop.test/", "wait": "none"})
        );
        assert_eq!(
            conn.call(Some("C1"), "Runtime.evaluate", json!({"expression": "6*7"})).unwrap()["result"]["value"],
            42
        );

        // The outline reads as Chrome's would, with refs the acting tools reach.
        let tree = conn.call(Some("C1"), "Accessibility.getFullAXTree", json!({})).unwrap();
        let (out, refs) = crate::snapshot::render(tree["nodes"].as_array().unwrap());
        assert_eq!(out, "- button \"Buy\" [ref=e1]\n");
        assert_eq!(
            conn.call(Some("C1"), "DOM.resolveNode", json!({"backendNodeId": refs[0].backend_node})).unwrap()["object"]
                ["objectId"],
            "S-buy"
        );

        conn.call(
            Some("C1"),
            "Input.dispatchMouseEvent",
            json!({"type": "mousePressed", "x": 10.4, "y": 20.6, "button": "left", "clickCount": 1}),
        )
        .unwrap();
        let acts = &sent("input.performActions")[0]["params"];
        assert_eq!(acts["context"], "C1");
        assert_eq!(
            acts["actions"][0]["actions"],
            json!([{"type": "pointerMove", "x": 10, "y": 21, "origin": "viewport", "duration": 0}, {"type": "pointerDown", "button": 0}])
        );

        conn.call(Some("C1"), "Fetch.failRequest", json!({"requestId": "R1", "errorReason": "BlockedByClient"}))
            .unwrap();
        assert_eq!(sent("network.failRequest")[0]["params"], json!({"request": "R1"}));
        let evs = events.lock().unwrap();
        let attached = evs.iter().find(|e| e.method == "Target.attachedToTarget").expect("the tab attached");
        assert_eq!(attached.params["sessionId"], "C1");
        let paused =
            evs.iter().find(|e| e.method == "Fetch.requestPaused").expect("the request waits for the site list");
        assert_eq!(paused.session.as_deref(), Some("C1"));
        assert_eq!(paused.params["resourceType"], "Document");
        assert_eq!(paused.params["request"]["url"], "https://shop.test/");
    }

    #[test]
    fn boxes_become_quads_and_headers_an_object() {
        assert_eq!(quad(&json!([10.0, 20.0, 100.0, 40.0])), json!([10.0, 20.0, 110.0, 20.0, 110.0, 60.0, 10.0, 60.0]));
        assert_eq!(
            headers(&json!([{"name": "Content-Type", "value": {"type": "string", "value": "text/html"}}])),
            json!({"Content-Type": "text/html"})
        );
    }
}
