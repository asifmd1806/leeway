//! Leeway desktop: the Leeway agent in a window. The work is in `leeway-app`, the backend the web app
//! (`leeway serve`) shares, so a session here is the same session the CLI uses (`~/.leeway/sessions/<id>/`), and
//! any of them can resume it.

#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod macnotify;
mod shellpath;
mod talk;

use leeway_app::backend::{
    AccountInfo, AppInfo, BookmarkRow, HookStatsReply, McpServerInfo, Opened, ProjectRow, ProviderEdit, ReviewList,
    SessionQuery, SessionRow, SessionThreads, WaitingItem,
};
use leeway_app::bookmarks::Bookmark;
use leeway_app::settings::DesktopSettings;
use leeway_app::terminals::{Buffer, TerminalInfo};
use leeway_app::{Backend, PluginInfo, Sink};
use leeway_core::plugin::Plugin;
use leeway_core::project::{Draft, Edit};
use leeway_core::review::{Anchor, DiffRef, Thread};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use talk::{island_fit, island_hide, talk_setup, talk_shortcut, talk_start};
use tauri::{AppHandle, Emitter, Manager, State};

/// The event every session update arrives on in the window.
const EVENT: &str = "leeway://event";

/// Plugins compiled into the app. Add yours here (and as a Cargo dependency), as in the CLI. Plugin folders
/// (`~/.leeway/plugins/NAME`) and MCP servers in config.json work without rebuilding.
fn catalog() -> Vec<Box<dyn Plugin>> {
    Vec::new()
}

type Res<T> = Result<T, String>;

// The commands are thin: the work is in `leeway_app::Backend`, which the web app (`leeway serve`) shares.

#[tauri::command]
fn get_app_info(backend: State<'_, Backend>) -> Res<AppInfo> {
    backend.app_info()
}

/// Save the Settings panel. `keys` maps a key's variable name to a new key; an empty value removes the saved key.
#[tauri::command]
fn save_settings(
    backend: State<'_, Backend>,
    settings: DesktopSettings,
    keys: BTreeMap<String, String>,
) -> Res<AppInfo> {
    backend.save_settings(settings, keys)
}

/// Keep the key to saved keys and sign-ins in the keychain or in a file.
#[tauri::command]
fn use_key_store(backend: State<'_, Backend>, mode: String) -> Res<AppInfo> {
    backend.use_key_store(&mode)
}

/// Something the window ran into, for the app log.
#[tauri::command]
fn log_message(backend: State<'_, Backend>, level: String, message: String, place: Option<String>) {
    backend.log_from_ui(&level, &message, place.as_deref());
}

// Arguments keep their snake_case names, as the web app sends them.

/// Sessions, newest first: in a folder or a project, or all of them; archived ones only when asked for.
#[tauri::command(rename_all = "snake_case")]
fn list_sessions(
    backend: State<'_, Backend>,
    workdir: Option<String>,
    project: Option<String>,
    include_archived: Option<bool>,
    include_threads: Option<bool>,
    limit: Option<usize>,
) -> Vec<SessionRow> {
    backend.query_sessions(SessionQuery {
        workdir,
        project,
        include_archived: include_archived.unwrap_or(false),
        include_threads: include_threads.unwrap_or(false),
        limit,
    })
}

/// Start a new session in `workdir`, or in a project's working folder. Nothing is written until the first message
/// is sent.
#[tauri::command(rename_all = "snake_case")]
async fn new_session(backend: State<'_, Backend>, workdir: Option<String>, project: Option<String>) -> Res<Opened> {
    let _one = opening();
    backend.new_session(workdir.as_deref().unwrap_or(""), project.as_deref())
}

/// Archive a session, or bring it back.
#[tauri::command(rename_all = "snake_case")]
fn archive_session(backend: State<'_, Backend>, id: String, archived: bool) -> Res<bool> {
    backend.archive_session(&id, archived)
}

/// Give a session a title of the person's own; returns it as kept.
#[tauri::command(rename_all = "snake_case")]
fn rename_session(backend: State<'_, Backend>, id: String, title: String) -> Res<String> {
    backend.rename_session(&id, &title)
}

/// Pin a session to the top of the lists, or unpin it.
#[tauri::command(rename_all = "snake_case")]
fn pin_session(backend: State<'_, Backend>, id: String, pinned: bool) -> Res<bool> {
    backend.pin_session(&id, pinned)
}

/// Keep a transcript view for one session; None or "default" follows Settings > Session.
#[tauri::command(rename_all = "snake_case")]
fn set_session_view(backend: State<'_, Backend>, id: String, view: Option<String>) -> Res<()> {
    backend.set_session_view(&id, view.as_deref())
}

/// Delete a session for good (the window asks first).
#[tauri::command(rename_all = "snake_case")]
fn delete_session(backend: State<'_, Backend>, id: String) -> Res<()> {
    backend.delete_session(&id)
}

/// The ids of the sessions with a turn running now, wherever they run.
#[tauri::command(rename_all = "snake_case")]
fn running_sessions(backend: State<'_, Backend>) -> Vec<String> {
    backend.running_sessions()
}

/// The person is looking at a session: its news is seen.
#[tauri::command(rename_all = "snake_case")]
async fn mark_seen(backend: State<'_, Backend>, id: String) -> Res<()> {
    backend.mark_seen(&id)
}

/// Every project, pinned first, then the most recently active.
#[tauri::command(rename_all = "snake_case")]
fn list_projects(backend: State<'_, Backend>) -> Res<Vec<ProjectRow>> {
    backend.list_projects()
}

/// The project already in a folder a new project is about to use (see [`Backend::project_at`]; off the main thread: a
/// host's projects are asked over SSH).
#[tauri::command(rename_all = "snake_case")]
async fn project_at(backend: State<'_, Backend>, workdir: leeway_core::project::Folder) -> Res<Value> {
    backend.project_at(workdir)
}

#[tauri::command(rename_all = "snake_case")]
fn create_project(
    backend: State<'_, Backend>,
    name: String,
    description: Option<String>,
    workdir: Option<leeway_core::project::Folder>,
    sources: Option<Vec<leeway_core::project::Folder>>,
    workbench: Option<String>,
    section: Option<String>,
) -> Res<ProjectRow> {
    backend.create_project(Draft {
        name,
        description: description.unwrap_or_default(),
        workdir,
        sources: sources.unwrap_or_default(),
        workbench,
        section,
        ..Default::default()
    })
}

/// Rename, move, pin or archive a project; fields left out stay as they are.
#[tauri::command(rename_all = "snake_case")]
fn update_project(backend: State<'_, Backend>, id: String, edit: Edit) -> Res<ProjectRow> {
    backend.update_project(&id, edit)
}

/// The network a project's commands get when the sandbox is on, for the project page.
#[tauri::command(rename_all = "snake_case")]
fn project_network(backend: State<'_, Backend>, id: String) -> Res<Value> {
    backend.project_network(&id)
}

/// Take a project off the list; its sessions stay.
#[tauri::command(rename_all = "snake_case")]
fn remove_project(backend: State<'_, Backend>, id: String) -> Res<()> {
    backend.remove_project(&id)
}

/// Archive every session in a project.
#[tauri::command(rename_all = "snake_case")]
fn archive_project_chats(backend: State<'_, Backend>, id: String) -> Res<usize> {
    backend.archive_project_chats(&id)
}

/// Archive or bring back several sessions at once.
#[tauri::command(rename_all = "snake_case")]
fn archive_sessions(backend: State<'_, Backend>, ids: Vec<String>, archived: bool) -> Res<usize> {
    backend.archive_sessions(&ids, archived)
}

/// Delete several sessions for good (the window asks first).
#[tauri::command(rename_all = "snake_case")]
fn delete_sessions(backend: State<'_, Backend>, ids: Vec<String>) -> Res<leeway_app::backend::Deleted> {
    backend.delete_sessions(&ids)
}

/// The sidebar's sections, in order.
#[tauri::command(rename_all = "snake_case")]
fn list_sections(backend: State<'_, Backend>) -> Res<Vec<leeway_core::project::Section>> {
    backend.list_sections()
}

#[tauri::command(rename_all = "snake_case")]
fn create_section(backend: State<'_, Backend>, name: String) -> Res<leeway_core::project::Section> {
    backend.create_section(&name)
}

#[tauri::command(rename_all = "snake_case")]
fn rename_section(backend: State<'_, Backend>, id: String, name: String) -> Res<leeway_core::project::Section> {
    backend.rename_section(&id, &name)
}

#[tauri::command(rename_all = "snake_case")]
fn move_section(backend: State<'_, Backend>, id: String, to: usize) -> Res<()> {
    backend.move_section(&id, to)
}

/// Open one of a project's folders in the file manager.
#[tauri::command(rename_all = "snake_case")]
fn open_project_folder(backend: State<'_, Backend>, id: String, path: String) -> Res<()> {
    backend.open_project_folder(&id, &path)
}

/// Take a section off the list; its projects stay, without a section.
#[tauri::command(rename_all = "snake_case")]
fn remove_section(backend: State<'_, Backend>, id: String) -> Res<usize> {
    backend.remove_section(&id)
}

/// The hooks that ran in the turn that ended with a reply.
#[tauri::command(rename_all = "snake_case")]
fn hook_stats(backend: State<'_, Backend>, session_id: String, reply_key: String) -> Res<HookStatsReply> {
    backend.hook_stats(&session_id, &reply_key)
}

/// Fork a session at a reply and open the fork.
#[tauri::command(rename_all = "snake_case")]
async fn fork_session(backend: State<'_, Backend>, session_id: String, turn: usize, reply_key: String) -> Res<Opened> {
    let _one = opening();
    backend.fork_session(&session_id, turn, &reply_key)
}

/// Go on in a copy of a session (the /fork command) and open it.
#[tauri::command(rename_all = "snake_case")]
fn fork_copy(backend: State<'_, Backend>, session_id: String) -> Res<Opened> {
    backend.fork_copy(&session_id)
}

/// Fork a session just before one of the person's messages and open the fork.
#[tauri::command(rename_all = "snake_case")]
fn fork_before_message(backend: State<'_, Backend>, session_id: String, message: usize, text: String) -> Res<Opened> {
    backend.fork_before_message(&session_id, message, &text)
}

#[tauri::command]
fn list_bookmarks(backend: State<'_, Backend>) -> Res<Vec<BookmarkRow>> {
    backend.list_bookmarks()
}

#[tauri::command(rename_all = "snake_case")]
fn add_bookmark(
    backend: State<'_, Backend>,
    session_id: String,
    turn: usize,
    text: String,
    message: Option<String>,
) -> Res<Bookmark> {
    backend.add_bookmark(&session_id, turn, &text, message.as_deref().unwrap_or(""))
}

#[tauri::command]
fn remove_bookmark(backend: State<'_, Backend>, id: String) -> Res<bool> {
    backend.remove_bookmark(&id)
}

/// Resume a session by id (a unique prefix is enough).
#[tauri::command]
async fn resume_session(backend: State<'_, Backend>, id: String) -> Res<Opened> {
    let _one = opening();
    backend.resume_session(&id)
}

/// Opening a session runs off the window's thread, so the window never waits on it; one opens at a time, so the
/// session the person picked last is the one shown.
fn opening() -> std::sync::MutexGuard<'static, ()> {
    static OPENING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    OPENING.lock().unwrap_or_else(|e| e.into_inner())
}

#[tauri::command]
fn send_message(backend: State<'_, Backend>, text: String, spoken: Option<bool>) -> Res<()> {
    backend.send_message(&text, spoken.unwrap_or(false))
}

/// Take back the last message, and the file changes the agent made after it.
#[tauri::command]
fn undo(backend: State<'_, Backend>) -> Res<()> {
    backend.undo()
}

/// Send one of the person's earlier messages again, changed, in place: it and everything after it are dropped first.
#[tauri::command(rename_all = "snake_case")]
fn edit_message(backend: State<'_, Backend>, message: usize, text: String, new_text: String) -> Res<()> {
    backend.edit_message(message, &text, &new_text)
}
/// The message box's permission picker: auto, bypass or ask, for the open session only. Returns the mode now in use.
/// The message box's permission picker: `ask` before each tool call or `auto`, for the open session only.
#[tauri::command]
fn set_permission(backend: State<'_, Backend>, mode: String) -> Res<String> {
    backend.set_permission(&mode)
}

/// The message box's slash menu: Leeway's own commands, then the open session's skills and plugin commands (off the
/// main thread: finding the skills reads the plugin folders).
#[tauri::command]
async fn slash_commands(backend: State<'_, Backend>) -> Res<Value> {
    backend.slash_commands()
}

/// Switch the open session to another model ("provider/model") from the next model call on.
#[tauri::command]
fn set_model(backend: State<'_, Backend>, model: String) -> Res<()> {
    backend.set_model(&model)
}

/// The open session's instructions, memory, folders and context use, for the activity panel.
#[tauri::command]
async fn session_activity(backend: State<'_, Backend>) -> Res<serde_json::Value> {
    backend.session_activity()
}

/// What the open session has spent and where it stands against the spend limits, for the header.
#[tauri::command]
fn session_spend(backend: State<'_, Backend>) -> Res<leeway_core::spend::SpendReport> {
    backend.session_spend()
}

/// The whole text of a file in the open session's memory folder, by its path inside the folder.
#[tauri::command(rename_all = "snake_case")]
fn memory_file(backend: State<'_, Backend>, path: String) -> Res<String> {
    backend.memory_file(&path)
}

/// Save the user's edit of a memory file or of an instruction file the open session was sent.
#[tauri::command(rename_all = "snake_case")]
fn save_activity_file(
    backend: State<'_, Backend>,
    memory: Option<String>,
    path: Option<String>,
    text: String,
) -> Res<()> {
    backend.save_activity_file(memory.as_deref(), path.as_deref(), &text)
}

/// Open a web address from a chat's link in the computer's own browser.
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

/// Show one of the open session's folders (working, source, session or memory folder) in the file manager.
#[tauri::command(rename_all = "snake_case")]
fn open_folder(backend: State<'_, Backend>, path: String) -> Res<()> {
    backend.open_folder(&path)
}

/// Settings' workbenches: the installed ones, then the ones that ship with Leeway.
#[tauri::command]
fn list_workbenches(backend: State<'_, Backend>) -> leeway_app::workbenches::List {
    backend.list_workbenches()
}

/// Install a workbench that ships with Leeway (`name`) or a folder (`path`); `replace` updates an installed one.
#[tauri::command]
async fn install_workbench(
    backend: State<'_, Backend>,
    name: Option<String>,
    path: Option<String>,
    replace: Option<bool>,
) -> Res<leeway_app::workbenches::Info> {
    backend.install_workbench(name.as_deref(), path.as_deref(), replace.unwrap_or(false))
}

#[tauri::command]
fn uninstall_workbench(backend: State<'_, Backend>, name: String) -> Res<()> {
    backend.uninstall_workbench(&name)
}

/// The open session's workbenches, for the right side of the window.
#[tauri::command]
fn session_workbenches(backend: State<'_, Backend>) -> Res<Vec<leeway_app::workbenches::Info>> {
    backend.session_workbench_list()
}

/// Run one workbench panel's command (off the main thread: it can take a few seconds).
#[tauri::command]
async fn workbench_panel(backend: State<'_, Backend>, workbench: String, panel: String) -> Res<Value> {
    backend.workbench_panel(&workbench, &panel)
}

/// The Dev workbench's Files view: list, read, save and find the open session's files (off the main thread: a
/// remote folder is reached over SSH).
#[tauri::command]
async fn files(backend: State<'_, Backend>, action: String, args: Option<Value>) -> Res<Value> {
    backend.files(&action, args.unwrap_or(Value::Null))
}

/// The side panel's Artifacts view: `list` and `remove` (see `Backend::artifacts`).
#[tauri::command]
async fn artifacts(backend: State<'_, Backend>, action: String, args: Option<Value>) -> Res<Value> {
    backend.artifacts(&action, args.unwrap_or(Value::Null))
}

/// The Research workbench's paper library (see `Backend::library`).
#[tauri::command]
async fn library(backend: State<'_, Backend>, action: String, args: Option<Value>) -> Res<Value> {
    backend.library(&action, args.unwrap_or(Value::Null))
}

/// The Research workbench's experiments of a project (see `Backend::experiments`).
#[tauri::command]
async fn experiments(backend: State<'_, Backend>, action: String, args: Option<Value>) -> Res<Value> {
    backend.experiments(&action, args.unwrap_or(Value::Null))
}

/// The Security workbench's engagement of a project (see `Backend::security`).
#[tauri::command]
async fn security(backend: State<'_, Backend>, action: String, args: Option<Value>) -> Res<Value> {
    backend.security(&action, args.unwrap_or(Value::Null))
}

/// The Studio workbench's Edit panel on a project's edits (see `Backend::studio`).
#[tauri::command]
async fn studio(backend: State<'_, Backend>, action: String, args: Option<Value>) -> Res<Value> {
    backend.studio(&action, args.unwrap_or(Value::Null))
}

/// The Research workbench's paper editor: build a LaTeX paper, and the library's papers to cite (see `Backend::paper`).
#[tauri::command]
async fn paper(backend: State<'_, Backend>, action: String, args: Option<Value>) -> Res<Value> {
    backend.paper(&action, args.unwrap_or(Value::Null))
}

/// Open an artifact in the default app for its kind, or show it in the file manager.
#[tauri::command(rename_all = "snake_case")]
fn open_artifact(backend: State<'_, Backend>, session: String, id: String, reveal: Option<bool>) -> Res<()> {
    backend.open_artifact(&session, &id, reveal.unwrap_or(false))
}

/// Commands that take their arguments as the web app sends them and go to `Backend::call`, the same dispatch the web
/// app's server uses, so the window reaches them the same way in both (off the main thread: a bot or a chat on an SSH
/// host is reached over the network). Every command the window invokes must be in `generate_handler!` below; the
/// test `desktop_commands` in leeway-app checks that.
macro_rules! through_call {
    ($($name:ident),* $(,)?) => {
        $(
            #[tauri::command]
            async fn $name(backend: State<'_, Backend>, request: tauri::ipc::Request<'_>) -> Res<Value> {
                let args = match request.body() {
                    tauri::ipc::InvokeBody::Json(v) => v.clone(),
                    _ => Value::Null,
                };
                backend.call(stringify!($name), args)
            }
        )*
    };
}

through_call!(
    // Bots: the Bots page, New bot, a bot's Settings and its chat.
    list_bots,
    get_bot,
    create_bot,
    update_bot,
    remove_bot,
    bot_chat,
    bot_dismiss,
    // A bot's tasks: one the person adds, and the routines its chat suggested.
    add_task,
    complete_task,
    chat_suggestions,
    configured_models,
    // A chat or thread open in the side panel beside the main one.
    read_session,
    send_to_session,
    edit_session_message,
    set_session_model,
    set_session_permission,
    // Bots' notifications: the rail's bell and its list, and the system notifications due now.
    notifications,
    notifications_read,
    notifications_due,
    // Voice mode in a bot's chat: the speech-to-speech models there are, start and stop a conversation, how it
    // goes, and stop the reply playing.
    voice_status,
    voice_start,
    voice_stop,
    voice_poll,
    voice_hush,
    // Settings > Web app: the browsers signed in to `leeway serve`.
    web_devices,
    web_sign_out,
);

/// Settings > Providers: a provider's models with their details (off the main thread: fetching the list from the
/// provider can take a while).
/// The skills a new session is told about, with where each comes from (Settings > Skills).
#[tauri::command]
async fn list_skills(backend: State<'_, Backend>) -> Res<Value> {
    backend.list_skills()
}

#[tauri::command]
async fn check_model(backend: State<'_, Backend>, provider: String, model: String) -> Res<Value> {
    backend.check_model(&provider, &model)
}

#[tauri::command]
async fn provider_models(backend: State<'_, Backend>, provider: String, refresh: Option<bool>) -> Res<Value> {
    backend.provider_models(&provider, refresh.unwrap_or(false))
}

/// Settings > Providers: add or change a provider in `~/.leeway/config.json` (see `Backend::save_provider`).
#[tauri::command(rename_all = "snake_case")]
async fn save_provider(
    backend: State<'_, Backend>,
    name: String,
    original: Option<String>,
    entry: Option<serde_json::Map<String, Value>>,
    key: Option<String>,
    secret_headers: Option<BTreeMap<String, String>>,
) -> Res<AppInfo> {
    backend.save_provider(ProviderEdit {
        name,
        original,
        entry: entry.unwrap_or_default(),
        key,
        secret_headers: secret_headers.unwrap_or_default(),
    })
}

/// Settings > Providers: take a provider off the list.
#[tauri::command]
async fn remove_provider(backend: State<'_, Backend>, provider: String) -> Res<AppInfo> {
    backend.remove_provider(&provider)
}

/// Settings > Providers: ask a provider's API for its models with settings not saved yet.
#[tauri::command(rename_all = "snake_case")]
async fn test_provider(
    backend: State<'_, Backend>,
    name: String,
    original: Option<String>,
    entry: Option<serde_json::Map<String, Value>>,
    key: Option<String>,
    secret_headers: Option<BTreeMap<String, String>>,
) -> Res<Value> {
    backend.test_provider(ProviderEdit {
        name,
        original,
        entry: entry.unwrap_or_default(),
        key,
        secret_headers: secret_headers.unwrap_or_default(),
    })
}

/// Settings > Plugins: marketplaces and the plugins installed from them (off the main thread: fetching can take a
/// while). See `Backend::plugin_market` for the actions.
#[tauri::command]
async fn plugin_market(backend: State<'_, Backend>, action: String, args: Option<Value>) -> Res<Value> {
    backend.plugin_market(&action, args.unwrap_or(Value::Null))
}

/// A project's page beyond its chats: agents and their runs, skills, plugins, memory and context (see
/// `Backend::project_page` for the actions).
#[tauri::command]
async fn project_page(backend: State<'_, Backend>, action: String, args: Option<Value>) -> Res<Value> {
    backend.project_page(&action, args.unwrap_or(Value::Null))
}

/// An installed workbench's settings section (see `Backend::workbench_settings` for the actions).
#[tauri::command]
async fn workbench_settings(backend: State<'_, Backend>, action: String, args: Option<Value>) -> Res<Value> {
    backend.workbench_settings(&action, args.unwrap_or(Value::Null))
}

/// A project's MCP servers (see `Backend::project_mcp` for the actions).
#[tauri::command]
async fn project_mcp(backend: State<'_, Backend>, action: String, args: Option<Value>) -> Res<Value> {
    backend.project_mcp(&action, args.unwrap_or(Value::Null))
}

/// The Scheduled page: recurring sessions (see `Backend::schedules` for the actions).
#[tauri::command]
async fn schedules(backend: State<'_, Backend>, action: String, args: Option<Value>) -> Res<Value> {
    backend.schedules(&action, args.unwrap_or(Value::Null))
}

/// The folders in one folder, here or on an SSH host: the folder browser a project's folders are picked with.
#[tauri::command]
async fn browse_folder(
    backend: State<'_, Backend>,
    host: Option<String>,
    path: Option<String>,
    hidden: Option<bool>,
    name: Option<String>,
) -> Res<Value> {
    backend.browse_folder(leeway_app::backend::Browse { host, path, hidden: hidden.unwrap_or(false), name })
}

/// Settings > SSH hosts (see `Backend::hosts` for the actions).
#[tauri::command]
async fn hosts(backend: State<'_, Backend>, action: String, args: Option<Value>) -> Res<Value> {
    backend.hosts(&action, args.unwrap_or(Value::Null))
}

/// The Dev workbench's review panel: branches, the files that differ between two sides and one file's diff (off the
/// main thread: a big diff takes a moment). See `leeway_app::review` for the actions.
#[tauri::command]
async fn review(backend: State<'_, Backend>, action: String, args: Option<Value>) -> Res<Value> {
    backend.review(&action, args.unwrap_or(Value::Null))
}

/// Summarize the older part of the conversation now.
#[tauri::command]
fn compact(backend: State<'_, Backend>) -> Res<()> {
    backend.compact()
}

/// The threads a session started, and the session that started it, for a thread.
#[tauri::command]
async fn session_threads(backend: State<'_, Backend>, id: String) -> Res<SessionThreads> {
    backend.session_threads(&id)
}

/// Every tool call waiting for the person's approval, in sessions, threads and scheduled runs.
#[tauri::command]
fn waiting_on_you(backend: State<'_, Backend>) -> Res<Vec<WaitingItem>> {
    backend.waiting_on_you()
}

/// Stop the turn running in a session, open or in the background.
#[tauri::command]
fn stop_session(backend: State<'_, Backend>, id: String) -> Res<bool> {
    backend.stop_session(&id)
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

/// Try again to reach an MCP server that an open session gave up on.
#[tauri::command]
async fn mcp_retry(backend: State<'_, Backend>, server: String) -> Res<Vec<McpServerInfo>> {
    backend.mcp_retry(&server)
}

#[tauri::command]
async fn mcp_logout(backend: State<'_, Backend>, server: String) -> Res<Vec<McpServerInfo>> {
    backend.mcp_logout(&server)
}

/// Open a terminal: in a project's working folder (on its host when the project is on another computer), else in the
/// open session's folder. Its output arrives as `terminal_output` events. The terminal commands run off the main
/// thread, since a host's terminals are reached over the network.
#[tauri::command(rename_all = "snake_case")]
async fn terminal_open(
    backend: State<'_, Backend>,
    project: Option<String>,
    cols: Option<u16>,
    rows: Option<u16>,
    scrollback: Option<u32>,
    charset: Option<String>,
) -> Res<TerminalInfo> {
    backend.terminal_open(project.as_deref(), cols.unwrap_or(80), rows.unwrap_or(24), scrollback, charset.as_deref())
}

#[tauri::command]
async fn terminal_write(backend: State<'_, Backend>, id: u64, data: String, charset: Option<String>) -> Res<()> {
    backend.terminal_write(id, &data, charset.as_deref())
}

#[tauri::command]
async fn terminal_resize(backend: State<'_, Backend>, id: u64, cols: u16, rows: u16) -> Res<()> {
    backend.terminal_resize(id, cols, rows)
}

#[tauri::command]
async fn terminal_close(backend: State<'_, Backend>, id: u64) -> Res<()> {
    backend.terminal_close(id)
}

#[tauri::command]
async fn terminal_list(backend: State<'_, Backend>) -> Res<Vec<TerminalInfo>> {
    backend.terminal_list()
}

/// A terminal's recent output, for a window that shows it again.
#[tauri::command]
async fn terminal_buffer(backend: State<'_, Backend>, id: u64) -> Res<Buffer> {
    backend.terminal_buffer(id)
}

/// A chat's browser tabs (see `leeway_app::browsers`). The live page arrives as `browser_frame` events while a tab
/// is shown, and changes to a tab as `browser_tab` and `browser_closed`.
#[tauri::command]
fn browser_tabs(session: String) -> Vec<Value> {
    leeway_app::browsers::tabs(&session)
}

#[tauri::command]
async fn browser_open(
    session: Option<String>,
    key: Option<String>,
    project: Option<String>,
    url: Option<String>,
) -> Res<Value> {
    leeway_app::browsers::open(session.as_deref(), key.as_deref(), project.as_deref(), url.as_deref())
}

#[tauri::command]
fn browser_adopt(key: String, session: String) -> Res<()> {
    leeway_app::browsers::adopt(&key, &session)
}

#[tauri::command]
async fn browser_close(tab: String) -> Res<()> {
    leeway_app::browsers::close(&tab)
}

#[tauri::command]
async fn browser_go(tab: String, action: String, url: Option<String>) -> Res<()> {
    leeway_app::browsers::go(&tab, &action, url.as_deref())
}

#[tauri::command]
async fn browser_show(tab: String, width: u32, height: u32, scale: Option<f64>) -> Res<()> {
    leeway_app::browsers::show(&tab, width, height, scale.unwrap_or(1.0))
}

#[tauri::command]
async fn browser_hide(tab: String) -> Res<()> {
    leeway_app::browsers::hide(&tab)
}

#[tauri::command]
fn browser_input(tab: String, kind: String, params: Value) -> Res<()> {
    leeway_app::browsers::input(&tab, &kind, params)
}

#[tauri::command]
fn browser_control(tab: String, take: bool) -> Res<()> {
    leeway_app::browsers::control(&tab, take)
}

#[tauri::command]
async fn browser_dialog(tab: String, accept: bool, text: Option<String>) -> Res<()> {
    leeway_app::browsers::dialog(&tab, accept, text.as_deref())
}

#[tauri::command]
async fn browser_window(tab: String, open: bool) -> Res<()> {
    leeway_app::browsers::window(&tab, open)
}

#[tauri::command]
async fn browser_data(project: Option<String>) -> Res<Value> {
    leeway_app::browsers::data(project.as_deref())
}

#[tauri::command]
async fn browser_clear(project: Option<String>) -> Res<Value> {
    leeway_app::browsers::clear(project.as_deref())
}

/// The page in a tab opened a file picker: the person picks files on this computer, and they go to the page.
#[tauri::command]
async fn browser_choose_files(app: AppHandle, tab: String, multiple: bool) -> Res<()> {
    use tauri_plugin_dialog::DialogExt;
    let d = app.dialog().file();
    let picked: Option<Vec<String>> = if multiple {
        d.blocking_pick_files()
            .map(|f| f.into_iter().filter_map(|p| p.into_path().ok()).map(|p| p.display().to_string()).collect())
    } else {
        d.blocking_pick_file().and_then(|p| p.into_path().ok()).map(|p| vec![p.display().to_string()])
    };
    leeway_app::browsers::choose_files(&tab, picked)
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

// Review comments on diffs (docs/review-comments.md). `workdir` is optional: the open session's working folder.

#[tauri::command(rename_all = "snake_case")]
fn review_threads(
    backend: State<'_, Backend>,
    workdir: Option<String>,
    diff: Option<DiffRef>,
    include_resolved: Option<bool>,
) -> Res<ReviewList> {
    backend.review_threads(workdir.as_deref(), diff.as_ref(), include_resolved.unwrap_or(false))
}

#[tauri::command(rename_all = "snake_case")]
fn review_add(backend: State<'_, Backend>, workdir: Option<String>, anchor: Anchor, body: String) -> Res<Thread> {
    backend.review_add(workdir.as_deref(), anchor, &body)
}

#[tauri::command(rename_all = "snake_case")]
fn review_reply(backend: State<'_, Backend>, workdir: Option<String>, thread: String, body: String) -> Res<Thread> {
    backend.review_reply(workdir.as_deref(), &thread, &body)
}

#[tauri::command(rename_all = "snake_case")]
fn review_edit(
    backend: State<'_, Backend>,
    workdir: Option<String>,
    thread: String,
    comment: String,
    body: String,
) -> Res<Thread> {
    backend.review_edit(workdir.as_deref(), &thread, &comment, &body)
}

#[tauri::command(rename_all = "snake_case")]
fn review_delete(
    backend: State<'_, Backend>,
    workdir: Option<String>,
    thread: String,
    comment: String,
) -> Res<Option<Thread>> {
    backend.review_delete(workdir.as_deref(), &thread, &comment)
}

#[tauri::command(rename_all = "snake_case")]
fn review_resolve(backend: State<'_, Backend>, workdir: Option<String>, thread: String, resolved: bool) -> Res<Thread> {
    backend.review_resolve(workdir.as_deref(), &thread, resolved)
}

#[tauri::command(rename_all = "snake_case")]
fn review_send(
    backend: State<'_, Backend>,
    workdir: Option<String>,
    threads: Option<Vec<String>>,
    diff: Option<DiffRef>,
) -> Res<usize> {
    backend.review_send(workdir.as_deref(), threads.as_deref(), diff.as_ref())
}

fn main() {
    // Inside a sandboxed command's own network, this program carries its connections to the proxy (see leeway-sandbox).
    leeway_core::sandbox::sb::net::relay_if_asked();
    // `ssh` runs this program to ask for a host's password (see leeway_app::secrets): answer and exit.
    leeway_app::secrets::askpass_if_asked();
    // Started as the terminal keeper, which runs the window's terminals so they outlive the app (see
    // leeway_app::keeper): serve and exit.
    leeway_app::keeper::run_if_asked();
    // What the app runs into (servers that didn't start, crashes) goes to ~/.leeway/logs, since there's no terminal;
    // started with --debug, debug lines go there too.
    let debug = std::env::args().skip(1).any(|a| a == "--debug");
    leeway_app::settings::DesktopSettings::load(&leeway_core::config::home()).logs.start_log("desktop", false, debug);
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
    let plugins =
        catalog().iter().map(|p| PluginInfo { name: p.name().into(), description: p.description().into() }).collect();
    let backend = Backend::new(leeway_app::standard_registry(catalog), plugins, sink);
    // Scheduled sessions run while the app is open (and, with `leeway scheduler install`, while it is closed).
    backend.start_scheduler("app");
    backend.start_hosts();
    // Terminals on this computer keep running after the app quits, and come back when it opens again.
    backend.keep_terminals();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        // The shortcut that starts talking to the primary bot from anywhere (see talk.rs).
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(backend)
        // Artifact files for the window's images and players (see leeway_app::media): read off the main thread, a
        // range at a time.
        // The open session's own pictures and videos come the same way, under file/ (see leeway_app::media::serve_file).
        .register_asynchronous_uri_scheme_protocol("leeway-media", |ctx, request, responder| {
            let path = request.uri().path().to_string();
            let range = request.headers().get("range").and_then(|v| v.to_str().ok()).map(str::to_string);
            let app = ctx.app_handle().clone();
            std::thread::spawn(move || {
                let r = match path.strip_prefix("/file") {
                    Some(rest) if rest.starts_with('/') => app.state::<Backend>().serve_file(rest, range.as_deref()),
                    _ => app.state::<Backend>().serve_artifact(&path, range.as_deref()),
                };
                let mut b = tauri::http::Response::builder().status(r.status);
                for (k, v) in &r.headers {
                    b = b.header(*k, v.as_str());
                }
                let res = b.body(r.body).unwrap_or_else(|_| tauri::http::Response::new(Vec::new()));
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
            get_app_info,
            save_settings,
            use_key_store,
            log_message,
            list_sessions,
            session_threads,
            waiting_on_you,
            stop_session,
            notify,
            new_session,
            archive_session,
            rename_session,
            pin_session,
            set_session_view,
            delete_session,
            running_sessions,
            mark_seen,
            list_projects,
            project_at,
            create_project,
            update_project,
            remove_project,
            project_network,
            archive_project_chats,
            archive_sessions,
            delete_sessions,
            list_sections,
            create_section,
            rename_section,
            move_section,
            remove_section,
            open_project_folder,
            resume_session,
            hook_stats,
            fork_session,
            fork_before_message,
            fork_copy,
            list_bookmarks,
            add_bookmark,
            remove_bookmark,
            review_threads,
            review_add,
            review_reply,
            review_edit,
            review_delete,
            review_resolve,
            review_send,
            send_message,
            undo,
            edit_message,
            set_model,
            set_permission,
            slash_commands,
            session_activity,
            session_spend,
            memory_file,
            save_activity_file,
            open_folder,
            list_workbenches,
            install_workbench,
            uninstall_workbench,
            session_workbenches,
            workbench_panel,
            files,
            artifacts,
            project_page,
            library,
            experiments,
            security,
            studio,
            paper,
            open_artifact,
            plugin_market,
            project_mcp,
            workbench_settings,
            schedules,
            hosts,
            review,
            provider_models,
            check_model,
            save_provider,
            remove_provider,
            test_provider,
            list_skills,
            compact,
            interrupt,
            answer_approval,
            chatgpt_login,
            chatgpt_logout,
            mcp_login,
            mcp_logout,
            mcp_retry,
            terminal_open,
            terminal_write,
            terminal_resize,
            terminal_close,
            terminal_list,
            terminal_buffer,
            browser_tabs,
            browser_open,
            open_link,
            browser_adopt,
            browser_close,
            browser_go,
            browser_show,
            browser_hide,
            browser_input,
            browser_control,
            browser_window,
            browser_data,
            browser_clear,
            browser_choose_files,
            browser_dialog,
            pick_folder,
            browse_folder,
            list_bots,
            get_bot,
            create_bot,
            update_bot,
            remove_bot,
            bot_chat,
            bot_dismiss,
            add_task,
            complete_task,
            chat_suggestions,
            configured_models,
            read_session,
            send_to_session,
            edit_session_message,
            set_session_model,
            set_session_permission,
            notifications,
            notifications_read,
            notifications_due,
            voice_status,
            voice_start,
            voice_stop,
            voice_poll,
            voice_hush,
            web_devices,
            web_sign_out,
            talk_setup,
            talk_shortcut,
            talk_start,
            island_fit,
            island_hide
        ])
        .build(tauri::generate_context!())
        .expect("error while running the Leeway desktop app")
        .run(|_app, event| {
            // The browser's Chromes close with the app.
            if let tauri::RunEvent::Exit = event {
                leeway_app::browsers::shutdown();
            }
        });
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
