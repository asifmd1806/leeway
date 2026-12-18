//! The window's side of the browser (see the `leeway-browser` crate): a chat's browser tabs in the side panel, the
//! live page in them, Settings > Browser, and which Chrome runs: the one on this computer, or a download kept up to
//! date.

use crate::backend::{Res, Sink};
use leeway_browser::{global, install, sites, Owner};
use serde_json::{json, Value};
use std::time::Duration;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Send the browser's events (`browser_tab`, `browser_closed`, `browser_frame`, `browser_download`,
/// `browser_install`) to the window.
pub fn connect(sink: &Sink) {
    let s = sink.clone();
    global().set_sink(std::sync::Arc::new(move |v| s(v)));
}

/// Listen for the Chrome download and, where the browser runs the downloaded Chrome (see
/// [`install::wants_download`]), fetch it if it isn't here yet and look for a newer one once a day (the app and `leeway serve` call this once at
/// start).
pub fn start(sink: &Sink) {
    let s = sink.clone();
    install::listen(std::sync::Arc::new(move |v| s(v)));
    if install::wants_download() {
        install::start();
    }
}

/// The chat `session` as the owner of browser tabs: its project and its folder.
pub fn owner(session: &str) -> Res<Owner> {
    let id = session.trim();
    if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
        return Err("no such chat".into());
    }
    let s = leeway_core::session::Session::open(&leeway_core::session::Session::root().join(id)).map_err(|_| "The browser works in chats on this computer for now.".to_string())?;
    let meta = s.load_meta().map_err(err)?;
    Ok(Owner { session: id.to_string(), project: meta.project.filter(|p| !p.is_empty()), folders: vec![meta.cwd] })
}

/// A new chat of `project` that has no id yet: its tabs go to `key` until `adopt` hands them to the chat.
fn draft_owner(key: &str, project: &str) -> Res<Owner> {
    let projects = leeway_core::project::Projects::load(&leeway_core::project::default_path()).map_err(err)?;
    let p = projects.get(project).ok_or_else(|| "no such project".to_string())?;
    let folders = p.workdir.local_path().map(|d| vec![d.to_path_buf()]).ok_or_else(|| "The browser works in chats on this computer for now.".to_string())?;
    Ok(Owner { session: key.to_string(), project: Some(p.id.clone()), folders })
}

pub fn tabs(session: &str) -> Vec<Value> {
    global().tabs(session.trim())
}

/// Open a tab for the chat `session` (or, for a new chat, the draft `key` in `project`), at `url` if given.
pub fn open(session: Option<&str>, key: Option<&str>, project: Option<&str>, url: Option<&str>) -> Res<Value> {
    if !sites::current().enabled {
        return Err(install::OFF.into());
    }
    let owner = match (session.filter(|s| !s.trim().is_empty()), key, project) {
        (Some(s), _, _) => owner(s)?,
        (None, Some(k), Some(p)) if k.starts_with("draft:") => draft_owner(k, p)?,
        _ => return Err("The browser works in project chats. Open a project's chat to use it.".into()),
    };
    let tab = global().open(&owner, None).map_err(err)?;
    if let Some(u) = url.filter(|u| !u.trim().is_empty()) {
        // A blocked address still leaves the tab open, showing why.
        if let Err(e) = global().go(&tab.id, u) {
            return Ok(json!({"tab": tab.info(), "error": e.to_string()}));
        }
    }
    Ok(json!({"tab": global().tab(&tab.id).map(|t| t.info()).unwrap_or_else(|| tab.info())}))
}

/// The new chat that had the draft `key` now has the id `session`: its tabs go with it.
pub fn adopt(key: &str, session: &str) -> Res<()> {
    if !key.starts_with("draft:") {
        return Err("not a draft".into());
    }
    owner(session)?;
    global().adopt(key, session.trim());
    Ok(())
}

pub fn close(tab: &str) -> Res<()> {
    global().close(tab).map_err(err)
}

/// What the address bar and its buttons do: `go` (to `url`), `back`, `forward` or `reload`.
pub fn go(tab: &str, action: &str, url: Option<&str>) -> Res<()> {
    match action {
        "go" => global().go(tab, url.unwrap_or("")).map_err(err),
        "back" | "forward" | "reload" => global().history(tab, action).map_err(err),
        other => Err(format!("unknown browser action {other:?}")),
    }
}

pub fn show(tab: &str, width: u32, height: u32, scale: f64) -> Res<()> {
    global().show(tab, width, height, scale).map_err(err)
}

pub fn hide(tab: &str) -> Res<()> {
    global().hide(tab).map_err(err)
}

pub fn input(tab: &str, kind: &str, params: Value) -> Res<()> {
    global().input(tab, kind, params).map_err(err)
}

/// The person takes control of a tab the agent works in (`take`), or hands it back.
pub fn control(tab: &str, take: bool) -> Res<()> {
    global().set_control(tab, take).map_err(err)
}

/// The person answers the confirm or prompt a page waits on: OK (with `text` for a prompt) or Cancel.
pub fn dialog(tab: &str, accept: bool, text: Option<&str>) -> Res<()> {
    global().answer_dialog(tab, accept, text).map(|_| ()).map_err(err)
}

/// A browser call in words, and a small picture of the page with the element it acts on, for the card that asks
/// the person about it. Both None for other tools.
pub fn describe(session: &str, tool: &str, args: &Value) -> (Option<String>, Option<Value>) {
    if !tool.starts_with("browser_") {
        return (None, None);
    }
    leeway_browser::tools::describe(session, tool, args)
}

/// Show the tab's Chrome in a window of its own (`open`), or back in the panel only.
pub fn window(tab: &str, open: bool) -> Res<()> {
    global().set_window(tab, open).map_err(err)
}

/// The person's pick for the file picker a page opened in the panel; None closes it with no files.
pub fn choose_files(tab: &str, files: Option<Vec<String>>) -> Res<()> {
    let files: Option<Vec<std::path::PathBuf>> = files.map(|f| f.into_iter().map(std::path::PathBuf::from).collect());
    global().choose_files(tab, files.as_deref()).map_err(err)
}

/// The profile a project's browser data is in, and whether it's the one shared by every project. None when each
/// project has its own and no project is named.
fn data_key(project: Option<&str>) -> Res<Option<(String, bool)>> {
    if sites::current().profiles == sites::Profiles::Shared {
        return Ok(Some(("_shared".into(), true)));
    }
    let Some(p) = project.map(str::trim).filter(|p| !p.is_empty()) else { return Ok(None) };
    Ok(Some((leeway_browser::browser::profile_key(Some(p)).map_err(err)?, false)))
}

/// A project's browser data (or, with one profile for everything, the shared one's): its size and whether it's
/// shared. With no project and one profile per project, nothing: `{"shared": false, "bytes": 0}`.
pub fn data(project: Option<&str>) -> Res<Value> {
    let Some((key, shared)) = data_key(project)? else { return Ok(json!({"shared": false, "bytes": 0})) };
    Ok(json!({"shared": shared, "bytes": leeway_browser::browser::data_size(&key)}))
}

/// Clear a project's browser data (or the shared profile's): close its tabs and sign it out of every site.
pub fn clear(project: Option<&str>) -> Res<Value> {
    let (key, _) = data_key(project)?.ok_or_else(|| "Each project clears its own browser data on its page.".to_string())?;
    global().clear_data(&key).map_err(err)?;
    data(project)
}

/// A project was taken off the list: its own browser profile goes too.
pub fn forget_project(id: &str) {
    if id.trim().is_empty() {
        return;
    }
    let key = format!("p-{}", id.trim());
    let _ = std::thread::Builder::new().name("leeway-browser-forget".into()).spawn(move || {
        let _ = global().clear_data(&key);
    });
}

/// Where the browser's Chrome stands, for Settings > Browser: the choice (null until picked), the download, and the Chrome installed on this computer (null when there's none).
pub fn info() -> Value {
    let settings = sites::current();
    json!({
        // Off (Settings > Browser): no browser tools, no browser tab, no download.
        "enabled": settings.enabled,
        "choice": settings.chrome.map(|c| c.as_str()),
        "install": install::status().to_json(),
        "system": leeway_browser::system::find().map(|c| c.to_json()),
        // LEEWAY_CHROME names the Chrome to run instead of either.
        "override": std::env::var_os("LEEWAY_CHROME").is_some_and(|p| !p.is_empty()),
        // The extension for browsing in the person's own Chrome: its folder, and whether a Chrome has it connected.
        "extension": leeway_browser::extension::status(&leeway_core::config::home()),
    })
}

/// Your Chrome in Settings > Browser: write the extension's folder and register Leeway with Chrome (again, if Leeway
/// moved or was updated), then say where the browser stands.
pub fn extension() -> Res<Value> {
    leeway_browser::extension::ensure_installed().map_err(err)?;
    Ok(info())
}

/// Pick which Chrome the browser runs (`extension`, `system` or `download`), as Settings > Browser > Chrome does.
pub fn set_chrome(choice: &str) -> Res<Value> {
    let pick = sites::ChromeChoice::parse(choice).ok_or_else(|| format!("{choice:?} isn't a Chrome to pick: extension, system or download"))?;
    let mut c = crate::backend::read_home_config()?;
    let mut b = sites::Settings::from_json(c.get("browser").unwrap_or(&Value::Null));
    b.chrome = Some(pick);
    c.insert("browser".into(), b.to_json());
    crate::backend::write_home_config(&c)?;
    settings_changed();
    Ok(info())
}

/// When Chrome starts this program as the extension's native messaging host: be the host, then exit.
pub fn host_if_asked() {
    leeway_browser::extension::host_if_asked();
}

/// Settings > Browser changed (already saved in config.json): turned off, its tabs and Chrome close; the download
/// starts when the browser now runs it.
pub fn settings_changed() {
    close_if_off();
    install::settings_changed();
    if leeway_browser::extension::in_use() {
        if let Err(e) = leeway_browser::extension::ensure_installed() {
            tracing::warn!("couldn't set up Leeway's Chrome extension: {e}");
        }
    }
}

/// Close every tab and Chrome when the browser is turned off (here, or on a host when the app hands it new settings).
pub fn close_if_off() {
    if !sites::current().enabled {
        global().close_all();
    }
}

/// Download: look for the newest Chrome at once (and fetch it).
pub fn download_now() -> Value {
    install::download_now();
    std::thread::sleep(Duration::from_millis(50));
    info()
}

/// The browser settings as config.json has them (defaults filled in).
pub fn settings_from(home_config: &serde_json::Map<String, Value>) -> Value {
    sites::Settings::from_json(home_config.get("browser").unwrap_or(&Value::Null)).to_json()
}

/// Close every Chrome (the app is quitting).
pub fn shutdown() {
    global().shutdown();
}
