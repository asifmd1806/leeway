//! The browser turned off in Settings > Browser: no tool or skill is offered, no browser is started, and turning it
//! back on brings them back. On an SSH host the app's setting (the relay's home layer) decides.
#![allow(clippy::unwrap_used)]

use leeway_browser::{sites, skill, system, tools};
use leeway_core::skills::SkillSource;
use serde_json::json;

fn write(home: &std::path::Path, browser: serde_json::Value) {
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(home.join("config.json"), json!({"browser": browser}).to_string()).unwrap();
}

#[test]
fn turning_the_browser_off_takes_its_tools_and_skill_away() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::remove_var("LEEWAY_CHROME");
    std::env::remove_var("LEEWAY_BROWSER");
    let offered = || tools::tools().iter().filter(|t| t.offered()).count();
    let all = tools::tools().len();
    let skills = || skill::BrowserSkill.skills(&home).len();

    assert!(sites::current().enabled);
    assert_eq!(offered(), all);
    assert_eq!(skills(), 1);
    assert!(skill::dir().join("browser/SKILL.md").is_file());

    write(&home, json!({"enabled": false}));
    assert!(!sites::current().enabled);
    assert_eq!(offered(), 0);
    assert_eq!(skills(), 0);
    assert_eq!(system::to_use(), Err(system::OFF.to_string()));

    write(&home, json!({}));
    assert_eq!(offered(), all);
    assert_eq!(skills(), 1);

    // On a host: the app's switch.
    leeway_core::config::set_home_layer(Some(json!({"browser": {"enabled": false}})));
    assert!(!sites::current().enabled);
    assert_eq!(offered(), 0);
    leeway_core::config::set_home_layer(None);
    assert_eq!(offered(), all);
}
