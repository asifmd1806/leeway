//! The installed Chrome, picked in place of the download: found on the PATH, started on a profile folder of Leeway's
//! own (never the person's), and driven like the downloaded one. Runs only when `LEEWAY_CHROME` names a Chrome (CI
//! and screenshot machines set it), which this test puts on the PATH as `google-chrome`; otherwise it says so and
//! passes.

use leeway_browser::{install, sites::ChromeChoice, system};
use std::time::Duration;

#[test]
fn the_installed_chrome_runs_on_leeways_own_profile() {
    let Some(chrome) = std::env::var_os("LEEWAY_CHROME") else {
        eprintln!("LEEWAY_CHROME isn't set; skipping the Chrome test");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&chrome, bin.join("google-chrome")).unwrap();
    #[cfg(not(unix))]
    std::fs::copy(&chrome, bin.join("google-chrome")).unwrap();
    let path = std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()))).unwrap();
    std::env::set_var("PATH", path);
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_BROWSER_NO_DOWNLOAD", "1");
    std::env::remove_var("LEEWAY_CHROME");
    std::fs::write(home.join("config.json"), r#"{"browser": {"chrome": "system"}}"#).unwrap();

    // A machine with Chrome in the usual place finds that one first; either way it's an installed, usable Chrome.
    let found = system::find().expect("a Chrome on the PATH");
    assert!(found.usable(), "{found:?}");
    assert!(found.version.is_some(), "{found:?}");
    assert_eq!(leeway_browser::sites::current().chrome, Some(ChromeChoice::System));
    let exe = install::chrome_to_use().unwrap();
    assert_eq!(exe, found.path);
    // Nothing was downloaded.
    assert!(!install::root().exists());

    let profile = leeway_browser::chrome::profile_dir("p-test");
    assert!(profile.starts_with(&home));
    let launched = leeway_browser::chrome::launch(&exe, &profile, false, Box::new(|_| {}), Box::new(|| {})).unwrap();
    let v = launched.conn.call(None, "Browser.getVersion", serde_json::json!({})).unwrap();
    assert!(v["product"].as_str().unwrap_or("").contains('/'), "{v}");
    let _ = launched.conn.call(None, "Browser.close", serde_json::json!({}));
    let mut child = launched.child;
    for _ in 0..50 {
        if child.try_wait().ok().flatten().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    // Chrome kept its profile in Leeway's folder.
    assert!(profile.join("Default").exists());
}
