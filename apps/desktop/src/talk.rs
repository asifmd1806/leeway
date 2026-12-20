//! Talking to a bot from anywhere: the menu bar's menu, the shortcut for the primary bot, and the island, the small
//! window over the whole screen that listens and answers, over Leeway and every other app.
//!
//! The window hands over its bots for the menu and the shortcut from Settings > Voice with [`talk_setup`].
//! Picking a bot in the menu, pressing the shortcut, or starting voice mode in the window ([`talk_start`]) opens the
//! island on the screen under the pointer. Settings > Voice
//! picks how it looks (joined to the edge like the notch, a rounded panel, or a dot) and where it opens (top centre,
//! top right, or bottom centre above the taskbar or dock). The island draws itself (the window's page with the
//! island's label) and asks to be resized with [`island_fit`] as it grows, and to go away with [`island_hide`]. It
//! tells the main window how the talk goes through "leeway://talk-state", for the window's Talk buttons.

use serde::Deserialize;
use serde_json::json;
use std::sync::Mutex;
use tauri::image::Image;
use tauri::menu::{IconMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

/// The island's window.
pub const ISLAND: &str = "island";
const TRAY: &str = "talk";
/// What the island listens for: the bot to talk to (null for the primary one), and its look and place.
const TO_ISLAND: &str = "leeway://talk-island";

/// The shortcut registered now.
static SHORTCUT: Mutex<Option<String>> = Mutex::new(None);
/// The island's look and place from Settings > Voice (see `leeway_voice::PANEL_STYLES` and `PANEL_PLACES`).
static PANEL: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));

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
    let mut tray =
        TrayIconBuilder::with_id(TRAY).tooltip("Leeway").show_menu_on_left_click(true).on_menu_event(|app, e| {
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

/// The bots for the menu bar's menu (the primary one first, with the shortcut beside it), the shortcut to register,
/// and the island's look and place. No bots hides the menu; no shortcut lets go of the one registered.
#[tauri::command]
pub async fn talk_setup(
    app: AppHandle,
    bots: Vec<MenuBot>,
    shortcut: Option<String>,
    style: Option<String>,
    place: Option<String>,
) -> Result<(), String> {
    if let Ok(mut p) = PANEL.lock() {
        *p = (style.unwrap_or_default(), place.unwrap_or_default());
    }
    menu(&app, &bots, shortcut.as_deref().filter(|s| !s.trim().is_empty())).map_err(|e| e.to_string())?;
    set_shortcut(&app, shortcut.as_deref())
}

/// Register `shortcut` in place of the one registered now, for Settings > Voice to try a new one before it is
/// saved. Refused, keeping the old one, when another app holds it.
#[tauri::command]
pub async fn talk_shortcut(app: AppHandle, shortcut: Option<String>) -> Result<(), String> {
    set_shortcut(&app, shortcut.as_deref())
}

/// Size the island to what it shows, in logical pixels, and keep it in its place on the screen.
#[tauri::command]
pub async fn island_fit(app: AppHandle, width: f64, height: f64) -> Result<(), String> {
    let w = app.get_webview_window(ISLAND).ok_or("no island")?;
    w.set_size(LogicalSize::new(width, height)).map_err(|e| e.to_string())?;
    place(&app, &w, width, height);
    Ok(())
}

#[tauri::command]
pub async fn island_hide(app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(ISLAND) {
        w.hide().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Start talking to `bot` (the primary one when none) in the island, from the window's Talk buttons.
#[tauri::command]
pub async fn talk_start(app: AppHandle, bot: Option<String>) -> Result<(), String> {
    talk(&app, bot);
    Ok(())
}

/// Start listening to `bot` (the primary one when none) in the island, over whatever is on the screen.
pub fn talk(app: &AppHandle, bot: Option<String>) {
    let (style, place_at) = panel();
    if let Some(w) = app.get_webview_window(ISLAND) {
        let (width, height) = w
            .outer_size()
            .ok()
            .zip(w.scale_factor().ok())
            .map(|(s, f)| (s.width as f64 / f, s.height as f64 / f))
            .unwrap_or((300.0, 32.0));
        place(app, &w, width, height);
        let _ = w.show();
        let _ = app.emit_to(ISLAND, TO_ISLAND, json!({ "bot": bot, "style": style, "place": place_at }));
    }
}

/// The island's look and place, each its default when Settings > Voice hasn't handed one over.
fn panel() -> (String, String) {
    let (style, place) = PANEL.lock().map(|p| p.clone()).unwrap_or_default();
    let style = if leeway_voice::PANEL_STYLES.contains(&style.as_str()) {
        style
    } else {
        leeway_voice::default_panel_style().into()
    };
    let place =
        if leeway_voice::PANEL_PLACES.contains(&place.as_str()) { place } else { leeway_voice::PANEL_PLACES[0].into() };
    (style, place)
}

/// Where the island goes, in physical pixels: `full` is the screen, `area` the part of it apps use (without the menu
/// bar, the dock or the taskbar), `size` the island's. The notch is joined to the screen's edge (on a Mac, over the
/// menu bar at the top); the others float a little way in from the edge of `area`. The window's sides are see-through
/// margins, so at the right it can sit against the edge.
fn spot(style: &str, place: &str, full: Rect, area: Rect, size: (f64, f64), scale: f64, mac: bool) -> (f64, f64) {
    let notch = style == "notch";
    let gap = if notch { 0.0 } else { 8.0 * scale };
    let middle = |r: Rect| r.x + (r.w - size.0) / 2.0;
    match place {
        "top-right" => (area.x + area.w - size.0, if notch && mac { full.y } else { area.y + gap }),
        "bottom-centre" => (middle(area), area.y + area.h - size.1 - gap),
        _ if notch && mac => (middle(full), full.y),
        _ => (middle(area), area.y + gap),
    }
}

/// A part of a screen in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// Put the island, `width` by `height` logical pixels, in its place on the screen under the pointer (or the main
/// one), as [`spot`] works out.
fn place(app: &AppHandle, w: &WebviewWindow, width: f64, height: f64) {
    let under = app.cursor_position().ok().and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten());
    let Some(m) = under.or_else(|| app.primary_monitor().ok().flatten()) else { return };
    let scale = m.scale_factor();
    let full = Rect {
        x: m.position().x as f64,
        y: m.position().y as f64,
        w: m.size().width as f64,
        h: m.size().height as f64,
    };
    let wa = m.work_area();
    let area =
        Rect { x: wa.position.x as f64, y: wa.position.y as f64, w: wa.size.width as f64, h: wa.size.height as f64 };
    // A screen that reports no work area is used whole.
    let area = if area.w > 0.0 && area.h > 0.0 { area } else { full };
    let (style, place_at) = panel();
    let (x, y) = spot(&style, &place_at, full, area, (width * scale, height * scale), scale, cfg!(target_os = "macos"));
    let _ = w.set_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));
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
    let on = |app: &AppHandle,
              _: &tauri_plugin_global_shortcut::Shortcut,
              e: tauri_plugin_global_shortcut::ShortcutEvent| {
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
            Err(if parse {
                format!("That shortcut can't be used: {e}")
            } else {
                "Another app already uses this shortcut".into()
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: Rect = Rect { x: 1920.0, y: 0.0, w: 1920.0, h: 1080.0 };

    #[test]
    fn the_island_goes_where_it_is_asked() {
        // A Mac: the menu bar takes 37 px at the top and the dock 80 at the bottom.
        let mac = Rect { x: 1920.0, y: 37.0, w: 1920.0, h: 963.0 };
        let size = (400.0, 60.0);
        assert_eq!(spot("notch", "top-centre", FULL, mac, size, 1.0, true), (2680.0, 0.0));
        assert_eq!(spot("rounded", "top-centre", FULL, mac, size, 1.0, true), (2680.0, 45.0));
        assert_eq!(spot("dot", "top-right", FULL, mac, size, 1.0, true), (3440.0, 45.0));
        assert_eq!(spot("rounded", "bottom-centre", FULL, mac, size, 1.0, true), (2680.0, 932.0));
        // Windows: the taskbar takes 48 px at the bottom; the notch sits on it.
        let win = Rect { x: 1920.0, y: 0.0, w: 1920.0, h: 1032.0 };
        assert_eq!(spot("notch", "bottom-centre", FULL, win, size, 1.0, false), (2680.0, 972.0));
        assert_eq!(spot("notch", "top-centre", FULL, win, size, 1.0, false), (2680.0, 0.0));
        assert_eq!(spot("rounded", "top-centre", FULL, win, size, 2.0, false), (2680.0, 16.0));
    }
}
