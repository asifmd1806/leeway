//! Leeway desktop: the Leeway agent in a window. The work is in `leeway-app`, the backend the web app
//! (`leeway serve`) shares, so a session here is the same session the CLI uses (`~/.leeway/sessions/<id>/`), and
//! any of them can resume it.

#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod shellpath;

use leeway_app::backend::{AccountInfo, AppInfo, McpServerInfo, Opened, SessionRow};
use leeway_app::settings::DesktopSettings;
use leeway_app::{Backend, PluginInfo, Sink};
use leeway_core::plugin::Plugin;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use tauri::{AppHandle, Emitter, State};

/// The event every session update arrives on in the window.
const EVENT: &str = "leeway://event";

/// Plugins compiled into the app. Add yours here (and as a Cargo dependency), as in the CLI. Plugin folders
/// (`~/.leeway/plugins/NAME`) and MCP servers in config.json work without rebuilding.
fn catalog() -> Vec<Box<dyn Plugin>> {
    vec![Box::new(leeway_plugin_example::ExamplePlugin)]
}

type Res<T> = Result<T, String>;

// The commands are thin: the work is in `leeway_app::Backend`, which the web app (`leeway serve`) shares.

#[tauri::command]
fn get_app_info(backend: State<'_, Backend>) -> Res<AppInfo> {
    backend.app_info()
}

/// Save the Settings panel. `keys` maps a key's variable name to a new key; an empty value removes the saved key.
#[tauri::command]
fn save_settings(backend: State<'_, Backend>, settings: DesktopSettings, keys: BTreeMap<String, String>) -> Res<AppInfo> {
    backend.save_settings(settings, keys)
}

/// Sessions, newest first: those started in `workdir`, or all of them.
#[tauri::command]
fn list_sessions(backend: State<'_, Backend>, workdir: Option<String>, limit: Option<usize>) -> Vec<SessionRow> {
    backend.list_sessions(workdir, limit)
}

/// Start a new session in `workdir`. Nothing is written until the first message is sent.
#[tauri::command]
fn new_session(backend: State<'_, Backend>, workdir: String) -> Res<Opened> {
    backend.new_session(&workdir)
}

/// Resume a session by id (a unique prefix is enough).
#[tauri::command]
fn resume_session(backend: State<'_, Backend>, id: String) -> Res<Opened> {
    backend.resume_session(&id)
}

#[tauri::command]
fn send_message(backend: State<'_, Backend>, text: String) -> Res<()> {
    backend.send_message(&text)
}

/// Take back the last message, and the file changes the agent made after it.
#[tauri::command]
fn undo(backend: State<'_, Backend>) -> Res<()> {
    backend.undo()
}

/// Summarize the older part of the conversation now.
#[tauri::command]
fn compact(backend: State<'_, Backend>) -> Res<()> {
    backend.compact()
}

/// Stop the current turn: a running command is killed and the turn ends after the current model call.
#[tauri::command]
fn interrupt(backend: State<'_, Backend>) -> Res<()> {
    backend.interrupt()
}

/// Allow or decline the tool call waiting for approval.
#[tauri::command]
fn answer_approval(backend: State<'_, Backend>, worker: u64, allow: bool) -> Res<bool> {
    backend.answer_approval(worker, allow)
}

/// Sign in with a ChatGPT account in the browser; an `account` event says how it ended.
#[tauri::command]
async fn chatgpt_login(backend: State<'_, Backend>) -> Res<Option<String>> {
    backend.chatgpt_login()
}

#[tauri::command]
async fn chatgpt_logout(backend: State<'_, Backend>) -> Res<AccountInfo> {
    backend.chatgpt_logout()
}

/// Sign in to an MCP server in the browser; an `mcp_account` event says how it ended.
#[tauri::command]
async fn mcp_login(backend: State<'_, Backend>, server: String) -> Res<Option<String>> {
    backend.mcp_login(&server)
}

#[tauri::command]
async fn mcp_logout(backend: State<'_, Backend>, server: String) -> Res<Vec<McpServerInfo>> {
    backend.mcp_logout(&server)
}

#[tauri::command]
async fn pick_folder(app: AppHandle, start: Option<String>) -> Res<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let mut d = app.dialog().file().set_title("Working folder for the agent");
    if let Some(s) = start.filter(|s| Path::new(s).is_dir()) {
        d = d.set_directory(s);
    }
    Ok(d.blocking_pick_folder().and_then(|p| p.into_path().ok()).map(|p| p.display().to_string()))
}

fn main() {
    // An app opened from Finder or the Dock gets a bare PATH (/usr/bin:/bin:/usr/sbin:/sbin), so the agent's bash
    // would miss Homebrew, cargo and the rest. Take PATH from the person's login shell, before any thread starts.
    #[cfg(target_os = "macos")]
    shellpath::adopt_login_shell_path();
    // Events go to the window once it exists; the handle is set in `setup`, before any session can start.
    let handle: Arc<OnceLock<AppHandle>> = Arc::new(OnceLock::new());
    let h = handle.clone();
    let sink: Sink = Arc::new(move |v: Value| {
        if let Some(app) = h.get() {
            let _ = app.emit(EVENT, v);
        }
    });
    let plugins = catalog().iter().map(|p| PluginInfo { name: p.name().into(), description: p.description().into() }).collect();
    let backend = Backend::new(leeway_app::standard_registry(catalog), plugins, sink);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(backend)
        .setup(move |app| {
            let _ = handle.set(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            save_settings,
            list_sessions,
            new_session,
            resume_session,
            send_message,
            undo,
            compact,
            interrupt,
            answer_approval,
            chatgpt_login,
            chatgpt_logout,
            mcp_login,
            mcp_logout,
            pick_folder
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
        assert_eq!(r.provider_names(), vec!["anthropic", "azure-openai", "bedrock", "chatgpt", "openai-chat", "openai-responses", "vertex"]);
        let mut c = Config { plugins: vec!["example".into()], ..Default::default() };
        assert!(base(&c, Path::new("."), Use::Probe).unwrap().tools().iter().any(|t| t.spec().name == "clock"));
        c.plugins = vec!["nope".into()];
        assert!(base(&c, Path::new("."), Use::Probe).is_err());
    }
}
