//! Updating the app from inside it, from Leeway's GitHub releases (the window indicator and Settings).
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

/// One pending offer and a single active operation, shared by the app's windows. The mutex is held
/// only to update state; no mutex guard crosses an await. Failed checks keep the prior offer.
#[derive(Default)]
struct Pending {
    update: Option<Update>,
    busy: bool,
}

#[derive(Default)]
pub struct Found(Mutex<Pending>);

/// Release the operation on every return path, including errors and cancellation.
struct Operation<'a> {
    found: &'a Found,
}
impl Drop for Operation<'_> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.found.0.lock() {
            state.busy = false;
        }
    }
}
impl Found {
    fn begin(&self) -> Res<Operation<'_>> {
        let mut state = self.0.lock().map_err(|e| e.to_string())?;
        if state.busy {
            return Err("An update check or installation is already in progress.".into());
        }
        state.busy = true;
        Ok(Operation { found: self })
    }
}

fn can_update(store_managed: bool, debug_build: bool, public_key: Option<&str>) -> bool {
    !store_managed && !debug_build && public_key.is_some_and(|k| !k.trim().is_empty())
}

fn check_version(expected: &str, actual: &str) -> Res<()> {
    if expected != actual {
        Err("The available update changed. Check for updates and confirm the new version first.".into())
    } else {
        Ok(())
    }
}

/// Whether this build can update itself: release builds carry the updater's public key.
fn offered(app: &AppHandle) -> bool {
    // Microsoft Store owns updates for packaged builds, regardless of Tauri configuration.
    can_update(
        cfg!(all(windows, feature = "store-msix")),
        cfg!(debug_assertions),
        app.config().plugins.0.get("updater").and_then(|u| u.get("pubkey")).and_then(Value::as_str),
    )
}

#[tauri::command]
pub fn update_offered(app: AppHandle) -> bool {
    offered(&app)
}

/// Look for a newer release using Tauri's configured endpoint and version comparison. The release description
/// is metadata, not executable content or an independently authenticated signature; the UI renders it as text.
#[tauri::command]
pub async fn update_check(app: AppHandle, found: State<'_, Found>) -> Res<Value> {
    if !offered(&app) {
        return Err("This build doesn't update itself.".into());
    }
    let _operation = found.begin()?;
    // An unreachable endpoint must not hold the hourly monitor in flight indefinitely.
    let mut update = app
        .updater_builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?;
    // The short discovery timeout must not constrain the much larger explicit package download.
    if let Some(update) = &mut update {
        update.timeout = None;
    }
    let version = update.as_ref().map(|u| u.version.clone());
    let notes = update.as_ref().and_then(|u| u.body.as_ref()).filter(|s| !s.trim().is_empty());
    // Bound displayed metadata without interpolating any markup or opening links automatically.
    let notes = notes.map(|s| s.chars().take(32_768).collect::<String>());
    found.0.lock().map_err(|e| e.to_string())?.update = update;
    Ok(json!({ "version": version, "notes": notes }))
}

/// Download the update the last check found, install it and start the app again. The window hears the download's
/// progress as `{"done", "total"}` (`total` is null when the server doesn't say), then `{"installing": true}`.
#[tauri::command]
pub async fn update_install(app: AppHandle, found: State<'_, Found>, version: String) -> Res<()> {
    if !offered(&app) {
        return Err("This build doesn't update itself.".into());
    }
    let _operation = found.begin()?;
    let update = found.0.lock().map_err(|e| e.to_string())?.update.clone().ok_or("Check for updates first.")?;
    check_version(&version, &update.version)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_signed_release_configuration_offers_self_update() {
        assert!(can_update(false, false, Some("publisher-key")));
        assert!(!can_update(true, false, Some("publisher-key")));
        assert!(!can_update(false, true, Some("publisher-key")));
        assert!(!can_update(false, false, None));
        assert!(!can_update(false, false, Some("  ")));
    }

    #[test]
    fn checks_and_installs_share_one_operation_and_require_exact_version() {
        let found = Found::default();
        {
            let _op = found.begin().expect("first operation");
            assert!(found.begin().is_err());
        }
        assert!(found.begin().is_ok());
        assert!(check_version("0.1.309", "0.1.309").is_ok());
        assert!(check_version("0.1.309", "0.1.310").is_err());
    }
}
