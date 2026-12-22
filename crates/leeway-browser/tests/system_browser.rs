//! The installed browser: found on the PATH, started on a profile folder of Leeway's own (never the person's), and
//! driven by the `browser` command. Runs only when `LEEWAY_CHROME` names a Chrome (CI and screenshot machines set it),
//! which this test puts on the PATH as `google-chrome`; otherwise it says so and passes.
#![allow(clippy::unwrap_used)]

use leeway_browser::{cli, launch, system};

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
    std::env::set_var("LEEWAY_BROWSER_HEADLESS", "1");
    std::env::remove_var("LEEWAY_CHROME");
    std::env::remove_var("LEEWAY_BROWSER");
    std::env::remove_var("LEEWAY_SESSION");

    // A machine with Chrome in the usual place finds that one first; either way it's an installed, usable Chrome.
    let found = system::find().expect("a Chrome on the PATH");
    assert!(found.usable(), "{found:?}");
    assert!(found.version.is_some(), "{found:?}");

    let page = tmp.path().join("page.html");
    std::fs::write(&page, "<title>Shop</title><h1>Shop</h1><button onclick=\"document.title='Bought'\">Buy</button>")
        .unwrap();
    let url = format!("file://{}", page.display());
    assert_eq!(cli::main(vec!["open".into(), url]), 0);
    // The browser outlives the run that started it, and the next run finds it.
    let d = launch::connect("_shared").expect("the browser is still running");
    let tab = d.tabs().unwrap().into_iter().find(|t| t.url.ends_with("page.html")).unwrap();
    assert_eq!(cli::main(vec!["snapshot".into()]), 0);
    assert_eq!(cli::main(vec!["click".into(), "e1".into()]), 0);
    assert_eq!(d.eval(&tab.id, "document.title").unwrap(), "Bought");
    assert_eq!(cli::main(vec!["quit".into()]), 0);
    // Chrome kept its profile in Leeway's folder.
    assert!(leeway_browser::chrome::profile_dir("_shared").join("Default").exists());
}
