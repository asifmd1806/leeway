//! Smoke-test the shared Git and wait fixtures without constructing an application backend.
#![allow(clippy::unwrap_used)]

#[path = "common/git.rs"]
mod git_fixture;
#[path = "common/poll.rs"]
mod poll;

#[test]
fn git_returns_success_and_failure_with_repository_local_identity() {
    let tmp = tempfile::tempdir().unwrap();
    if !git_fixture::git(tmp.path(), &["init", "-q"]) {
        eprintln!("git is not here; skipping");
        return;
    }
    assert!(git_fixture::git(tmp.path(), &["config", "user.email", "t@example.com"]));
    assert!(git_fixture::git(tmp.path(), &["config", "user.name", "T"]));
    assert!(git_fixture::git(tmp.path(), &["commit", "--allow-empty", "-qm", "start"]));
    assert!(!git_fixture::git(tmp.path(), &["rev-parse", "--verify", "refs/heads/does-not-exist"]));
}

#[test]
fn poll_checks_immediately_and_rechecks_until_ready() {
    let mut checks = 0;
    poll::wait("an already-ready item", || {
        checks += 1;
        true
    });
    assert_eq!(checks, 1);
    poll::wait("a delayed item", || {
        checks += 1;
        checks == 3
    });
    assert_eq!(checks, 3);
}
