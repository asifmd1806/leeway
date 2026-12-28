//! Updating the app from inside it, from Leeway's GitHub releases (Settings, under the version).
//!
//! Each release publishes `latest.json`, which names the newest version and, for each kind of install (the macOS app,
//! the Windows setup program and .msi, the Linux AppImage and .deb), the file to download and its signature. The
//! updater checks the signature against the public key built into the app before it installs anything.
//!
//! Only release builds carry a public key (the release workflow adds it, see .github/workflows/desktop-release.yml),
//! so a build from source never offers to replace itself with a release.
//!
//! Once the new version is installed the app starts again. The new build takes over from the old build's daemon, which
//! hands its running turns to the new one (see `leeway_app::daemon`). On Windows the setup program closes the old
//! program first and starts the new one; the new daemon carries on the turns the old one was running.

use serde_json::{json, Value};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_updater::{Update, UpdaterExt};

type Res<T> = Result<T, String>;

/// The event the download's progress arrives on in the window.
const PROGRESS: &str = "leeway://update";

/// The update the last check found, which Install installs.
#[derive(Default)]
pub struct Found(Mutex<Option<Update>>);

/// Whether this build can update itself: release builds carry the updater's public key.
fn offered(app: &AppHandle) -> bool {
    // Microsoft Store owns updates for packaged builds, regardless of Tauri configuration.
    if cfg!(all(windows, feature = "store-msix")) {
        return false;
    }
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|u| u.get("pubkey"))
        .and_then(Value::as_str)
        .is_some_and(|k| !k.trim().is_empty())
}

#[tauri::command]
pub fn update_offered(app: AppHandle) -> bool {
    offered(&app)
}

/// Look for a newer release: `{"version": "0.1.210"}`, or `{"version": null}` when this is the newest.
#[tauri::command]
pub async fn update_check(app: AppHandle, found: State<'_, Found>) -> Res<Value> {
    if !offered(&app) {
        return Err("This build doesn't update itself.".into());
    }
    let update = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    let version = update.as_ref().map(|u| u.version.clone());
    *found.0.lock().map_err(|e| e.to_string())? = update;
    Ok(json!({ "version": version }))
}

/// Download the update the last check found, install it and start the app again. The window hears the download's
/// progress as `{"done", "total"}` (`total` is null when the server doesn't say), then `{"installing": true}`.
#[tauri::command]
pub async fn update_install(app: AppHandle, found: State<'_, Found>) -> Res<()> {
    if !offered(&app) {
        return Err("This build doesn't update itself.".into());
    }
    let update = found.0.lock().map_err(|e| e.to_string())?.clone().ok_or("Check for updates first.")?;
    let mut done: u64 = 0;
    let bytes = update
        .download(
            |chunk, total| {
                done += chunk as u64;
                let _ = app.emit(PROGRESS, json!({ "done": done, "total": total }));
            },
            || {},
        )
        .await
        .map_err(|e| format!("Couldn't download Leeway {}: {e}", update.version))?;
    let _ = app.emit(PROGRESS, json!({ "installing": true }));
    update.install(bytes).map_err(|e| format!("Couldn't install Leeway {}: {e}", update.version))?;
    app.restart()
}
