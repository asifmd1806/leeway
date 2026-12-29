//! Starting Leeway's daemon ([`crate::daemon`]) when the person logs in, so the turns a restart stopped carry on
//! ([`crate::turns`]) and schedules run without the app being opened: a launch agent on macOS
//! (`~/Library/LaunchAgents/dev.leeway.daemon.plist`), an autostart entry on Linux
//! (`~/.config/autostart/dev.leeway.daemon.desktop`) and a `Run` value of the user's registry on Windows. Settings ›
//! Session › Start at login turns it on (the default) or off; the daemon of the running build keeps it so.

use std::io;
use std::path::Path;
#[cfg(not(all(windows, feature = "store-msix")))]
use std::path::PathBuf;

#[cfg(unix)]
const NAME: &str = "dev.leeway.daemon";
#[cfg(all(windows, not(feature = "store-msix")))]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(all(windows, not(feature = "store-msix")))]
const RUN_VALUE: &str = "Leeway";

/// What starts at login now, as last kept by [`keep`]: the program, or nothing.
#[cfg(not(all(windows, feature = "store-msix")))]
fn kept_file() -> PathBuf {
    leeway_core::config::home().join("run").join("login-item")
}

/// Start `program` with `args` at login (`Some`), or nothing (`None`). Does nothing when that is already so.
#[cfg(not(all(windows, feature = "store-msix")))]
pub fn keep(start: Option<(&Path, &[&str])>) -> io::Result<()> {
    let want = start.map(|(p, args)| line(p, args)).unwrap_or_default();
    let kept = kept_file();
    if std::fs::read_to_string(&kept).is_ok_and(|k| k == want) {
        return Ok(());
    }
    match start {
        Some((program, args)) => add(program, args)?,
        None => remove()?,
    }
    if let Some(dir) = kept.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(kept, want)
}

/// Store packages must use a user-consented packaged StartupTask, not a versioned WindowsApps path
/// in the raw HKCU Run registry key. Until that lifecycle is implemented, do not add or remove any
/// legacy registration (an existing unpackaged Leeway installation may own it).
#[cfg(all(windows, feature = "store-msix"))]
pub fn keep(_start: Option<(&Path, &[&str])>) -> io::Result<()> {
    Ok(())
}

/// The command line, each part quoted.
#[cfg(not(all(windows, feature = "store-msix")))]
fn line(program: &Path, args: &[&str]) -> String {
    std::iter::once(program.display().to_string())
        .chain(args.iter().map(|a| a.to_string()))
        .map(|a| format!("\"{}\"", a.replace('\\', "\\\\").replace('"', "\\\"")))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(target_os = "macos")]
fn file() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/LaunchAgents").join(format!("{NAME}.plist")))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("autostart").join(format!("{NAME}.desktop")))
}

#[cfg(unix)]
fn add(program: &Path, args: &[&str]) -> io::Result<()> {
    let file = file().ok_or_else(|| io::Error::other("HOME is not set"))?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let log = leeway_core::config::home().join("logs").join("daemon.out");
    std::fs::write(&file, entry(program, args, &log))
}

#[cfg(unix)]
fn remove() -> io::Result<()> {
    match file().map(std::fs::remove_file) {
        Some(Err(e)) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The launch agent that starts `program args` once at login.
#[cfg(target_os = "macos")]
fn entry(program: &Path, args: &[&str], log: &Path) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let parts: String = std::iter::once(program.display().to_string())
        .chain(args.iter().map(|a| a.to_string()))
        .map(|a| format!("<string>{}</string>", esc(&a)))
        .collect();
    let log = esc(&log.display().to_string());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{NAME}</string>
  <key>ProgramArguments</key>
  <array>{parts}</array>
  <key>RunAtLoad</key><true/>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict>
</plist>
"#
    )
}

/// The autostart entry that starts `program args` at login.
#[cfg(all(unix, not(target_os = "macos")))]
fn entry(program: &Path, args: &[&str], _log: &Path) -> String {
    // The desktop entry spec quotes arguments with double quotes and escapes `"`, `` ` ``, `$` and `\` in them.
    let exec: Vec<String> = std::iter::once(program.display().to_string())
        .chain(args.iter().map(|a| a.to_string()))
        .map(|a| {
            let mut q = String::from('"');
            for c in a.chars() {
                if matches!(c, '"' | '`' | '$' | '\\') {
                    q.push('\\');
                }
                q.push(c);
            }
            q.push('"');
            q.replace('%', "%%")
        })
        .collect();
    format!(
        "[Desktop Entry]\nType=Application\nName=Leeway\nExec={}\nNoDisplay=true\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        exec.join(" ")
    )
}

#[cfg(all(windows, not(feature = "store-msix")))]
fn reg(args: &[&str]) -> io::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("reg").args(args).creation_flags(CREATE_NO_WINDOW).output()
}

#[cfg(all(windows, not(feature = "store-msix")))]
fn add(program: &Path, args: &[&str]) -> io::Result<()> {
    let value = std::iter::once(format!("\"{}\"", program.display()))
        .chain(args.iter().map(|a| a.to_string()))
        .collect::<Vec<_>>()
        .join(" ");
    let out = reg(&["add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &value, "/f"])?;
    if out.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_string()))
    }
}

#[cfg(all(windows, not(feature = "store-msix")))]
fn remove() -> io::Result<()> {
    // Fails when there is no such value, which is what is wanted.
    let _ = reg(&["delete", RUN_KEY, "/v", RUN_VALUE, "/f"])?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn the_entry_starts_the_daemon() {
        let text = entry(Path::new("/opt/Lee way/leeway"), &["--leeway-daemon"], Path::new("/tmp/a&b.log"));
        #[cfg(target_os = "macos")]
        {
            assert!(text.contains("<string>/opt/Lee way/leeway</string><string>--leeway-daemon</string>"));
            assert!(text.contains("/tmp/a&amp;b.log"));
            assert!(!text.contains("KeepAlive"));
        }
        #[cfg(not(target_os = "macos"))]
        assert!(text.contains("Exec=\"/opt/Lee way/leeway\" \"--leeway-daemon\"\n"));
    }
}
