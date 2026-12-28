//! Git commands used by tests that configure their own repository-local identity.

use std::path::Path;
use std::process::Command;

/// Return false if Git cannot run or exits unsuccessfully, leaving skip/assert policy to the caller.
pub fn git(dir: &Path, args: &[&str]) -> bool {
    match Command::new("git").arg("-C").arg(dir).args(args).output() {
        Ok(out) if out.status.success() => true,
        Ok(out) => {
            eprintln!("git {args:?} in {} ({}): {}", dir.display(), out.status, String::from_utf8_lossy(&out.stderr));
            false
        }
        Err(err) => {
            eprintln!("git {args:?} in {}: {err}", dir.display());
            false
        }
    }
}
