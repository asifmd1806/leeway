//! Leeway desktop: the Leeway agent in a window. It links `leeway-core` and `leeway-providers` directly, so a
//! session here is the same session the CLI uses (`~/.leeway/sessions/<id>/`), and either can resume it.

#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod history;
mod settings;
mod shellpath;
mod worker;

use history::Entry;
use leeway_core::plugin::{Plugin, Registry};
use leeway_core::session::Session;
use leeway_core::Config;
use serde::Serialize;
use serde_json::Value;
use settings::{DesktopSettings, KeyStore};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, State};
use worker::{Cmd, RegistryFn, Shared, Start, UiEvent};

/// The event every session update arrives on in the window.
const EVENT: &str = "leeway://event";

/// Plugins compiled into the app. Add yours here (and as a Cargo dependency), as in the CLI.
fn catalog() -> Vec<Box<dyn Plugin>> {
    vec![Box::new(leeway_plugin_example::ExamplePlugin)]
}

struct Open {
    id: u64,
    tx: Sender<Cmd>,
    shared: Arc<Shared>,
}

struct AppState {
    open: Mutex<Option<Open>>,
    next_id: AtomicU64,
    approve: Arc<AtomicBool>,
    keys: Mutex<KeyStore>,
}

type Res<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn home() -> PathBuf {
    leeway_core::config::home()
}

/// The registry a session gets: core parts, the built-in providers, the plugins its config enables, and the desktop
/// hook. Built the same way as the CLI's.
fn registry_fn(shared: Arc<Shared>) -> RegistryFn {
    Arc::new(move |config: &Config, cwd: &Path| {
        let mut r = base_registry(config, cwd)?;
        r.add_hook(Arc::new(worker::DesktopHook { shared: shared.clone() }));
        Ok(r)
    })
}

fn base_registry(config: &Config, cwd: &Path) -> anyhow::Result<Registry> {
    let mut r = Registry::core(config, cwd);
    r.install(&leeway_providers::BuiltinProviders, config)?;
    let mut wanted = config.plugins.clone();
    wanted.sort();
    wanted.dedup();
    let cat = catalog();
    for name in wanted {
        let p = cat
            .iter()
            .find(|p| p.name() == name)
            .ok_or_else(|| anyhow::anyhow!("unknown plugin {name:?}; this app has: {}", plugin_names().join(", ")))?;
        r.install(p.as_ref(), config)?;
    }
    Ok(r)
}

fn plugin_names() -> Vec<String> {
    catalog().iter().map(|p| p.name().to_string()).collect()
}

/// Settings for a new session: the person's config.json, then the app's settings. Picking a provider without a
/// model picks that provider's default model, as the CLI does.
fn new_config(s: &DesktopSettings, workdir: &Path) -> anyhow::Result<Config> {
    let home_layer = Config::read_layer(&home().join("config.json"))?;
    let mut cfg = Config::layered(&[home_layer.clone(), s.layer()])?;
    let mut plugins = cfg.plugins.clone();
    plugins.extend(s.plugins.iter().cloned());
    plugins.sort();
    plugins.dedup();
    cfg.plugins = plugins;
    if s.provider.is_some() && s.model.is_none() {
        let probe = base_registry(&cfg, workdir)?;
        if let Some(m) = probe.provider_factory(&cfg.provider).and_then(|f| f.default_model().map(str::to_string)) {
            if home_layer.get("provider") != Some(&Value::String(cfg.provider.clone())) || home_layer.get("model").is_none() {
                cfg.model = m;
            }
        }
    }
    Ok(cfg)
}

#[derive(Serialize)]
struct ProviderInfo {
    name: String,
    default_model: Option<String>,
    key_env: String,
    key: &'static str,
}

#[derive(Serialize)]
struct PluginInfo {
    name: String,
    description: String,
}

#[derive(Serialize)]
struct AppInfo {
    version: &'static str,
    home: String,
    settings: DesktopSettings,
    /// What a new session would get, after config.json and the app's settings.
    effective: Value,
    providers: Vec<ProviderInfo>,
    plugins: Vec<PluginInfo>,
    /// Status of every key the app knows about: `saved`, `environment` or `missing`.
    keys: BTreeMap<String, &'static str>,
}

fn app_info(state: &AppState) -> Res<AppInfo> {
    let s = DesktopSettings::load(&home());
    let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
    let cfg = new_config(&s, &cwd).map_err(err)?;
    let probe = base_registry(&cfg, &cwd).map_err(err)?;
    let keys = state.keys.lock().map_err(err)?;
    let providers: Vec<ProviderInfo> = probe
        .provider_names()
        .into_iter()
        .map(|name| {
            let key_env =
                settings::key_env(&name, if name == cfg.provider { cfg.api_key_env.as_deref() } else { None });
            ProviderInfo {
                default_model: probe.provider_factory(&name).and_then(|f| f.default_model().map(str::to_string)),
                key: settings::key_status(&keys, &key_env),
                key_env,
                name,
            }
        })
        .collect();
    let mut key_status = BTreeMap::new();
    for p in &providers {
        key_status.insert(p.key_env.clone(), p.key);
    }
    for n in keys.names() {
        key_status.insert(n.clone(), "saved");
    }
    Ok(AppInfo {
        version: leeway_core::VERSION,
        home: home().display().to_string(),
        effective: serde_json::to_value(&cfg).map_err(err)?,
        settings: s,
        providers,
        plugins: catalog()
            .iter()
            .map(|p| PluginInfo { name: p.name().into(), description: p.description().into() })
            .collect(),
        keys: key_status,
    })
}

#[tauri::command]
fn get_app_info(state: State<'_, AppState>) -> Res<AppInfo> {
    app_info(&state)
}

/// Save the Settings panel. `keys` maps a key's variable name to a new key; an empty value removes the saved key.
#[tauri::command]
fn save_settings(state: State<'_, AppState>, settings: DesktopSettings, keys: BTreeMap<String, String>) -> Res<AppInfo> {
    let mut s = settings.normalized();
    if s.last_workdir.is_none() {
        s.last_workdir = DesktopSettings::load(&home()).last_workdir;
    }
    if let Some(p) = &s.provider {
        // Check the provider and plugins before saving, so a typo does not break the next session.
        let mut probe_cfg = Config::layered(&[s.layer()]).map_err(err)?;
        probe_cfg.plugins = s.plugins.clone();
        let probe = base_registry(&probe_cfg, Path::new(".")).map_err(err)?;
        if probe.provider_factory(p).is_none() {
            return Err(format!("unknown provider {p:?}"));
        }
    }
    for name in keys.keys() {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("{name:?} is not an environment variable name"));
        }
    }
    s.save(&home()).map_err(err)?;
    state.approve.store(s.approve_tools, Ordering::SeqCst);
    if !keys.is_empty() {
        let mut ks = state.keys.lock().map_err(err)?;
        for (name, key) in &keys {
            ks.set(name, key);
            leeway_providers::http::set_api_key(name, Some(key.clone()));
        }
        ks.save(&home()).map_err(err)?;
    }
    app_info(&state)
}

#[derive(Serialize)]
struct SessionRow {
    id: String,
    title: Option<String>,
    status: String,
    turns: u64,
    cost: Option<f64>,
    cwd: String,
    updated: f64,
}

/// Sessions, newest first: those started in `workdir`, or all of them.
#[tauri::command]
fn list_sessions(workdir: Option<String>, limit: Option<usize>) -> Vec<SessionRow> {
    let want = workdir.map(PathBuf::from).map(|p| p.canonicalize().unwrap_or(p));
    Session::list(&Session::root())
        .into_iter()
        .filter(|(_, m)| want.as_ref().is_none_or(|w| &m.cwd == w))
        .take(limit.unwrap_or(200))
        .map(|(_, m)| SessionRow {
            id: m.session_id,
            title: m.title,
            status: m.status,
            turns: m.meter.turn,
            cost: m.meter.cost_known.then_some(m.meter.cost_usd),
            cwd: m.cwd.display().to_string(),
            updated: m.updated,
        })
        .collect()
}

#[derive(Serialize)]
struct Opened {
    worker: u64,
    session_id: Option<String>,
    title: Option<String>,
    workdir: String,
    provider: String,
    model: String,
    history: Vec<Entry>,
    meter: String,
    transcript: Option<String>,
}

/// Replace the open session: the old one is interrupted and its thread ends after its current step.
fn install(app: &AppHandle, state: &AppState, start: impl FnOnce(&RegistryFn) -> Res<(Start, Opened)>) -> Res<Opened> {
    let id = state.next_id.fetch_add(1, Ordering::SeqCst) + 1;
    let app2 = app.clone();
    let emit: worker::Emit = Arc::new(move |ev: UiEvent| {
        let mut v = serde_json::to_value(&ev).unwrap_or(Value::Null);
        if let Some(o) = v.as_object_mut() {
            o.insert("worker".into(), id.into());
        }
        let _ = app2.emit(EVENT, v);
    });
    let shared = Arc::new(Shared {
        cancel: Mutex::new(None),
        pending: Mutex::new(None),
        approve: state.approve.clone(),
        busy: AtomicBool::new(false),
        emit,
    });
    let make = registry_fn(shared.clone());
    let (st, mut opened) = start(&make)?;
    opened.worker = id;
    let tx = worker::spawn(st, shared.clone(), make);
    let mut open = state.open.lock().map_err(err)?;
    if let Some(old) = open.take() {
        old.shared.interrupt();
        old.shared.answer(false);
    }
    *open = Some(Open { id, tx, shared });
    Ok(opened)
}

fn check_dir(workdir: &str) -> Res<PathBuf> {
    let p = PathBuf::from(workdir.trim());
    if !p.is_absolute() {
        return Err(format!("{workdir:?} is not an absolute path"));
    }
    if !p.is_dir() {
        return Err(format!("{workdir} is not a folder"));
    }
    p.canonicalize().map_err(err)
}

/// Start a new session in `workdir`. Nothing is written until the first message is sent.
#[tauri::command]
fn new_session(app: AppHandle, state: State<'_, AppState>, workdir: String) -> Res<Opened> {
    let dir = check_dir(&workdir)?;
    let mut s = DesktopSettings::load(&home());
    s.last_workdir = Some(dir.clone());
    s.save(&home()).map_err(err)?;
    let config = new_config(&s, &dir).map_err(err)?;
    install(&app, &state, |_| {
        let opened = Opened {
            worker: 0,
            session_id: None,
            title: None,
            workdir: dir.display().to_string(),
            provider: config.provider.clone(),
            model: config.model.clone(),
            history: vec![],
            meter: String::new(),
            transcript: None,
        };
        Ok((Start::New { config: Box::new(config), workdir: dir }, opened))
    })
}

/// Resume a session by id (a unique prefix is enough).
#[tauri::command]
fn resume_session(app: AppHandle, state: State<'_, AppState>, id: String) -> Res<Opened> {
    let session = Session::find(&Session::root(), id.trim()).map_err(err)?;
    install(&app, &state, |make| {
        let agent = worker::open_agent(session, make).map_err(|e| format!("{e:#}"))?;
        let (history, meter) = worker::snapshot(&agent);
        let opened = Opened {
            worker: 0,
            session_id: Some(agent.meta.session_id.clone()),
            title: agent.meta.title.clone(),
            workdir: agent.workdir().display().to_string(),
            provider: agent.config.provider.clone(),
            model: agent.config.model.clone(),
            history,
            meter,
            transcript: Some(agent.session.transcript_path().display().to_string()),
        };
        Ok((Start::Resume(Box::new(agent)), opened))
    })
}

#[tauri::command]
fn send_message(state: State<'_, AppState>, text: String) -> Res<()> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("the message is empty".into());
    }
    let open = state.open.lock().map_err(err)?;
    let open = open.as_ref().ok_or("no session is open")?;
    if open.shared.busy.swap(true, Ordering::SeqCst) {
        return Err("a turn is still running; wait for it or press Stop".into());
    }
    open.tx.send(Cmd::Send(text)).map_err(|_| {
        open.shared.busy.store(false, Ordering::SeqCst);
        "the session has stopped; open it again".to_string()
    })
}

/// Stop the current turn: a running command is killed and the turn ends after the current model call.
#[tauri::command]
fn interrupt(state: State<'_, AppState>) -> Res<()> {
    if let Some(open) = state.open.lock().map_err(err)?.as_ref() {
        open.shared.interrupt();
    }
    Ok(())
}

/// Allow or decline the tool call waiting for approval.
#[tauri::command]
fn answer_approval(state: State<'_, AppState>, worker: u64, allow: bool) -> Res<bool> {
    let open = state.open.lock().map_err(err)?;
    match open.as_ref() {
        Some(o) if o.id == worker => Ok(o.shared.answer(allow)),
        _ => Ok(false),
    }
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
    let keys = KeyStore::load(&home());
    keys.apply();
    let settings = DesktopSettings::load(&home());
    let state = AppState {
        open: Mutex::new(None),
        next_id: AtomicU64::new(0),
        approve: Arc::new(AtomicBool::new(settings.approve_tools)),
        keys: Mutex::new(keys),
    };
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            save_settings,
            list_sessions,
            new_session,
            resume_session,
            send_message,
            interrupt,
            answer_approval,
            pick_folder
        ])
        .run(tauri::generate_context!())
        .expect("error while running the Leeway desktop app");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_has_the_cli_providers() {
        let r = base_registry(&Config::default(), Path::new(".")).unwrap();
        assert_eq!(r.provider_names(), vec!["anthropic", "azure-openai", "bedrock", "chatgpt", "openai-chat", "openai-responses", "vertex"]);
        let mut c = Config { plugins: vec!["example".into()], ..Default::default() };
        assert!(base_registry(&c, Path::new(".")).unwrap().tools().iter().any(|t| t.spec().name == "clock"));
        c.plugins = vec!["nope".into()];
        assert!(base_registry(&c, Path::new(".")).is_err());
    }
}
