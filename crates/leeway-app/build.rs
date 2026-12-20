//! Embeds the window's built front end (apps/desktop/ui/dist, made by `npm run build` there) in the binary, so
//! `leeway serve` needs no files beside it. Writes `$OUT_DIR/ui_assets.rs`: a table of served paths, their bytes and
//! `UI_BUILT`. Without a build the table holds one page that says how to make it, and cargo prints a warning, so the
//! rest of the workspace still compiles and tests without Node.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let dist = manifest.join("../../apps/desktop/ui/dist");
    // Vite writes index.html afresh on every build; the folder is watched for the rest.
    println!("cargo:rerun-if-changed={}", dist.join("index.html").display());
    println!("cargo:rerun-if-changed={}", dist.display());
    println!("cargo:rerun-if-changed=build.rs");
    warn_if_stale(&manifest.join("../../apps/desktop/ui"));

    let mut files = Vec::new();
    if dist.join("index.html").is_file() {
        collect(&dist, &dist, &mut files);
    }
    files.sort();

    let mut out = String::new();
    out.push_str("/// The built front end: (served path, bytes), sorted by path.\n");
    out.push_str("pub static UI_ASSETS: &[(&str, &[u8])] = &[\n");
    let built = !files.is_empty();
    if built {
        for (served, path) in &files {
            let abs = path.canonicalize().unwrap_or_else(|_| path.clone());
            writeln!(out, "    ({served:?}, include_bytes!({:?})),", abs.display().to_string())
                .expect("writing to a String can't fail");
        }
    } else {
        println!(
            "cargo:warning=apps/desktop/ui/dist is missing, so `leeway serve` shows a placeholder page. Run `npm ci && npm run build` in apps/desktop/ui first."
        );
        let page = "<!doctype html><meta charset=\"utf-8\"><title>Leeway</title><p style=\"font:15px system-ui;margin:3em\">This build of Leeway has no window: its front end was not built. Run <code>npm ci &amp;&amp; npm run build</code> in apps/desktop/ui, then build Leeway again.</p>";
        writeln!(out, "    (\"/index.html\", {:?}.as_bytes()),", page).expect("writing to a String can't fail");
    }
    out.push_str("];\n");
    writeln!(out, "/// Whether `UI_ASSETS` holds a real build.\npub const UI_BUILT: bool = {built};")
        .expect("writing to a String can't fail");

    let dest = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("ui_assets.rs");
    std::fs::write(dest, out).expect("write ui_assets.rs");
}

/// Every file under `dir`, as its path from the site root ("/assets/index-1a2b.js") and on disk.
fn collect(root: &Path, dir: &Path, files: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            collect(root, &path, files);
        } else if kind.is_file() {
            let rel = path.strip_prefix(root).expect("under root");
            let served =
                format!("/{}", rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"));
            files.push((served, path));
        }
    }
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
