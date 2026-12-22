//! Starting the installed browser for a profile, in a window where there's a screen, and finding it again. The
//! browser runs on its own: it outlives the command that started it, until the person closes it or `browser quit`.
//! Where it listens is kept beside the profile, in `leeway-endpoint.json`.

use crate::driver::{Bidi, Cdp, Drive};
use crate::system::Engine;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long a browser gets to start listening.
const START_WAIT: Duration = Duration::from_secs(30);

#[derive(Serialize, Deserialize)]
struct Endpoint {
    engine: String,
    port: u16,
    #[serde(default)]
    path: String,
}

fn endpoint_file(key: &str) -> PathBuf {
    crate::chrome::profile_dir(key).join("leeway-endpoint.json")
}

/// The profile's browser, if it's running.
pub fn connect(key: &str) -> Option<Box<dyn Drive>> {
    let e: Endpoint = serde_json::from_slice(&std::fs::read(endpoint_file(key)).ok()?).ok()?;
    match e.engine.as_str() {
        "cdp" => Cdp::connect(e.port, &e.path).ok().map(|d| Box::new(d) as Box<dyn Drive>),
        "bidi" => Bidi::connect(e.port).ok().map(|d| Box::new(d) as Box<dyn Drive>),
        _ => None,
    }
}

/// Start the installed browser on the profile `key` and connect to it.
pub fn start(key: &str) -> Result<Box<dyn Drive>, String> {
    let browser = crate::system::to_use().map_err(crate::system::for_agent)?;
    let window = crate::chrome::opens_window();
    let root = crate::chrome::profile_dir(key);
    std::fs::create_dir_all(&root).map_err(|e| format!("couldn't make the profile folder: {e}"))?;
    let mut cmd = Command::new(&browser.path);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    detach(&mut cmd);
    let name = browser.kind.name();
    let (endpoint, drive): (Endpoint, Box<dyn Drive>) = match browser.kind.engine() {
        Engine::Cdp => {
            crate::chrome::prepare_profile(&root).map_err(|e| e.to_string())?;
            let port_file = root.join("DevToolsActivePort");
            let _ = std::fs::remove_file(&port_file);
            cmd.args(crate::chrome::args(&root, window));
            let mut child = cmd.spawn().map_err(|e| format!("couldn't start {name}: {e}"))?;
            let (port, path) = crate::chrome::wait_for_port(&port_file, &mut child).map_err(|e| e.to_string())?;
            let d = Cdp::connect(port, &path).map_err(|e| format!("{name} started but doesn't answer: {e}"))?;
            (Endpoint { engine: "cdp".into(), port, path }, Box::new(d))
        }
        Engine::Bidi => {
            let profile = crate::firefox::profile_dir(key);
            std::fs::create_dir_all(&profile).map_err(|e| e.to_string())?;
            std::fs::write(profile.join("user.js"), crate::firefox::prefs()).map_err(|e| e.to_string())?;
            let port = free_port()?;
            cmd.args(crate::firefox::args(&profile, window, port));
            let mut child = cmd.spawn().map_err(|e| format!("couldn't start {name}: {e}"))?;
            let started = Instant::now();
            let d = loop {
                if let Ok(d) = Bidi::connect(port) {
                    break d;
                }
                if let Ok(Some(status)) = child.try_wait() {
                    return Err(format!("{name} stopped as it started ({status})."));
                }
                if started.elapsed() > START_WAIT {
                    let _ = child.kill();
                    return Err(format!("{name} didn't start within {} s.", START_WAIT.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(250));
            };
            (Endpoint { engine: "bidi".into(), port, path: String::new() }, Box::new(d))
        }
    };
    let _ = std::fs::write(endpoint_file(key), serde_json::to_vec(&endpoint).unwrap_or_default());
    Ok(drive)
}

fn free_port() -> Result<u16, String> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| format!("no free port for the browser: {e}"))?;
    l.local_addr().map(|a| a.port()).map_err(|e| e.to_string())
}

/// The browser goes on running after the command ends, apart from the command's terminal and process group.
fn detach(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid(2) is async-signal-safe.
        unsafe {
            cmd.pre_exec(|| if libc::setsid() == -1 { Err(std::io::Error::last_os_error()) } else { Ok(()) });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
}

/// A project was taken off the list: its browser closes and its profile (sign-ins, cookies) goes.
pub fn forget_project(id: &str) {
    let id = id.trim();
    if id.is_empty() || id.contains(['/', '\\']) {
        return;
    }
    let key = format!("p-{id}");
    let _ = std::thread::Builder::new().name("leeway-browser-forget".into()).spawn(move || {
        if let Some(d) = connect(&key) {
            let _ = d.quit();
            std::thread::sleep(Duration::from_secs(1));
        }
        let _ = std::fs::remove_dir_all(crate::chrome::profile_dir(&key));
    });
}
