//! The faces titles are set in: the system's fonts and the person's own, the title families that come with
//! Cutlass's code, and its symbol faces for signs no other face has.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

pub use cutlass_playback::FaceTable;

/// The faces new text starts in, best first.
const DEFAULT_FACES: &[&str] =
    &["Arial.ttf", "arial.ttf", "Geneva.ttf", "NewYork.ttf", "DejaVuSans.ttf", "LiberationSans-Regular.ttf"];

/// The folders fonts are looked for in, on this system.
fn folders() -> Vec<PathBuf> {
    let mut folders = Vec::new();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        folders.push(PathBuf::from("/System/Library/Fonts"));
        folders.push(PathBuf::from("/Library/Fonts"));
        folders.extend(home.map(|h| h.join("Library/Fonts")));
    } else if cfg!(target_os = "windows") {
        let windows = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
        folders.push(windows.join("Fonts"));
        folders.extend(std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("Microsoft\\Windows\\Fonts")));
    } else {
        folders.push(PathBuf::from("/usr/share/fonts"));
        folders.push(PathBuf::from("/usr/local/share/fonts"));
        if let Some(h) = home {
            folders.push(h.join(".fonts"));
            folders.push(h.join(".local/share/fonts"));
        }
    }
    folders
}

/// The faces found on this computer, looked for once.
pub fn installed() -> Arc<FaceTable> {
    static FACES: OnceLock<Arc<FaceTable>> = OnceLock::new();
    Arc::clone(FACES.get_or_init(|| {
        let bundled: Vec<(&str, &'static [u8])> = cutlass_fonts::files().collect();
        let symbols: Vec<(&str, &'static [u8])> = cutlass_fonts::symbol_files().collect();
        Arc::new(FaceTable::scan(&folders()).with_bundled(&bundled).with_built_in(&symbols).preferring(DEFAULT_FACES))
    }))
}
