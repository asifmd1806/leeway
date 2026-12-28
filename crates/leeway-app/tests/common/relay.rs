//! Shared child-process relay fixture for Unix host integration tests.

use leeway_app::{Backend, BaseRegistry, PluginInfo};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

pub fn plugins() -> Vec<PluginInfo> {
    vec![PluginInfo { name: "none".into(), description: String::new() }]
}

/// Run the test executable again as the named relay entrypoint with its own home.
pub fn host_command(entrypoint: &str, home: &Path) -> Command {
    let mut host = Command::new(std::env::current_exe().unwrap());
    host.args([entrypoint, "--exact", "--nocapture", "--test-threads=1"])
        .env("LEEWAY_TEST_HOST_HOME", home)
        .env("LEEWAY_HOME", home);
    host
}

/// Does nothing in an ordinary test run. The child owns the registry and its scripted provider.
pub fn serve_host(registry: impl FnOnce() -> BaseRegistry) {
    let Ok(home) = std::env::var("LEEWAY_TEST_HOST_HOME") else {
        return;
    };
    std::env::set_var("LEEWAY_HOME", &home);
    println!();
    let hub = leeway_app::hostd::Hub::new();
    let backend = Arc::new(Backend::new(registry(), plugins(), hub.sink()));
    let socket = PathBuf::from(&home).join("hostd.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    std::thread::spawn(move || leeway_app::hostd::accept(listener, hub, backend, me));
    let no_start = || Err(std::io::Error::other("the daemon runs already"));
    leeway_app::hostd::bridge(std::io::stdin(), std::io::stdout(), &socket, &no_start).unwrap();
}
