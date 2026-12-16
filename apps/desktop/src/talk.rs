//! Talking to a bot from anywhere: the menu bar's menu, the shortcut for the primary bot, and the island at the top
//! of the screen that listens and answers while Leeway is in the background.
//!
//! The window hands over its bots for the menu and the shortcut from Settings > Voice models with [`talk_setup`].
//! Picking a bot in the menu, or pressing the shortcut, starts listening to it: in the window's own panel when Leeway
//! is in front, otherwise in the island, a small window over the top centre of the screen (over the menu bar on a
//! Mac). The island draws itself (the window's page with the island's label) and asks to be resized with
//! [`island_fit`] as it grows, and to go away with [`island_hide`].

use serde::Deserialize;
use serde_json::json;
use std::sync::Mutex;
use tauri::image::Image;
use tauri::menu::{IconMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

/// The island's window.
pub const ISLAND: &str = "island";
const TRAY: &str = "talk";
/// What the window's own panel and the island listen for: the bot to talk to (null for the primary one).
const TO_WINDOW: &str = "leeway://talk-window";
const TO_ISLAND: &str = "leeway://talk-island";

/// The shortcut registered now.
static SHORTCUT: Mutex<Option<String>> = Mutex::new(None);

/// A bot as the menu shows it: its picture as PNG bytes, drawn by the window.
#[derive(Deserialize)]
pub struct MenuBot {
    id: String,
    name: String,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    picture: Option<Vec<u8>>,
}

/// Make the island (hidden until it is needed) and the menu bar's icon (hidden until the window hands over bots).
pub fn setup(app: &tauri::App) -> tauri::Result<()> {
    let island = WebviewWindowBuilder::new(app, ISLAND, WebviewUrl::App("index.html".into()))
        .title("Leeway")
        .inner_size(300.0, 32.0)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build()?;
    #[cfg(target_os = "macos")]
    above_menu_bar(&island);
    #[cfg(not(target_os = "macos"))]
    let _ = island;
    let mut tray = TrayIconBuilder::with_id(TRAY).tooltip("Leeway").show_menu_on_left_click(true).on_menu_event(|app, e| {
        let id = e.id().as_ref();
        if id == "open" {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        } else if let Some(bot) = id.strip_prefix("talk:") {
            talk(app, Some(bot.to_string()));
        }
    });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    let tray = tray.build(app)?;
    let _ = tray.set_visible(false);
    Ok(())
}

/// The bots for the menu bar's menu (the primary one first, with the shortcut beside it), and the shortcut to
/// register. No bots hides the menu; no shortcut lets go of the one registered.
#[tauri::command]
pub async fn talk_setup(app: AppHandle, bots: Vec<MenuBot>, shortcut: Option<String>) -> Result<(), String> {
    menu(&app, &bots, shortcut.as_deref().filter(|s| !s.trim().is_empty())).map_err(|e| e.to_string())?;
    set_shortcut(&app, shortcut.as_deref())
}

/// Register `shortcut` in place of the one registered now, for Settings > Voice models to try a new one before it is
/// saved. Refused, keeping the old one, when another app holds it.
#[tauri::command]
pub async fn talk_shortcut(app: AppHandle, shortcut: Option<String>) -> Result<(), String> {
    set_shortcut(&app, shortcut.as_deref())
}

/// Size the island to what it shows, in logical pixels, and keep it at the top centre of the screen.
#[tauri::command]
pub async fn island_fit(app: AppHandle, width: f64, height: f64) -> Result<(), String> {
    let w = app.get_webview_window(ISLAND).ok_or("no island")?;
    w.set_size(LogicalSize::new(width, height)).map_err(|e| e.to_string())?;
    place(&app, &w, width);
    Ok(())
}

#[tauri::command]
pub async fn island_hide(app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(ISLAND) {
        w.hide().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Start listening to `bot` (the primary one when none): in the window's panel when Leeway is in front, otherwise in
/// the island.
pub fn talk(app: &AppHandle, bot: Option<String>) {
    let front = app.get_webview_window("main").is_some_and(|w| {
        w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false) && w.is_focused().unwrap_or(false)
    });
    let payload = json!({ "bot": bot });
    if front {
        let _ = app.emit_to("main", TO_WINDOW, payload);
        return;
    }
    if let Some(w) = app.get_webview_window(ISLAND) {
        let width = w.outer_size().ok().zip(w.scale_factor().ok()).map(|(s, f)| s.width as f64 / f).unwrap_or(300.0);
        place(app, &w, width);
        let _ = w.show();
        let _ = app.emit_to(ISLAND, TO_ISLAND, payload);
    }
}

/// Put the island at the top centre of the screen under the pointer (or the main one), `width` logical pixels wide.
/// On a Mac it sits over the menu bar, joined to the top edge like the notch; elsewhere just under the top edge.
fn place(app: &AppHandle, w: &WebviewWindow, width: f64) {
    let under = app.cursor_position().ok().and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten());
    let Some(m) = under.or_else(|| app.primary_monitor().ok().flatten()) else { return };
    let scale = m.scale_factor();
    let x = m.position().x as f64 + (m.size().width as f64 - width * scale) / 2.0;
    let top = if cfg!(target_os = "macos") { 0.0 } else { 8.0 * scale };
    let _ = w.set_position(PhysicalPosition::new(x.round() as i32, (m.position().y as f64 + top).round() as i32));
}

/// Above the menu bar and on every desktop, also over an app in full screen, without a shadow.
#[cfg(target_os = "macos")]
fn above_menu_bar(w: &WebviewWindow) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    // NSMainMenuWindowLevel is 24; the island goes one above it.
    const LEVEL: isize = 25;
    // NSWindowCollectionBehaviorCanJoinAllSpaces | Stationary | FullScreenAuxiliary.
    const BEHAVIOR: usize = 1 | 16 | 256;
    let Ok(ns) = w.ns_window() else { return };
    let ns = ns as *mut AnyObject;
    if ns.is_null() {
        return;
    }
    // SAFETY: `ns` is the island's NSWindow, alive as long as the window, and this runs on the main thread (setup).
    unsafe {
        let _: () = msg_send![ns, setLevel: LEVEL];
        let _: () = msg_send![ns, setCollectionBehavior: BEHAVIOR];
        let _: () = msg_send![ns, setHasShadow: false];
    }
}

fn menu(app: &AppHandle, bots: &[MenuBot], shortcut: Option<&str>) -> tauri::Result<()> {
    let Some(tray) = app.tray_by_id(TRAY) else { return Ok(()) };
    if bots.is_empty() {
        tray.set_menu(None::<Menu<tauri::Wry>>)?;
        return tray.set_visible(false);
    }
    let menu = Menu::new(app)?;
    let icon = |b: &MenuBot| b.picture.as_deref().and_then(|p| Image::from_bytes(p).ok());
    let primary = bots.iter().find(|b| b.primary);
    if let Some(b) = primary {
        let (id, text) = (format!("talk:{}", b.id), format!("Talk to {}", b.name));
        // A shortcut the menu can't show is left off it.
        let item = IconMenuItem::with_id(app, &id, &text, true, icon(b), shortcut)
            .or_else(|_| IconMenuItem::with_id(app, &id, &text, true, icon(b), None::<&str>))?;
        menu.append(&item)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }
    let others: Vec<&MenuBot> = bots.iter().filter(|b| !b.primary).collect();
    for b in &others {
        let item = IconMenuItem::with_id(app, format!("talk:{}", b.id), &b.name, true, icon(b), None::<&str>)?;
        menu.append(&item)?;
    }
    if !others.is_empty() {
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }
    menu.append(&MenuItem::with_id(app, "open", "Open Leeway", true, None::<&str>)?)?;
    tray.set_menu(Some(menu))?;
    tray.set_visible(true)
}

/// Register `new` (trimmed; empty for none) in place of the shortcut registered now. When it can't be registered,
/// the old one is registered again and the reason comes back.
fn set_shortcut(app: &AppHandle, new: Option<&str>) -> Result<(), String> {
    let new = new.map(str::trim).filter(|s| !s.is_empty());
    let mut now = SHORTCUT.lock().unwrap_or_else(|p| p.into_inner());
    if now.as_deref() == new {
        return Ok(());
    }
    let gs = app.global_shortcut();
    let old = now.take();
    if let Some(o) = &old {
        let _ = gs.unregister(o.as_str());
    }
    let Some(new) = new else { return Ok(()) };
    let on = |app: &AppHandle, _: &tauri_plugin_global_shortcut::Shortcut, e: tauri_plugin_global_shortcut::ShortcutEvent| {
        if e.state == ShortcutState::Pressed {
            talk(app, None);
        }
    };
    match gs.on_shortcut(new, on) {
        Ok(()) => {
            *now = Some(new.to_string());
            Ok(())
        }
        Err(e) => {
            if let Some(o) = old {
                if gs.on_shortcut(o.as_str(), on).is_ok() {
                    *now = Some(o);
                }
            }
            let parse = new.parse::<tauri_plugin_global_shortcut::Shortcut>().is_err();
            Err(if parse { format!("That shortcut can't be used: {e}") } else { "Another app already uses this shortcut".into() })
        }
    }
}
