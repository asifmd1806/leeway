//! Local atomic persistence. A writer never edits a live file in place. Locks coordinate cooperating writers;
//! a successful replacement means file data was synced, and on Unix its directory entry was synced too.
//! Windows uses std's replace/rename semantics and file sync; directory sync is not supported by this implementation.
//! A directory-sync failure occurs after replacement: callers must treat commit outcome as uncertain, not retry a
//! non-idempotent change blindly.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Lock an existing directory's persistent lock file. Never unlink the lock file: its inode is the coordination
/// point across processes. Errors propagate before a caller starts its read-modify-write transaction.
pub fn lock(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(path)?;
    file.lock()?;
    Ok(file)
}

/// Replacement permissions are deliberately distinct for regular state and sensitive data.
#[derive(Clone, Copy)]
pub enum Policy {
    /// Preserve an existing destination's permissions. New files use normal OS defaults.
    Preserve,
    /// Unix owner-only mode (0600), including the temporary file. On Windows the file inherits the parent ACL;
    /// callers must use a private parent directory, as before.
    Private,
}

/// Atomically replace a file in an existing directory, with explicit permissions policy.
pub fn write(path: &Path, bytes: &[u8], policy: Policy) -> io::Result<()> {
    write_with(path, policy, |file| file.write_all(bytes))
}

fn temporary(path: &Path, policy: Policy) -> io::Result<(PathBuf, File)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Private temps must never contain credential data under broader permissions. Ordinary state
        // is empty until any existing destination permissions have been applied.
        opts.mode(if matches!(policy, Policy::Private) { 0o600 } else { 0o666 });
    }
    #[cfg(not(unix))]
    let _ = policy;
    loop {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_extension(format!("tmp-{}-{now:x}-{n:x}", std::process::id()));
        match opts.open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

fn write_with(path: &Path, policy: Policy, fill: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    // Resolve permission errors before writing; only a missing file means there are no prior permissions.
    let permissions = match policy {
        Policy::Preserve => match fs::metadata(path) {
            Ok(meta) => Some(meta.permissions()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        },
        Policy::Private => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                Some(fs::Permissions::from_mode(0o600))
            }
            #[cfg(not(unix))]
            None
        }
    };
    let (tmp, mut file) = temporary(path, policy)?;
    let result = (|| {
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        fill(&mut file)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        #[cfg(unix)]
        {
            let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
            File::open(parent)?.sync_all()?;
        }
        Ok(())
    })();
    if result.is_err() {
        // This call exclusively created this temp file. Never delete another writer's temp on an open failure.
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_write_keeps_old_content_and_removes_temporary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data");
        write(&path, b"old", Policy::Preserve).unwrap();
        let failed = write_with(&path, Policy::Preserve, |file| {
            file.write_all(b"partial")?;
            Err(io::Error::other("injected write failure"))
        });
        assert!(failed.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        // Failure of rename (target is a directory) must also remove only the owned temporary file.
        let blocked = dir.path().join("blocked");
        fs::create_dir(&blocked).unwrap();
        assert!(write(&blocked, b"new", Policy::Preserve).is_err());
        assert!(blocked.is_dir());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn private_policy_restricts_existing_mode_and_preserve_keeps_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("credentials");
        fs::write(&path, b"old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        write(&path, b"private", Policy::Private).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        write(&path, b"updated", Policy::Preserve).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn lock_failure_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        assert!(lock(dir.path()).is_err());
        assert!(lock(&dir.path().join("missing/lock")).is_err());
    }

    #[test]
    fn concurrent_locked_updates_do_not_lose_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("counter");
        let lock_path = dir.path().join("counter.lock");
        write(&path, b"0", Policy::Preserve).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..10 {
                        let _held = lock(&lock_path).unwrap();
                        let value: u32 = fs::read_to_string(&path).unwrap().parse().unwrap();
                        write(&path, (value + 1).to_string().as_bytes(), Policy::Preserve).unwrap();
                    }
                });
            }
        });
        assert_eq!(fs::read_to_string(&path).unwrap(), "40");
    }
}
