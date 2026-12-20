//! The installed browser: found on the PATH and started on a profile folder of Leeway's own (never the person's).
//! Runs only when `LEEWAY_CHROME` names a Chrome (CI and screenshot machines set it), which this test puts on the PATH
//! as `google-chrome`; otherwise it says so and passes.
#![allow(clippy::unwrap_used)]

use leeway_browser::system;
use std::time::Duration;

#[test]
fn the_installed_browser_runs_on_leeways_own_profile() {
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
    let path = std::env::join_paths(
        std::iter::once(bin.clone()).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())),
    )
    .unwrap();
    std::env::set_var("PATH", path);
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::remove_var("LEEWAY_CHROME");
    std::env::remove_var("LEEWAY_BROWSER");

    // A machine with Chrome in the usual place finds that one first; either way it's an installed, usable Chrome.
    let found = system::find().expect("a Chrome on the PATH");
    assert!(found.usable(), "{found:?}");
    assert!(found.version.is_some(), "{found:?}");
    let exe = system::to_use().unwrap().path;
    assert_eq!(exe, found.path);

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
