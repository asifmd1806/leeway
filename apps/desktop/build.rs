fn main() {
    warn_if_stale(
        &std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR")).join("ui"),
    );
    tauri_build::build()
}

/// The newest change time of the files under `dir` (the front end's sources).
fn newest(dir: &std::path::Path) -> Option<std::time::SystemTime> {
    let mut best = None;
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        let t = if kind.is_dir() { newest(&e.path()) } else { e.metadata().and_then(|m| m.modified()).ok() };
        best = best.max(t);
    }
    best
}

/// Warns when the front end's sources changed after its last build, so a build of the app doesn't quietly carry an
/// older window (a pull, then `cargo build`, without `npm run build`).
fn warn_if_stale(ui: &std::path::Path) {
    let src = ui.join("src");
    println!("cargo:rerun-if-changed={}", src.display());
    let built = std::fs::metadata(ui.join("dist/index.html")).and_then(|m| m.modified()).ok();
    if let (Some(built), Some(changed)) = (built, newest(&src)) {
        if changed > built {
            println!(
                "cargo:warning=apps/desktop/ui/src changed after apps/desktop/ui/dist was built, so this build carries an older window. Run `npm ci && npm run build` in apps/desktop/ui, then build again."
            );
        }
    }
}
