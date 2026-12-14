//! The browser turned off in Settings > Browser: no tool is offered, no Chrome is started or downloaded, and turning it
//! back on brings the tools back. On an SSH host the app's setting (the relay's home layer) decides, while which
//! Chrome runs stays the host's own.

use leeway_browser::{install, sites, tools};
use serde_json::json;

fn write(home: &std::path::Path, browser: serde_json::Value) {
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(home.join("config.json"), json!({"browser": browser}).to_string()).unwrap();
}

#[test]
fn turning_the_browser_off_takes_its_tools_and_chrome_away() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_BROWSER_NO_DOWNLOAD", "1");
    std::env::remove_var("LEEWAY_CHROME");
    let offered = || tools::tools().iter().filter(|t| t.offered()).count();
    let all = tools::tools().len();

    assert!(sites::current().enabled);
    assert_eq!(offered(), all);

    write(&home, json!({"enabled": false, "chrome": "download"}));
    assert!(!sites::current().enabled);
    assert_eq!(offered(), 0);
    assert!(!install::wants_download());
    assert_eq!(install::chrome_to_use(), Err(install::OFF.to_string()));

    write(&home, json!({"chrome": "download"}));
    assert_eq!(offered(), all);
    assert!(install::wants_download());

    // On a host: the app's switch, the host's Chrome pick.
    leeway_core::config::set_home_layer(Some(json!({"browser": {"enabled": false, "chrome": "system"}})));
    let s = sites::current();
    assert!(!s.enabled);
    assert_eq!(s.chrome, Some(sites::ChromeChoice::Download));
    assert_eq!(offered(), 0);
    leeway_core::config::set_home_layer(None);
    assert_eq!(offered(), all);
}
