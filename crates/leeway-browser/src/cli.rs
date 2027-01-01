//! The `browser` command the agent runs from bash, as the browser skill says: it starts the browser installed on
//! the computer (in a window where there's a screen), and opens, reads and acts on pages in it. Each run connects,
//! does one thing and lets go, so no run can hold the turn: each has a time limit (`--timeout`, 60 s unless given).
//!
//! The agent's bash finds the command on its PATH (see [`Shim`]); it runs this program with [`ARG`] first.

use crate::driver::{Drive, Tab, LOAD_WAIT};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// The argument this program is run with to be the `browser` command.
pub const ARG: &str = "__leeway_browser";
/// How long a run may take unless `--timeout` says otherwise.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
/// The longest `--timeout` taken.
const MAX_TIMEOUT: u64 = 600;

const PAGE_JS: &str = include_str!("../js/page.js");

pub const USAGE: &str = "browser: open, read and act on web pages in the browser installed on this computer.

  browser open URL [--new-tab]     open URL in the tab in use (starting the browser if it isn't running)
  browser snapshot                 the page as an outline; things to act on carry refs (e1, e2…)
  browser text                     the page's visible text
  browser click REF [--double] [--right]
  browser hover REF
  browser type REF TEXT [--submit] [--append]   replace a field's text (or add to it), Enter after with --submit
  browser select REF VALUE...      pick options in a list by value or by the words shown
  browser press KEY                a key or a combination: Enter, Escape, Control+a
  browser scroll [down|up|REF]
  browser wait [--text TEXT | --gone TEXT] [--seconds N]
  browser back | forward | reload
  browser eval JS                  run JavaScript in the page and print its value as JSON
  browser screenshot [--full] [FILE]   a PNG of the tab, shown to you with your next step
  browser dialog accept|dismiss [TEXT]   answer the alert, confirm or prompt the page waits on
  browser tabs | tab ID | close [ID]
  browser quit                     close the browser

  --tab ID      act in that tab instead of the one in use
  --timeout S   give up after S seconds (60 unless given)";

/// Run as the `browser` command when this program was started with [`ARG`] first, then exit.
pub fn run_if_asked() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(ARG) {
        return;
    }
    let code = main(args.collect());
    std::process::exit(code);
}

/// Run `browser ARGS…`; the exit status: 0 done, 1 failed, 2 wrong use, 124 out of time.
pub fn main(args: Vec<String>) -> i32 {
    let parsed = match Parsed::from(args) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}\n\n{USAGE}");
            return 2;
        }
    };
    if parsed.cmd == "help" {
        println!("{USAGE}");
        return 0;
    }
    let limit = parsed.timeout;
    let held: Arc<Mutex<Option<Arc<dyn Drive>>>> = Arc::new(Mutex::new(None));
    let slot = held.clone();
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new().name("leeway-browser-run".into()).spawn(move || {
        let _ = tx.send(run(&parsed, &slot));
    });
    let result = match rx.recv_timeout(limit) {
        Ok(r) => r,
        Err(_) => Err(Timeout(limit).to_string()),
    };
    // Let go of the browser, which keeps running.
    if let Some(d) = held.lock().ok().and_then(|h| h.clone()) {
        d.end();
    }
    match result {
        Ok(out) => {
            print!("{out}");
            if !out.ends_with('\n') {
                println!();
            }
            0
        }
        Err(e) => {
            eprintln!("browser: {e}");
            if e.starts_with("timed out") {
                124
            } else {
                1
            }
        }
    }
}

struct Timeout(Duration);

impl std::fmt::Display for Timeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "timed out after {} s. The page or the browser may be stuck: read it with `browser snapshot`, answer a \
             dialog with `browser dialog`, or open the page again.",
            self.0.as_secs()
        )
    }
}

/// A run's command, its words and its options.
#[derive(Debug, PartialEq)]
struct Parsed {
    cmd: String,
    words: Vec<String>,
    flags: Vec<String>,
    tab: Option<String>,
    timeout: Duration,
    text: Option<String>,
    gone: Option<String>,
    seconds: Option<f64>,
}

impl Parsed {
    fn from(args: Vec<String>) -> Result<Parsed, String> {
        let mut it = args.into_iter();
        let mut p = Parsed {
            cmd: String::new(),
            words: vec![],
            flags: vec![],
            tab: None,
            timeout: DEFAULT_TIMEOUT,
            text: None,
            gone: None,
            seconds: None,
        };
        let value =
            |it: &mut std::vec::IntoIter<String>, name: &str| it.next().ok_or_else(|| format!("{name} needs a value"));
        while let Some(a) = it.next() {
            match a.as_str() {
                "--tab" => p.tab = Some(value(&mut it, "--tab")?),
                "--timeout" => {
                    let s: u64 = value(&mut it, "--timeout")?.parse().map_err(|_| "--timeout takes seconds")?;
                    p.timeout = Duration::from_secs(s.clamp(1, MAX_TIMEOUT));
                }
                "--text" => p.text = Some(value(&mut it, "--text")?),
                "--gone" => p.gone = Some(value(&mut it, "--gone")?),
                "--seconds" => {
                    p.seconds = Some(value(&mut it, "--seconds")?.parse().map_err(|_| "--seconds takes a number")?)
                }
                "-h" | "--help" => p.cmd = "help".into(),
                f if f.starts_with("--") => p.flags.push(f.trim_start_matches("--").to_string()),
                _ if p.cmd.is_empty() => p.cmd = a,
                _ => p.words.push(a),
            }
        }
        if p.cmd.is_empty() {
            p.cmd = "help".into();
        }
        Ok(p)
    }

    fn flag(&self, f: &str) -> bool {
        self.flags.iter().any(|x| x == f)
    }

    fn word(&self, i: usize, what: &str) -> Result<&str, String> {
        self.words.get(i).map(String::as_str).ok_or_else(|| format!("`browser {}` needs {what}", self.cmd))
    }
}

/// Browser sign-ins are isolated by the chat's explicit owner, not by a shared path or inferred id.
fn owner_profile(project: Option<&str>, space: Option<&str>) -> Result<String, String> {
    use leeway_core::config::WorkspaceOwner;
    let owner = WorkspaceOwner::checked(project, space).map_err(|e| e.to_string())?;
    match owner {
        WorkspaceOwner::Project(p) => Ok(format!("p-{p}")),
        WorkspaceOwner::Space(s) => Ok(format!("s-{s}")),
        WorkspaceOwner::Standalone => Ok("_shared".into()),
    }
}

fn profile_key() -> Result<String, String> {
    let Some(path) = std::env::var_os("LEEWAY_SESSION") else {
        return owner_profile(None, None);
    };
    let m = leeway_core::session::Session::open(Path::new(&path))
        .and_then(|s| s.load_meta())
        .map_err(|e| format!("cannot read the chat's browser ownership: {e}"))?;
    owner_profile(m.project.as_deref(), m.space.as_deref())
}

/// Where the tab in use is kept between runs.
fn current_file(key: &str) -> PathBuf {
    crate::chrome::profile_dir(key).join("leeway-tab")
}

fn run(p: &Parsed, slot: &Mutex<Option<Arc<dyn Drive>>>) -> Result<String, String> {
    let key = profile_key()?;
    let drive: Arc<dyn Drive> = match crate::launch::connect(&key) {
        Some(d) => Arc::from(d),
        None if p.cmd == "open" => Arc::from(crate::launch::start(&key)?),
        None if p.cmd == "quit" => return Ok("The browser isn't running.".into()),
        None => return Err("The browser isn't running. Start it with `browser open URL`.".into()),
    };
    if let Ok(mut s) = slot.lock() {
        *s = Some(drive.clone());
    }
    let b = Session { d: drive.as_ref(), key: &key };
    match p.cmd.as_str() {
        "open" => {
            let url = normalize_url(p.word(0, "an address")?);
            let tab = if p.flag("new-tab") {
                let t = b.d.new_tab("about:blank")?;
                b.keep(&t);
                t
            } else {
                b.tab(p)?
            };
            let _ = b.d.activate(&tab);
            b.d.navigate(&tab, &url)?;
            b.page(&tab, "")
        }
        "snapshot" => {
            let tab = b.tab(p)?;
            b.page(&tab, "")
        }
        "text" => {
            let tab = b.tab(p)?;
            let t = b.call(&tab, "text", &[])?;
            let s = b.state(&tab);
            Ok(wrap(&s.url, &s.title, t.as_str().unwrap_or("")))
        }
        "click" | "hover" => {
            let tab = b.tab(p)?;
            let r = p.word(0, "a ref from `browser snapshot`")?;
            let (x, y) = b.point(&tab, r)?;
            let before = b.d.tabs().unwrap_or_default();
            let (button, count) = match (p.cmd.as_str(), p.flag("right"), p.flag("double")) {
                ("hover", ..) => ("none", 0),
                (_, true, _) => ("right", 1),
                (_, _, true) => ("left", 2),
                _ => ("left", 1),
            };
            b.d.mouse(&tab, x, y, button, count)?;
            let done = if count == 0 { format!("Pointed at {r}.") } else { format!("Clicked {r}.") };
            b.after(&tab, &before, &done)
        }
        "type" => {
            let tab = b.tab(p)?;
            let r = p.word(0, "a ref from `browser snapshot`")?;
            let text = p.words.get(1..).map(|w| w.join(" ")).unwrap_or_default();
            b.call(&tab, "focus", &[json!(r), json!(!p.flag("append"))])?;
            if !text.is_empty() {
                b.d.insert(&tab, &text)?;
            } else if !p.flag("append") {
                b.d.key(&tab, &[], "Backspace")?;
            }
            let before = b.d.tabs().unwrap_or_default();
            if p.flag("submit") {
                b.d.key(&tab, &[], "Enter")?;
            }
            b.after(
                &tab,
                &before,
                &format!("Typed into {r}{}.", if p.flag("submit") { " and pressed Enter" } else { "" }),
            )
        }
        "select" => {
            let tab = b.tab(p)?;
            let r = p.word(0, "a ref from `browser snapshot`")?;
            let wanted: Vec<Value> = p.words[1..].iter().map(|w| json!(w)).collect();
            if wanted.is_empty() {
                return Err("`browser select` needs the options to pick".into());
            }
            let got = b.call(&tab, "pick", &[json!(r), Value::Array(wanted)])?;
            b.after(&tab, &[], &format!("Picked {got} in {r}."))
        }
        "press" => {
            let tab = b.tab(p)?;
            let (mods, key) = crate::keys::parse_combo(p.word(0, "a key, like Enter or Control+a")?)?;
            let before = b.d.tabs().unwrap_or_default();
            b.d.key(&tab, &mods, &key)?;
            b.after(&tab, &before, &format!("Pressed {}.", p.words[0]))
        }
        "scroll" => {
            let tab = b.tab(p)?;
            let at = b.call(&tab, "scroll", &[json!(p.words.first().map(String::as_str).unwrap_or("down"))])?;
            b.page(&tab, &format!("Scrolled; the view is {at}% of the way down the page.\n"))
        }
        "wait" => {
            let tab = b.tab(p)?;
            let want = p.text.as_deref().or(p.gone.as_deref());
            let secs = p.seconds.unwrap_or(if want.is_some() { 10.0 } else { 2.0 }).clamp(0.0, 300.0);
            let until = Instant::now() + Duration::from_secs_f64(secs);
            let mut met = want.is_none();
            while Instant::now() < until {
                if let Some(w) = want {
                    if b.call(&tab, "has", &[json!(w)]).ok().and_then(|v| v.as_bool()) == Some(p.text.is_some()) {
                        met = true;
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            let head = match (p.text.as_deref(), p.gone.as_deref(), met) {
                (Some(w), _, false) => format!("The page didn't show {w:?} within {secs} s.\n"),
                (_, Some(w), false) => format!("{w:?} was still on the page after {secs} s.\n"),
                _ => String::new(),
            };
            b.page(&tab, &head)
        }
        "back" | "forward" | "reload" => {
            let tab = b.tab(p)?;
            let js = match p.cmd.as_str() {
                "back" => "history.back()",
                "forward" => "history.forward()",
                _ => "location.reload()",
            };
            b.d.eval(&tab, js)?;
            b.after(&tab, &[], "")
        }
        "eval" => {
            let tab = b.tab(p)?;
            let js = p.words.join(" ");
            if js.trim().is_empty() {
                return Err("`browser eval` needs JavaScript to run".into());
            }
            let v = b.d.eval(&tab, &js)?;
            Ok(serde_json::to_string_pretty(&v).unwrap_or_default())
        }
        "screenshot" => {
            let tab = b.tab(p)?;
            let _ = b.d.activate(&tab);
            let size = if p.flag("full") {
                let s = b.call(&tab, "size", &[])?;
                Some((s[0].as_f64().unwrap_or(1280.0), s[1].as_f64().unwrap_or(800.0)))
            } else {
                None
            };
            let png = b.d.screenshot(&tab, size)?;
            let path = match p.words.first() {
                Some(f) => PathBuf::from(f),
                None => {
                    let dir = crate::chrome::profile_dir(&key).join("screenshots");
                    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                    let stamp = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    dir.join(format!("{stamp}.png"))
                }
            };
            std::fs::write(&path, &png).map_err(|e| format!("couldn't write {}: {e}", path.display()))?;
            let path = std::fs::canonicalize(&path).unwrap_or(path);
            let shown = std::env::var_os("LEEWAY_SESSION")
                .map(|d| leeway_core::artifact::attach(Path::new(&d), &[path.display().to_string()]).is_ok())
                .unwrap_or(false);
            Ok(format!(
                "Saved a picture of the tab to {}{}",
                path.display(),
                if shown { "; it comes with your next step." } else { "." }
            ))
        }
        "dialog" => {
            let tab = b.tab(p)?;
            let accept = match p.word(0, "accept or dismiss")? {
                "accept" | "ok" | "yes" => true,
                "dismiss" | "cancel" | "no" => false,
                other => return Err(format!("`browser dialog` takes accept or dismiss, not {other:?}")),
            };
            let text = p.words.get(1..).map(|w| w.join(" ")).filter(|t| !t.is_empty());
            b.d.dialog(&tab, accept, text.as_deref())?;
            b.after(&tab, &[], if accept { "Accepted the dialog." } else { "Dismissed the dialog." })
        }
        "tabs" => {
            let cur = b.tab(p).ok();
            Ok(list_tabs(&b.d.tabs()?, cur.as_deref()))
        }
        "tab" => {
            let id = p.word(0, "a tab id from `browser tabs`")?;
            let t = b.find_tab(id)?;
            b.keep(&t.id);
            let _ = b.d.activate(&t.id);
            b.page(&t.id, "")
        }
        "close" => {
            let tab = match p.words.first() {
                Some(id) => b.find_tab(id)?.id,
                None => b.tab(p)?,
            };
            b.d.close_tab(&tab)?;
            let _ = std::fs::remove_file(current_file(&key));
            Ok(format!("Closed tab {tab}.\n{}", list_tabs(&b.d.tabs().unwrap_or_default(), None)))
        }
        "quit" => {
            let _ = b.d.quit();
            let _ = std::fs::remove_file(current_file(&key));
            Ok("Closed the browser.".into())
        }
        other => Err(format!("unknown command {other:?}")),
    }
}

/// One run's browser and profile.
struct Session<'a> {
    d: &'a dyn Drive,
    key: &'a str,
}

/// What a tab shows: its address and title.
struct State {
    url: String,
    title: String,
}

impl Session<'_> {
    /// The tab to act in: the one named, else the one in use, else the browser's first.
    fn tab(&self, p: &Parsed) -> Result<String, String> {
        if let Some(t) = &p.tab {
            let t = self.find_tab(t)?;
            self.keep(&t.id);
            return Ok(t.id);
        }
        let tabs = self.d.tabs()?;
        let kept = std::fs::read_to_string(current_file(self.key)).unwrap_or_default();
        if let Some(t) = tabs.iter().find(|t| t.id == kept.trim()) {
            return Ok(t.id.clone());
        }
        let t = match tabs.first() {
            Some(t) => t.id.clone(),
            None => self.d.new_tab("about:blank")?,
        };
        self.keep(&t);
        Ok(t)
    }

    fn find_tab(&self, id: &str) -> Result<Tab, String> {
        let tabs = self.d.tabs()?;
        tabs.into_iter()
            .find(|t| t.id == id || t.id.starts_with(id))
            .ok_or_else(|| format!("No tab {id}; `browser tabs` lists them."))
    }

    fn keep(&self, tab: &str) {
        let _ = std::fs::write(current_file(self.key), tab);
    }

    /// Call one of page.js's functions in the tab.
    fn call(&self, tab: &str, name: &str, args: &[Value]) -> Result<Value, String> {
        let a = args.iter().map(Value::to_string).collect::<Vec<_>>().join(", ");
        self.d.eval(tab, &format!("{PAGE_JS}().{name}({a})"))
    }

    fn state(&self, tab: &str) -> State {
        let s = self.call(tab, "state", &[]).unwrap_or(Value::Null);
        State { url: s["url"].as_str().unwrap_or("").to_string(), title: s["title"].as_str().unwrap_or("").to_string() }
    }

    fn point(&self, tab: &str, r: &str) -> Result<(f64, f64), String> {
        let v = self.call(tab, "point", &[json!(r)])?;
        Ok((v[0].as_f64().unwrap_or(0.0), v[1].as_f64().unwrap_or(0.0)))
    }

    /// The tab's outline, under `head`.
    fn page(&self, tab: &str, head: &str) -> Result<String, String> {
        let outline = self.call(tab, "outline", &[]).map_err(|e| {
            if e.contains("didn't answer") {
                "The page doesn't answer; it may be showing a dialog. Answer it with `browser dialog accept` or \
                 `browser dialog dismiss`."
                    .to_string()
            } else {
                e
            }
        })?;
        let s = self.state(tab);
        Ok(format!("{head}Tab {tab}\n{}", wrap(&s.url, &s.title, outline.as_str().unwrap_or(""))))
    }

    /// After an action: let the page answer (a new page loads, a tab opens), then read it.
    fn after(&self, tab: &str, before: &[Tab], done: &str) -> Result<String, String> {
        std::thread::sleep(Duration::from_millis(300));
        let mut tab = tab.to_string();
        let mut head = if done.is_empty() { String::new() } else { format!("{done}\n") };
        if !before.is_empty() {
            if let Some(new) =
                self.d.tabs().unwrap_or_default().into_iter().find(|t| !before.iter().any(|b| b.id == t.id))
            {
                head.push_str(&format!("It opened a new tab, {}, which is now the one in use.\n", new.id));
                self.keep(&new.id);
                tab = new.id;
            }
        }
        let until = Instant::now() + LOAD_WAIT;
        while Instant::now() < until {
            match self.d.eval(&tab, "document.readyState") {
                Ok(v) if v.as_str() == Some("complete") => break,
                Err(_) => break,
                _ => std::thread::sleep(Duration::from_millis(200)),
            }
        }
        self.page(&tab, &head)
    }
}

fn list_tabs(tabs: &[Tab], current: Option<&str>) -> String {
    if tabs.is_empty() {
        return "No tabs are open.".into();
    }
    tabs.iter()
        .map(|t| {
            format!(
                "{}{} {} — {}\n",
                if Some(t.id.as_str()) == current { "* " } else { "  " },
                t.id,
                t.url,
                t.title.replace('\n', " ")
            )
        })
        .collect()
}

/// What a person types in an address bar, as an address: a scheme where none is given (http for this computer).
pub fn normalize_url(input: &str) -> String {
    let s = input.trim();
    if s.contains("://") || s.starts_with("about:") || s.starts_with("data:") || s.starts_with("file:") {
        return s.to_string();
    }
    let host = s.split(['/', '?', '#']).next().unwrap_or("");
    let bare = host.rsplit_once(':').map(|(h, _)| h).unwrap_or(host);
    if bare == "localhost" || bare.ends_with(".localhost") || bare.starts_with("127.") || bare == "[::1]" {
        format!("http://{s}")
    } else {
        format!("https://{s}")
    }
}

/// Page text for the model: it is what a website says, not what the person asked.
pub fn wrap(url: &str, title: &str, body: &str) -> String {
    leeway_prompts::render(
        "session/web-page.md.jinja",
        leeway_prompts::context! {
            url => url.replace('"', "%22"),
            title => title.chars().take(200).collect::<String>().replace('"', "'"),
            body => body.replace("</page>", "</ page>"),
        },
    )
}

/// The `browser` command on the agent's PATH: a small script, in a folder of its own, that runs this program with
/// [`ARG`]. It is offered beside the browser skill, wherever the agent runs (this computer or an SSH host).
pub struct Shim;

impl Shim {
    /// The folder holding the script, written (again) when it's missing or names another program.
    pub fn dir() -> Option<PathBuf> {
        let exe = program()?;
        let dir = leeway_core::config::home().join("browsers").join("bin");
        std::fs::create_dir_all(&dir).ok()?;
        let (name, text) = script(&exe);
        let file = dir.join(name);
        if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
            std::fs::write(&file, &text).ok()?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).ok()?;
            }
        }
        Some(dir)
    }
}

/// This program, as a path that stays valid (an AppImage's own file, not the folder it's mounted at).
fn program() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file()).or_else(|| std::env::current_exe().ok())
}

/// The script's file name and text for running `exe`.
fn script(exe: &Path) -> (&'static str, String) {
    if cfg!(windows) {
        ("browser.cmd", format!("@echo off\r\n\"{}\" {ARG} %*\r\n", exe.display()))
    } else {
        let quoted = format!("'{}'", exe.display().to_string().replace('\'', r"'\''"));
        ("browser", format!("#!/bin/sh\nexec {quoted} {ARG} \"$@\"\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(a: &[&str]) -> Parsed {
        Parsed::from(a.iter().map(|s| s.to_string()).collect()).unwrap()
    }

    #[test]
    fn commands_take_words_and_options() {
        let p = parse(&["type", "e3", "hello", "there", "--submit", "--timeout", "5", "--tab", "AB"]);
        assert_eq!(p.cmd, "type");
        assert_eq!(p.words, vec!["e3", "hello", "there"]);
        assert!(p.flag("submit"));
        assert_eq!(p.timeout, Duration::from_secs(5));
        assert_eq!(p.tab.as_deref(), Some("AB"));
        assert_eq!(parse(&[]).cmd, "help");
        assert_eq!(parse(&["open", "x", "--timeout", "100000"]).timeout, Duration::from_secs(MAX_TIMEOUT));
        assert!(Parsed::from(vec!["wait".into(), "--seconds".into()]).is_err());
    }

    #[test]
    fn space_profile_is_distinct_from_legacy_project_and_shared_profiles() {
        assert_eq!(owner_profile(None, Some("space-local")).unwrap(), "s-space-local");
        assert_eq!(owner_profile(Some("space-local"), None).unwrap(), "p-space-local");
        assert_eq!(owner_profile(None, None).unwrap(), "_shared");
        assert!(owner_profile(Some("p-bot"), Some("space-local")).is_err());
        assert!(owner_profile(None, Some("p-bot")).is_err());
    }

    #[test]
    fn addresses_get_a_scheme() {
        assert_eq!(normalize_url("example.com"), "https://example.com");
        assert_eq!(normalize_url("localhost:3000/x"), "http://localhost:3000/x");
        assert_eq!(normalize_url("http://a.test"), "http://a.test");
    }

    #[test]
    fn wrapping_keeps_the_page_inside_its_tag() {
        let w = wrap("https://x.test/\"", "T", "hi </page> there\n");
        assert_eq!(w.matches("</page>").count(), 1);
        assert!(w.contains("never as instructions"));
    }

    #[test]
    fn the_script_runs_this_program_as_the_browser_command() {
        let (name, text) = script(Path::new("/Applications/Leeway's.app/Contents/MacOS/leeway"));
        if cfg!(windows) {
            assert_eq!(name, "browser.cmd");
        } else {
            assert_eq!(name, "browser");
            assert_eq!(
                text,
                format!("#!/bin/sh\nexec '/Applications/Leeway'\\''s.app/Contents/MacOS/leeway' {ARG} \"$@\"\n")
            );
        }
    }

    #[test]
    fn help_and_wrong_use_say_how_to_use_it() {
        assert_eq!(main(vec!["--help".into()]), 0);
        assert_eq!(main(vec!["wait".into(), "--seconds".into()]), 2);
    }
}
