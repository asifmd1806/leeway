//! Owner-only files and a lock between processes: the two things every file that holds a credential needs.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Write `text` to `path` atomically, readable by its owner only (for files that hold credentials).
pub fn write_private(path: &Path, text: &str) -> Result<(), String> {
    let dir = path.parent().ok_or("no folder for the credentials file")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp).map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
    f.write_all(text.as_bytes())
        .and_then(|_| f.sync_all())
        .map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("could not replace {}: {e}", path.display())
    })
}

/// A lock file that keeps two processes from changing one credentials file at once (say, both renewing one rotating
/// refresh token).
pub struct FileLock(PathBuf);

impl FileLock {
    /// Take the lock at `path`, waiting up to 20 seconds; a lock older than a minute is treated as abandoned.
    pub fn take(path: PathBuf) -> Result<FileLock, String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => return Ok(FileLock(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > Duration::from_secs(60));
                    if stale {
                        let _ = std::fs::remove_file(&path);
                        continue;
                    }
                    if Instant::now() > deadline {
                        return Err(format!("{} is held by another Leeway process", path.display()));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) => {
                    if let Some(dir) = path.parent() {
                        if !dir.exists() {
                            std::fs::create_dir_all(dir)
                                .map_err(|e| format!("could not create {}: {e}", dir.display()))?;
                            continue;
                        }
                    }
                    return Err(format!("could not take {}: {e}", path.display()));
                }
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
