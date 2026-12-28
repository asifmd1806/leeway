//! An integration test that needs Leeway's home directory runs its original assertions in an isolated process.
//! The parent owns the temporary directory and gives the child its environment before startup: do not mutate
//! process-global LEEWAY_HOME (or HOME) in a multithreaded test binary.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Command;

const CASE: &str = "LEEWAY_ISOLATED_TEST_CASE";
const ROOT: &str = "LEEWAY_ISOLATED_TEST_ROOT";

/// Each named test calls this first. The parent runs exactly that test in a child and returns false; the child
/// returns true and executes the original assertions. The marker proves the child actually entered the test.
pub fn enter(name: &str, user_home: bool) -> bool {
    if std::env::var_os(CASE).as_deref() == Some(OsStr::new(name)) {
        let root = root();
        if user_home {
            assert_eq!(std::env::var_os("HOME").as_deref(), Some(root.as_os_str()));
        }
        std::fs::write(root.join("entered"), name).unwrap();
        return true;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(CASE, name)
        .env(ROOT, tmp.path())
        .env("LEEWAY_HOME", tmp.path().join("home"));
    if user_home {
        cmd.env("HOME", tmp.path());
    }
    let output = cmd.output().expect("start isolated integration test");
    let entered = std::fs::read_to_string(tmp.path().join("entered")).ok();
    assert!(
        output.status.success() && entered.as_deref() == Some(name),
        "isolated test {name} failed or did not run ({}):\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    false
}

/// Temporary root owned by the parent until the child (and all its threads) exits.
pub fn root() -> PathBuf {
    let root = PathBuf::from(std::env::var_os(ROOT).expect("enter the isolated test first"));
    assert_eq!(std::env::var_os("LEEWAY_HOME"), Some(root.join("home").into_os_string()));
    root
}
