//! Each plugin format read from a small fixture, and a whole marketplace added, browsed and installed into a
//! temporary Leeway home.

use leeway_core::plugin::{Plugin, Registry};
use leeway_market::store::LOCAL;
use leeway_market::{Bundle, Format, Store};
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/market")
}

/// A copy of the fixture marketplace, so reading never writes into the source tree.
fn market_copy(tmp: &Path) -> PathBuf {
    let dest = tmp.join("market");
    leeway_market::util::copy_dir(&fixtures(), &dest).unwrap();
    dest
}

fn read(tmp: &Path, name: &str) -> Bundle {
    Bundle::read(&market_copy(tmp).join("plugins").join(name), None).unwrap()
}

fn notes(b: &Bundle) -> String {
    b.notes.iter().map(|n| format!("{}: {}", n.part, n.detail)).collect::<Vec<_>>().join("\n")
}

#[test]
fn claude_code_plugin() {
    let tmp = tempfile::tempdir().unwrap();
    let b = read(tmp.path(), "review");
    assert_eq!(b.format, Format::Claude);
    assert_eq!(b.version.as_deref(), Some("1.2.0"));
    let s = b.summary();
    assert_eq!(s.skills, vec!["review:checklist"]);
    assert_eq!(s.commands, vec!["review:review-pr"]);
    assert_eq!(s.agents, vec!["review:security-reviewer"]);
    let cmd = b.skills.iter().find(|f| f.name == "review-pr").unwrap();
    assert!(cmd.description.contains("Review a pull request") && cmd.description.contains("PR number"), "{}", cmd.description);
    assert!(b.skills.iter().find(|f| f.name == "security-reviewer").unwrap().description.starts_with("A role to take on"));
    // The command hooks of events Leeway runs are kept; the others are reported.
    assert_eq!(
        b.hooks.iter().map(|h| h.event.as_str()).collect::<Vec<_>>(),
        vec!["Notification", "PreToolUse", "UserPromptSubmit"]
    );
    assert!(b.has_hooks());
    let n = notes(&b);
    assert!(n.contains("FileChanged"), "{n}");
    assert!(!n.contains("UserPromptSubmit") && !n.contains("Notification"), "{n}");
    assert!(n.contains("type prompt"), "{n}");
    assert!(n.contains("lspServers"), "{n}");
    assert!(n.contains("userConfig"), "{n}");
    assert_eq!(s.mcp_servers, vec!["review-db", "review-web"]);
    let web = &b.mcp_servers["review-web"];
    assert_eq!(web["url"], "https://example.com/mcp");
    assert!(web.get("type").is_none());
}

#[test]
fn codex_plugin() {
    let tmp = tempfile::tempdir().unwrap();
    let b = read(tmp.path(), "codex-tools");
    assert_eq!(b.format, Format::Codex);
    assert_eq!(b.description, "Linting for Codex");
    assert_eq!(b.summary().skills, vec!["codex-tools:lint"]);
    let lint = &b.mcp_servers["lint-server"];
    assert_eq!(lint["command"], "npx");
    assert_eq!(lint["startup_timeout_s"], 20.0);
    assert_eq!(lint["tools"], serde_json::json!(["lint"]));
    assert!(notes(&b).contains("apps"), "{}", notes(&b));
}

#[test]
fn opencode_plugin() {
    let tmp = tempfile::tempdir().unwrap();
    let b = read(tmp.path(), "oc-kit");
    assert_eq!(b.format, Format::Opencode);
    let s = b.summary();
    assert_eq!(s.commands, vec!["oc-kit:deploy", "oc-kit:test"]);
    assert_eq!(s.agents, vec!["oc-kit:planner", "oc-kit:writer"]);
    let files = &b.mcp_servers["files"];
    assert_eq!(files["command"], "node");
    assert_eq!(files["args"], serde_json::json!(["server.js"]));
    assert_eq!(files["env"]["ROOT"], ".");
    assert_eq!(b.mcp_servers["docs"]["url"], "https://example.com/docs-mcp");
    assert_eq!(s.instructions.len(), 1);
    let n = notes(&b);
    assert!(n.contains("OpenCode's own runtime") && n.contains("notify.ts") && n.contains("opencode-notifier"), "{n}");
    // The inline command became a file the model can read.
    let test = b.skills.iter().find(|f| f.name == "test").unwrap();
    assert!(std::fs::read_to_string(&test.path).unwrap().contains("Run the tests"));
}

#[test]
fn agent_plugins_plugin() {
    let tmp = tempfile::tempdir().unwrap();
    let b = read(tmp.path(), "open-std");
    assert_eq!(b.format, Format::AgentPlugins);
    assert_eq!(b.summary().skills, vec!["open-std:summarize"]);
}

#[test]
fn leeway_plugin() {
    let tmp = tempfile::tempdir().unwrap();
    let b = read(tmp.path(), "native");
    assert_eq!(b.format, Format::Leeway);
    assert!(b.native.is_some());
    assert!(b.has_hooks());
    let s = b.summary();
    assert_eq!(s.tools, vec!["native_echo"]);
    assert_eq!(s.skills, vec!["greet"]);
}

#[test]
fn a_marketplace_from_end_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let market = market_copy(tmp.path());
    let store = Store::at(tmp.path().join("home"));
    let row = store.add_marketplace(market.to_str().unwrap(), tmp.path()).unwrap();
    assert_eq!(row.name, "fixture-market");
    assert_eq!(row.plugins, 7);
    assert_eq!(row.format, Some("claude-code"));

    let list = store.browse("fixture-market").unwrap();
    let py = list.iter().find(|l| l.name == "python-only").unwrap();
    assert!(!py.installable && py.why_not.is_some());
    assert!(list.iter().filter(|l| l.name != "python-only").all(|l| l.installable));

    // Install by name alone (one marketplace offers it); its hooks run.
    let r = store.install("review", tmp.path()).unwrap();
    assert_eq!(r.id, "review@fixture-market");
    assert_eq!(r.version.as_deref(), Some("1.2.0"));
    assert!(r.hooks_allowed);
    // A plugin described only by its marketplace entry.
    let bare = store.install("bare@fixture-market", tmp.path()).unwrap();
    assert_eq!(bare.version.as_deref(), Some("0.3.0"));
    assert_eq!(bare.summary.skills, vec!["bare:tidy"]);
    assert_eq!(bare.summary.commands, vec!["bare:hello"]);
    assert!(store.install("python-only", tmp.path()).is_err());
    for name in ["codex-tools", "oc-kit", "open-std", "native"] {
        store.install(name, tmp.path()).unwrap();
    }

    let rows = store.installed().unwrap();
    assert_eq!(rows.len(), 6);
    assert!(rows.iter().all(|r| r.error.is_none()));
    let enabled: Vec<_> = store.enabled().into_iter().map(Result::unwrap).collect();
    assert_eq!(enabled.len(), 6);
    let review = enabled.iter().find(|p| p.id == "review@fixture-market").unwrap();
    assert!(review.hooks_allowed);

    // Registering adds skills and hooks.
    let cfg = leeway_core::config::Config::default();
    let mut reg = Registry::default();
    review.register(&mut reg, &cfg).unwrap();
    assert_eq!(reg.hooks().len(), 1);
    let skills: Vec<String> = reg.skills(tmp.path()).into_iter().map(|s| s.name).collect();
    assert!(skills.contains(&"review:review-pr".to_string()), "{skills:?}");

    // Turned off, hooks stay off across an update.
    store.allow_hooks("review", false).unwrap();
    assert!(!store.install("review", tmp.path()).unwrap().hooks_allowed);
    let review = store.enabled().into_iter().map(Result::unwrap).find(|p| p.id == "review@fixture-market").unwrap();
    let mut reg = Registry::default();
    review.register(&mut reg, &cfg).unwrap();
    assert!(reg.hooks().is_empty());
    store.allow_hooks("review", true).unwrap();
    let review = store.enabled().into_iter().map(Result::unwrap).find(|p| p.id == "review@fixture-market").unwrap();
    assert!(review.hooks_allowed);

    // MCP servers get the plugin's folders filled in.
    let servers = review.mcp_servers(tmp.path());
    let db = &servers["review-db"];
    let root = store.root.join("installed-plugins/fixture-market/review");
    assert_eq!(db["command"], format!("{}/bin/server", root.display()));
    assert_eq!(db["env"]["LEVEL"], "info");
    assert_eq!(db["env"]["CLAUDE_PLUGIN_ROOT"], root.display().to_string());

    // An install recorded before hooks ran by default runs them too.
    let file = store.root.join("installed-plugins.json");
    let old = std::fs::read_to_string(&file).unwrap().replace("\"enabled\": true,", "\"enabled\": true,\n      \"hooks_allowed\": false,\n      \"hooks_fingerprint\": \"\",");
    std::fs::write(&file, old).unwrap();
    let review = store.enabled().into_iter().map(Result::unwrap).find(|p| p.id == "review@fixture-market").unwrap();
    assert!(review.hooks_allowed);

    // Off, then uninstalled.
    store.set_enabled("oc-kit", false).unwrap();
    assert_eq!(store.enabled().len(), 5);
    store.uninstall("oc-kit@fixture-market").unwrap();
    assert!(!store.root.join("installed-plugins/fixture-market/oc-kit").exists());
    assert_eq!(store.installed().unwrap().len(), 5);

    // An update from the marketplace picks up a new version and keeps the plugin on.
    let manifest = market.join("plugins/open-std/plugin.json");
    std::fs::write(&manifest, std::fs::read_to_string(&manifest).unwrap().replace("2.0.0", "2.1.0")).unwrap();
    let up = store.update("open-std", tmp.path()).unwrap();
    assert!(up.changed && up.enabled);
    assert_eq!(up.version.as_deref(), Some("2.1.0"));

    // Removing the marketplace keeps what was installed.
    let kept = store.remove_marketplace("fixture-market").unwrap();
    assert_eq!(kept.len(), 5);
    assert!(store.marketplaces().unwrap().is_empty());
    assert_eq!(store.installed().unwrap().len(), 5);
    assert!(store.update("open-std", tmp.path()).is_err());
}

#[test]
fn a_folder_installs_without_a_marketplace() {
    let tmp = tempfile::tempdir().unwrap();
    let market = market_copy(tmp.path());
    let store = Store::at(tmp.path().join("home"));
    let r = store.install(market.join("plugins/oc-kit").to_str().unwrap(), tmp.path()).unwrap();
    assert_eq!(r.id, format!("oc-kit@{LOCAL}"));
    assert!(!r.hooks_allowed);
    // Updating reads the folder again.
    std::fs::write(market.join("plugins/oc-kit/.opencode/command/ship.md"), "---\ndescription: Ship it\n---\nShip.").unwrap();
    let up = store.update("oc-kit", tmp.path()).unwrap();
    assert!(up.summary.commands.contains(&"oc-kit:ship".to_string()));
}

#[test]
fn a_codex_marketplace_file() {
    let tmp = tempfile::tempdir().unwrap();
    let market = market_copy(tmp.path());
    std::fs::create_dir_all(market.join(".agents/plugins")).unwrap();
    std::fs::remove_dir_all(market.join(".claude-plugin")).unwrap();
    std::fs::write(
        market.join(".agents/plugins/marketplace.json"),
        r#"{"name": "codex-market", "plugins": [
            {"name": "codex-tools", "source": {"source": "local", "path": "./plugins/codex-tools"}, "policy": {"installation": "AVAILABLE"}},
            {"name": "hidden", "source": {"source": "local", "path": "./plugins/review"}, "policy": {"installation": "NOT_AVAILABLE"}}
        ]}"#,
    )
    .unwrap();
    let store = Store::at(tmp.path().join("home"));
    let row = store.add_marketplace(market.to_str().unwrap(), tmp.path()).unwrap();
    assert_eq!(row.format, Some("codex"));
    let list = store.browse("codex-market").unwrap();
    assert!(!list.iter().find(|l| l.name == "hidden").unwrap().installable);
    store.install("codex-tools@codex-market", tmp.path()).unwrap();
}
