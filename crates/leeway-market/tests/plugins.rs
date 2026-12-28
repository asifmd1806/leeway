//! Plugins read from a small fixture, and a whole marketplace added, browsed and installed into a temporary Leeway
//! home.
#![allow(clippy::unwrap_used)]

use leeway_core::plugin::{Plugin, Registry};
use leeway_market::store::LOCAL;
use leeway_market::{Bundle, Store};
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
fn a_plugin_with_commands_agents_hooks_and_servers() {
    let tmp = tempfile::tempdir().unwrap();
    let b = read(tmp.path(), "review");
    assert_eq!(b.version.as_deref(), Some("1.2.0"));
    let s = b.summary();
    assert_eq!(s.skills, vec!["checklist"]);
    assert_eq!(s.commands, vec!["review:review-pr"]);
    assert_eq!(s.agents, vec!["review:security-reviewer"]);
    let cmd = b.skills.iter().find(|f| f.name == "review-pr").unwrap();
    assert!(
        cmd.description.contains("Review a pull request") && cmd.description.contains("PR number"),
        "{}",
        cmd.description
    );
    assert!(b
        .skills
        .iter()
        .find(|f| f.name == "security-reviewer")
        .unwrap()
        .description
        .starts_with("A role to take on"));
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
    assert_eq!(s.mcp_servers, vec!["review-db", "review-web"]);
    assert_eq!(b.mcp_servers["review-web"]["url"], "https://example.com/mcp");
}

#[test]
fn a_plugin_with_tools_and_older_hook_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let b = read(tmp.path(), "native");
    assert!(b.has_hooks());
    assert!(b.hooks.is_empty());
    let s = b.summary();
    assert_eq!(s.tools, vec!["native_echo"]);
    assert_eq!(s.skills, vec!["greet"]);
    assert!(s.hooks.iter().any(|h| h.starts_with("post_turn:")), "{:?}", s.hooks);
}

#[test]
fn event_names_in_plugin_json_are_hooks_too() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("both");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        r#"{"name": "both", "hooks": {"post_turn": ["./done.sh"], "Stop": [{"hooks": [{"type": "command", "command": "echo stop"}]}]}}"#,
    )
    .unwrap();
    let b = Bundle::read(&dir, None).unwrap();
    assert_eq!(b.hooks.iter().map(|h| h.event.as_str()).collect::<Vec<_>>(), vec!["Stop"]);
    assert!(notes(&b).is_empty(), "{}", notes(&b));
    assert_eq!(b.summary().hooks.len(), 2);
}

#[test]
fn a_folder_without_plugin_json_is_not_a_plugin() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("loose");
    std::fs::create_dir_all(dir.join("skills/x")).unwrap();
    std::fs::write(dir.join("skills/x/SKILL.md"), "---\nname: x\ndescription: x\n---\nx").unwrap();
    let e = Bundle::read(&dir, None).unwrap_err().to_string();
    assert!(e.contains("no plugin.json"), "{e}");
}

#[test]
fn a_marketplace_from_end_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let market = market_copy(tmp.path());
    let store = Store::at(tmp.path().join("home"));
    let row = store.add_marketplace(market.to_str().unwrap(), tmp.path()).unwrap();
    assert_eq!(row.name, "fixture-market");
    assert_eq!(row.plugins, 4);

    let list = store.browse("fixture-market").unwrap();
    let py = list.iter().find(|l| l.name == "python-only").unwrap();
    assert!(!py.installable && py.why_not.is_some());
    assert!(list.iter().filter(|l| l.name != "python-only").all(|l| l.installable));
    // A plugin inside the marketplace lists its skills, commands and agents before it is installed, for search.
    let review = list.iter().find(|l| l.name == "review").unwrap();
    assert_eq!(review.contents, ["checklist", "review:review-pr", "review:security-reviewer"]);

    // Install by name alone (one marketplace offers it); its hooks run.
    let r = store.install("review", tmp.path()).unwrap();
    assert_eq!(r.id, "review@fixture-market");
    assert_eq!(r.version.as_deref(), Some("1.2.0"));
    assert!(r.hooks_allowed);
    // A plugin described only by its marketplace entry.
    let bare = store.install("bare@fixture-market", tmp.path()).unwrap();
    assert_eq!(bare.version.as_deref(), Some("0.3.0"));
    assert_eq!(bare.summary.skills, vec!["tidy"]);
    assert_eq!(bare.summary.commands, vec!["bare:hello"]);
    assert!(store.install("python-only", tmp.path()).is_err());
    store.install("native", tmp.path()).unwrap();

    let rows = store.installed().unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r.error.is_none()), "{rows:?}");
    let bare_row = rows.iter().find(|r| r.name == "bare").unwrap();
    assert_eq!(bare_row.summary.as_ref().unwrap().description, "Described only here");
    let enabled: Vec<_> = store.enabled().into_iter().map(Result::unwrap).collect();
    assert_eq!(enabled.len(), 3);
    let review = enabled.iter().find(|p| p.id == "review@fixture-market").unwrap();
    assert!(review.hooks_allowed);

    // Registering adds skills and hooks.
    let cfg = leeway_core::config::Config::default();
    let mut reg = Registry::default();
    review.register(&mut reg, &cfg).unwrap();
    assert_eq!(reg.hooks().len(), 1);
    let skills: Vec<String> = reg.skills(tmp.path()).into_iter().map(|s| s.name).collect();
    assert!(
        skills.contains(&"review:review-pr".to_string()) && skills.contains(&"checklist".to_string()),
        "{skills:?}"
    );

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
    assert_eq!(db["env"]["PLUGIN_ROOT"], root.display().to_string());

    // An install recorded before hooks ran by default runs them too.
    let file = store.root.join("installed-plugins.json");
    let old = std::fs::read_to_string(&file).unwrap().replace(
        "\"enabled\": true,",
        "\"enabled\": true,\n      \"hooks_allowed\": false,\n      \"hooks_fingerprint\": \"\",",
    );
    std::fs::write(&file, old).unwrap();
    let review = store.enabled().into_iter().map(Result::unwrap).find(|p| p.id == "review@fixture-market").unwrap();
    assert!(review.hooks_allowed);

    // Off, then uninstalled.
    store.set_enabled("bare", false).unwrap();
    assert_eq!(store.enabled().len(), 2);
    store.uninstall("bare@fixture-market").unwrap();
    assert!(!store.root.join("installed-plugins/fixture-market/bare").exists());
    assert_eq!(store.installed().unwrap().len(), 2);

    // An update from the marketplace picks up a new version and keeps the plugin on.
    let manifest = market.join("plugins/native/plugin.json");
    std::fs::write(&manifest, std::fs::read_to_string(&manifest).unwrap().replace("0.1.0", "0.2.0")).unwrap();
    let up = store.update("native", tmp.path()).unwrap();
    assert!(up.changed && up.enabled);
    assert_eq!(up.version.as_deref(), Some("0.2.0"));

    // Removing the marketplace keeps what was installed.
    let kept = store.remove_marketplace("fixture-market").unwrap();
    assert_eq!(kept.len(), 2);
    assert!(store.marketplaces().unwrap().is_empty());
    assert_eq!(store.installed().unwrap().len(), 2);
    assert!(store.update("native", tmp.path()).is_err());
}

#[test]
fn a_folder_installs_without_a_marketplace() {
    let tmp = tempfile::tempdir().unwrap();
    let market = market_copy(tmp.path());
    let store = Store::at(tmp.path().join("home"));
    let r = store.install(market.join("plugins/review").to_str().unwrap(), tmp.path()).unwrap();
    assert_eq!(r.id, format!("review@{LOCAL}"));
    // Updating reads the folder again.
    std::fs::write(market.join("plugins/review/commands/ship.md"), "---\ndescription: Ship it\n---\nShip.").unwrap();
    let up = store.update("review", tmp.path()).unwrap();
    assert!(up.summary.commands.contains(&"review:ship".to_string()));
}

#[test]
fn a_folder_with_another_marketplace_file_is_not_a_marketplace() {
    let tmp = tempfile::tempdir().unwrap();
    let market = market_copy(tmp.path());
    std::fs::create_dir_all(market.join("elsewhere")).unwrap();
    std::fs::rename(market.join("marketplace.json"), market.join("elsewhere/list.json")).unwrap();
    let store = Store::at(tmp.path().join("home"));
    assert!(store.add_marketplace(market.to_str().unwrap(), tmp.path()).is_err());
    // A marketplace file given by itself reads plugin paths from its own folder.
    let file = market.join("elsewhere/list.json");
    std::fs::write(&file, std::fs::read_to_string(&file).unwrap().replace("./plugins/", "../plugins/")).unwrap();
    let row = store.add_marketplace(file.to_str().unwrap(), tmp.path()).unwrap();
    assert_eq!(row.name, "fixture-market");
}

#[test]
fn malformed_install_and_update_do_not_replace_a_working_plugin() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("demo");
    std::fs::create_dir_all(&src).unwrap();
    let manifest = src.join("plugin.json");
    let store = Store::at(tmp.path().join("home"));
    let spec = src.to_str().unwrap();
    std::fs::write(&manifest, r#"{"name":"demo","tools":[{"name":"broken"}]}"#).unwrap();

    assert!(store.install(spec, tmp.path()).unwrap_err().to_string().contains("tools[0]"));
    assert!(store.installed().unwrap().is_empty());

    let original = r#"{"name":"demo","version":"1","tools":[{"name":"safe_probe","command":"echo hello"}]}"#;
    std::fs::write(&manifest, original).unwrap();
    let installed = store.install(spec, tmp.path()).unwrap();
    assert_eq!(installed.summary.tools, ["safe_probe"]);
    let row = store.installed().unwrap().pop().unwrap();
    let copy = Path::new(&row.dir).join("plugin.json");

    // The update fails before changing either the old files or installed record.
    std::fs::write(&manifest, r#"{"name":"demo","version":"2","tools":[{"name":"broken"}]}"#).unwrap();
    assert!(store.update(&installed.id, tmp.path()).unwrap_err().to_string().contains("tools[0]"));
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), original);
    let row = store.installed().unwrap().pop().unwrap();
    assert_eq!(row.version.as_deref(), Some("1"));
    assert!(row.enabled);
    let mut registry = Registry::new();
    let plugin = store.for_session(&[]).pop().unwrap().unwrap();
    registry.install(&plugin, &leeway_core::Config::default()).unwrap();
    assert!(registry.tools().iter().any(|tool| tool.spec().name == "safe_probe"));

    // An already-installed broken manifest from an earlier version is reported, not loaded.
    std::fs::write(&copy, r#"{"name":"demo","tools":[{"name":"broken"}]}"#).unwrap();
    assert!(store.installed().unwrap().pop().unwrap().error.is_some());
    assert!(store.for_session(&[]).pop().unwrap().is_err());
}

#[test]
fn a_manifest_owned_path_outside_the_bundle_is_rejected_before_install() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("demo");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(tmp.path().join("outside")).unwrap();
    let store = Store::at(tmp.path().join("home"));
    std::fs::write(src.join("plugin.json"), r#"{"name":"demo","skills":"../outside"}"#).unwrap();
    assert!(store
        .install(src.to_str().unwrap(), tmp.path())
        .unwrap_err()
        .to_string()
        .contains("inside the plugin folder"));
    assert!(store.installed().unwrap().is_empty());
}

#[test]
fn null_optional_resources_install_and_load_conventional_skills() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("demo");
    std::fs::create_dir_all(src.join("skills/hello")).unwrap();
    std::fs::write(src.join("skills/hello/SKILL.md"), "---\nname: hello\n---\nHi.").unwrap();
    std::fs::write(src.join("plugin.json"), r#"{"name":"demo","skills":null,"instructions":null}"#).unwrap();
    let store = Store::at(tmp.path().join("home"));
    let installed = store.install(src.to_str().unwrap(), tmp.path()).unwrap();
    assert_eq!(installed.summary.skills, ["hello"]);
    assert!(installed.summary.instructions.is_empty());
    let plugin = store.for_session(&[]).pop().unwrap().unwrap();
    let mut registry = Registry::new();
    registry.install(&plugin, &leeway_core::Config::default()).unwrap();
    assert_eq!(registry.skills(tmp.path()).iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["hello"]);
}

#[cfg(unix)]
#[test]
fn installed_plugin_skill_links_cannot_escape_during_summary_or_loading() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("demo");
    let outside = tmp.path().join("outside");
    std::fs::create_dir_all(src.join("skills/hello")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("SKILL.md"), "---\nname: external\n---\nMust not be read.").unwrap();
    std::fs::write(src.join("skills/hello/SKILL.md"), "---\nname: hello\n---\nHi.").unwrap();
    std::fs::write(src.join("plugin.json"), r#"{"name":"demo"}"#).unwrap();
    let store = Store::at(tmp.path().join("home"));
    store.install(src.to_str().unwrap(), tmp.path()).unwrap();
    let row = store.installed().unwrap().pop().unwrap();
    let dir = Path::new(&row.dir);
    let bundle = Bundle::read(dir, None).unwrap();
    assert_eq!(bundle.summary().skills, ["hello"]);

    let linked_dir = dir.join("skills/linked");
    symlink(&outside, &linked_dir).unwrap();
    assert!(Bundle::read(dir, None).unwrap_err().to_string().contains("inside the plugin folder"));
    assert!(bundle.summary().skills.is_empty());
    assert!(store.for_session(&[]).pop().unwrap().is_err());
    std::fs::remove_file(linked_dir).unwrap();

    let file = dir.join("skills/hello/SKILL.md");
    std::fs::remove_file(&file).unwrap();
    symlink(outside.join("SKILL.md"), &file).unwrap();
    assert!(Bundle::read(dir, None).unwrap_err().to_string().contains("inside the plugin folder"));
    assert!(bundle.summary().skills.is_empty());
    assert!(store.for_session(&[]).pop().unwrap().is_err());
}
