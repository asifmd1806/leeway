//! Every command the window invokes is one the desktop app answers. The window runs in the desktop app (Tauri) and in
//! the web app (`leeway serve`); the web app's server sends any command to `Backend::call`. The desktop app runs its
//! own few commands (those `DESKTOP` lists in the window's transport.ts, each in its `generate_handler!`) and sends the
//! rest through `call` to Leeway's daemon, which answers `Backend::call`'s commands and its own; a command none of them
//! knows fails in the desktop app alone. The desktop crate needs WebKitGTK to build, so this reads its source instead.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The commands in the desktop app's `generate_handler![...]`.
fn registered() -> BTreeSet<String> {
    let main = std::fs::read_to_string(repo().join("apps/desktop/src/main.rs")).unwrap();
    let start =
        main.find("generate_handler![").expect("the desktop app's generate_handler!") + "generate_handler![".len();
    let end = start + main[start..].find(']').unwrap();
    main[start..end].split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// The commands the window's code names as the first argument of `invoke(...)` or `call(...)` (the store's helper that
/// toasts a failure), with or without a type: `invoke<Bot>("create_bot", ...)`. A file with a `call` of its own (one
/// command's actions, as in the Changes view) is read for `invoke` only.
fn invoked() -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut dirs = vec![repo().join("apps/desktop/ui/src")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "ts" || e == "tsx") {
                let text = std::fs::read_to_string(&path).unwrap();
                let own_call = text.contains("const call =") || text.contains("function call");
                let calls =
                    if own_call && !path.ends_with("store/app.ts") { Vec::new() } else { names_after(&text, "call") };
                for name in names_after(&text, "invoke").into_iter().chain(calls) {
                    found.insert(name);
                }
            }
        }
    }
    found
}

fn names_after(text: &str, word: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(word) {
        let before = rest[..i].chars().last();
        rest = &rest[i + word.len()..];
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
            continue; // part of another name (pmCall, transport.invoke)
        }
        let mut s = rest;
        if let Some(t) = s.strip_prefix('<') {
            // Skip the type argument, which may hold its own <...>.
            let mut depth = 1;
            let Some(close) = t.char_indices().find_map(|(j, c)| {
                match c {
                    '<' => depth += 1,
                    '>' => depth -= 1,
                    _ => {}
                }
                (depth == 0).then_some(j)
            }) else {
                continue;
            };
            s = &t[close + 1..];
        }
        let Some(s) = s.strip_prefix('(') else { continue };
        let s = s.trim_start();
        let Some(s) = s.strip_prefix('"') else { continue };
        let Some(end) = s.find('"') else { continue };
        let name = &s[..end];
        if !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
            out.push(name.to_string());
        }
    }
    out
}

/// The commands the window's transport sends to the desktop app itself (its `DESKTOP` set).
fn desktop() -> BTreeSet<String> {
    let t = std::fs::read_to_string(repo().join("apps/desktop/ui/src/lib/transport.ts")).unwrap();
    let start =
        t.find("const DESKTOP = new Set([").expect("transport.ts's DESKTOP") + "const DESKTOP = new Set([".len();
    let end = start + t[start..].find("])").unwrap();
    t[start..end].split(',').map(|s| s.trim().trim_matches('"').to_string()).filter(|s| !s.is_empty()).collect()
}

/// Whether the daemon answers `name`: a command of `Backend::call` or one of the daemon's own.
fn daemon_answers(name: &str) -> bool {
    let arm = format!("\"{name}\" =>");
    ["crates/leeway-app/src/backend/dispatch.rs", "crates/leeway-app/src/daemon.rs"]
        .iter()
        .any(|f| std::fs::read_to_string(repo().join(f)).unwrap().contains(&arm))
}

#[test]
fn the_desktop_app_answers_every_command_the_window_invokes() {
    let (registered, desktop, invoked) = (registered(), desktop(), invoked());
    assert!(invoked.contains("create_bot") && invoked.contains("list_sessions"), "the scan found {invoked:?}");
    assert!(registered.contains("call"), "the desktop app registers call");
    let mut own = registered.clone();
    own.remove("call");
    assert_eq!(desktop, own, "transport.ts's DESKTOP and the desktop app's generate_handler! differ");
    let missing: Vec<_> = invoked.iter().filter(|n| !desktop.contains(*n) && !daemon_answers(n)).collect();
    assert!(
        missing.is_empty(),
        "the window invokes these, but neither the desktop app nor the daemon answers them: {missing:?}"
    );
}

#[test]
fn the_scan_reads_typed_and_plain_calls() {
    let text = r#"await invoke<Bot>("create_bot", {}); call<Map<string, X>>("bot_chat", {}); invoke("list_bots");
        pmCall("install"); x.invoke("nope"); invoke(cmd, args)"#;
    let mut names = names_after(text, "invoke");
    names.extend(names_after(text, "call"));
    names.sort();
    assert_eq!(names, ["bot_chat", "create_bot", "list_bots"]);
}
