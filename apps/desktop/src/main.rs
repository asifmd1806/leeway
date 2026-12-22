//! Leeway desktop: the Leeway agent in a window. The window's backend runs in Leeway's daemon (see
//! `leeway_app::daemon`), a process of its own the app starts, so sessions, terminals and scheduled runs keep going
//! when the app quits; the backend is `leeway-app`, which the web app (`leeway serve`) shares, so a session here is the
//! same session the CLI uses (`~/.leeway/sessions/<id>/`), and any of them can resume it.

#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod macnotify;
mod shellpath;
mod talk;
mod update;

use leeway_app::daemon::Client;
use leeway_app::{PluginInfo, Sink};
use leeway_core::plugin::Plugin;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use talk::{island_fit, island_hide, talk_setup, talk_shortcut, talk_start};
use tauri::{AppHandle, Emitter, Manager, State};
use update::{update_check, update_install, update_offered};

/// The event every session update arrives on in the window.
const EVENT: &str = "leeway://event";

/// Plugins compiled into the app. Add yours here (and as a Cargo dependency), as in the CLI. Plugin folders
/// (`~/.leeway/plugins/NAME`) and MCP servers in config.json work without rebuilding.
fn catalog() -> Vec<Box<dyn Plugin>> {
    Vec::new()
}

fn plugins() -> Vec<PluginInfo> {
    catalog().iter().map(|p| PluginInfo { name: p.name().into(), description: p.description().into() }).collect()
}

type Res<T> = Result<T, String>;

/// Every command of the window's backend goes to the daemon (see `leeway_app::backend::Backend::call`, the same
/// commands the web app's server takes), off the main thread: some reach SSH hosts or providers.
#[tauri::command]
async fn call(daemon: State<'_, Arc<Client>>, cmd: String, args: Option<Value>) -> Res<Value> {
    let daemon = daemon.inner().clone();
    tauri::async_runtime::spawn_blocking(move || daemon.call(&cmd, args.unwrap_or_else(|| json!({}))))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn open_link(url: String) -> Res<()> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Err("Only web addresses open in the browser.".into());
    }
    if !leeway_app::backend::open_url(url) {
        return Err("Couldn't open the computer's browser.".into());
    }
    Ok(())
}

/// The page in a tab opened a file picker: the person picks files on this computer, and they go to the page.
#[tauri::command]
async fn browser_choose_files(app: AppHandle, daemon: State<'_, Arc<Client>>, tab: String, multiple: bool) -> Res<()> {
    use tauri_plugin_dialog::DialogExt;
    let d = app.dialog().file();
    let picked: Option<Vec<String>> = if multiple {
        d.blocking_pick_files()
            .map(|f| f.into_iter().filter_map(|p| p.into_path().ok()).map(|p| p.display().to_string()).collect())
    } else {
        d.blocking_pick_file().and_then(|p| p.into_path().ok()).map(|p| vec![p.display().to_string()])
    };
    daemon.call("browser_choose_files", json!({"tab": tab, "files": picked})).map(drop)
}

/// Show a system notification (a tool call waiting on the person).
#[tauri::command]
fn notify(app: AppHandle, title: String, body: String) -> Res<()> {
    use tauri_plugin_notification::NotificationExt;
    #[cfg(target_os = "macos")]
    if macnotify::show(&title, &body) {
        return Ok(());
    }
    app.notification().builder().title(title).body(body).show().map_err(|e| e.to_string())
}

#[tauri::command]
async fn pick_folder(app: AppHandle, start: Option<String>, title: Option<String>) -> Res<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let mut d = app.dialog().file().set_title(title.as_deref().unwrap_or("Working folder for the agent"));
    if let Some(s) = start.filter(|s| Path::new(s).is_dir()) {
        d = d.set_directory(s);
    }
    Ok(d.blocking_pick_folder().and_then(|p| p.into_path().ok()).map(|p| p.display().to_string()))
}

fn main() {
    // Inside a sandboxed command's own network, this program carries its connections to the proxy (see leeway-sandbox).
    leeway_core::sandbox::sb::net::relay_if_asked();
    // `ssh` runs this program to ask for a host's password (see leeway_app::secrets): answer and exit.
    leeway_app::secrets::askpass_if_asked();
    // Started as the terminal keeper, which runs the window's terminals so they outlive the app (see
    // leeway_app::keeper): serve and exit.
    leeway_app::keeper::run_if_asked();
    let as_daemon = std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new(leeway_app::daemon::ARG));
    // What the app and its daemon run into (servers that didn't start, crashes) goes to ~/.leeway/logs, since there's
    // no terminal; started with --debug, debug lines go there too.
    let debug = std::env::args().skip(1).any(|a| a == "--debug");
    leeway_app::settings::DesktopSettings::load(&leeway_core::config::home()).logs.start_log(
        if as_daemon { "daemon" } else { "desktop" },
        false,
        debug,
    );
    // An app opened from Finder or the Dock gets a bare PATH (/usr/bin:/bin:/usr/sbin:/sbin), so the agent's bash
    // would miss Homebrew, cargo and the rest. Take PATH from the person's login shell, before any thread starts.
    #[cfg(target_os = "macos")]
    shellpath::adopt_login_shell_path();
    // Started as Leeway's daemon, which runs the window's backend so sessions outlive the app (see
    // leeway_app::daemon): serve and exit. Scheduled sessions run there too, while the app is closed.
    leeway_app::daemon::run_if_asked(|| (leeway_app::standard_registry(catalog), plugins()));
    // Events go to the window once it exists; the handle is set in `setup`, before any session can start.
    let handle: Arc<OnceLock<AppHandle>> = Arc::new(OnceLock::new());
    let h = handle.clone();
    let sink: Sink = Arc::new(move |v: Value| {
        if let Some(app) = h.get() {
            let _ = app.emit(EVENT, v);
        }
    });
    let daemon = Client::standard(sink);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        // The shortcut that starts talking to the primary bot from anywhere (see talk.rs).
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        // Updates from Leeway's releases, in Settings under the version (see update.rs).
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(update::Found::default())
        .manage(daemon)
        // Artifact files for the window's images and players (see leeway_app::media), read by the daemon off the main
        // thread, a range at a time. The open session's own pictures and videos come the same way, under file/ (see
        // leeway_app::media::serve_file).
        .register_asynchronous_uri_scheme_protocol("leeway-media", |ctx, request, responder| {
            let path = request.uri().path().to_string();
            let range = request.headers().get("range").and_then(|v| v.to_str().ok()).map(str::to_string);
            let daemon = ctx.app_handle().state::<Arc<Client>>().inner().clone();
            std::thread::spawn(move || {
                let (status, headers, body) = match daemon.call("media", json!({"path": path, "range": range})) {
                    Ok(v) => leeway_app::daemon::media_from(&v),
                    Err(e) => (502, vec![("Content-Type".into(), "text/plain; charset=utf-8".into())], e.into_bytes()),
                };
                let mut b = tauri::http::Response::builder().status(status);
                for (k, v) in &headers {
                    b = b.header(k.as_str(), v.as_str());
                }
                let res = b.body(body).unwrap_or_else(|_| tauri::http::Response::new(Vec::new()));
                responder.respond(res);
            });
        })
        .setup(move |app| {
            let _ = handle.set(app.handle().clone());
            // Asks once to send notifications, which lists Leeway under System Settings > Notifications.
            #[cfg(target_os = "macos")]
            macnotify::setup();
            // The menu bar's menu of bots and the island that talks to them while Leeway is in the background.
            talk::setup(app)?;
            Ok(())
        })
        // On a Mac, AppKit moves the traffic lights back to its own spot when the window is zoomed, resized or leaves
        // full screen, under the title bar's left end. Setting the title puts them back where tauri.macos.conf.json
        // says, and the window's bars leave room for them there.
        .on_window_event(|window, event| {
            // The island stays (hidden) when the window closes; the app quits with the window as before.
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Destroyed) {
                window.app_handle().exit(0);
            }
            if cfg!(target_os = "macos") && window.label() == "main" && matches!(event, tauri::WindowEvent::Resized(_))
            {
                if let Ok(title) = window.title() {
                    let _ = window.set_title(&title);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            call,
            notify,
            open_link,
            pick_folder,
            browser_choose_files,
            talk_setup,
            talk_shortcut,
            talk_start,
            island_fit,
            island_hide,
            update_offered,
            update_check,
            update_install
        ])
        .run(tauri::generate_context!())
        .expect("error while running the Leeway desktop app");
}

#[cfg(test)]
mod tests {
    use super::*;

    use leeway_app::Use;
    use leeway_core::Config;

    #[test]
    fn registry_has_the_cli_providers() {
        let base = leeway_app::standard_registry(catalog);
        let r = base(&Config::default(), Path::new("."), Use::Probe).unwrap();
        assert_eq!(
            r.provider_names(),
            vec![
                "anthropic",
                "azure-openai",
                "bedrock",
                "chatgpt",
                "cohere",
                "deepgram",
                "deepseek",
                "elevenlabs",
                "fal",
                "fireworks",
                "gemini",
                "groq",
                "lmstudio",
                "mistral",
                "ollama",
                "openai-chat",
                "openai-responses",
                "openrouter",
                "replicate",
                "runway",
                "together",
                "vertex",
                "xai",
            ]
        );
        let c = Config { plugins: vec!["nope".into()], ..Default::default() };
        assert!(base(&c, Path::new("."), Use::Probe).is_err());
    }
}
