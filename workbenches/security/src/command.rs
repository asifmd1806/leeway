//! Locate the bundled catalog binary without a wrapper, helper process or generated script.

use std::path::{Path, PathBuf};

const BIN: &str = if cfg!(windows) { "security-catalog.exe" } else { "security-catalog" };

fn executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else { return false };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    true
}

/// Tauri installs external binaries next to the main executable (including macOS and AppImage).
/// Do not search project directories or an arbitrary PATH for the private helper.
pub fn find_dir(current_exe: Option<&Path>) -> Option<PathBuf> {
    current_exe
        .and_then(Path::parent)
        .filter(|dir| dir.is_absolute() && executable(&dir.join(BIN)))
        .map(Path::to_path_buf)
}

fn dir() -> Option<PathBuf> {
    find_dir(std::env::current_exe().ok().as_deref())
}

/// The normal Bash path injection is used, not a new permission or execution channel.
pub struct Command;

impl leeway_core::eval::Environment for Command {
    fn name(&self) -> &str {
        "security-catalog-helper"
    }

    fn prepare(&self, _workdir: &Path) -> anyhow::Result<()> {
        Ok(())
    }

    fn describe(&self) -> Option<String> {
        Some(match dir() {
            Some(_) => "Use the vulnerabilities skill and the bundled security-catalog command in Bash (security-catalog --help).".into(),
            None => "The bundled security-catalog executable was not found beside Leeway. Report this blocker; use a supported desktop bundle or ask the person to use the Vulnerabilities panel. Do not bypass sandbox or approval controls.".into(),
        })
    }

    fn tool_env(&self) -> leeway_core::tool::ToolEnv {
        leeway_core::tool::ToolEnv { vars: vec![], path: dir().into_iter().collect() }
    }
}
