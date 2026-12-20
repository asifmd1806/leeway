//! The log as a program uses it: lines land in the day's file as JSON, with secrets out, at the level set.
#![allow(clippy::unwrap_used)]

#[test]
fn lines_land_in_the_days_file_without_secrets() {
    std::env::remove_var("LEEWAY_LOG");
    let d = tempfile::tempdir().unwrap();
    leeway_log::init_in(
        d.path().join("logs"),
        leeway_log::Options { app: "test".into(), level: Some("info".into()), ..Default::default() },
    );
    leeway_log::redact::remember("ACME_API_KEY", "acme-key-0123456789");

    tracing::warn!(target: "mcp", server = "github", session = "s-42", "could not start: sent acme-key-0123456789");
    tracing::debug!(target: "backend", "not at info");
    leeway_log::set_level("debug").unwrap();
    tracing::debug!(target: "backend", "now at debug");
    assert!(leeway_log::set_level("loud").is_err());

    let files = leeway_log::files();
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].1.file_name().unwrap().to_string_lossy().starts_with("leeway-"));
    let text = std::fs::read_to_string(&files[0].1).unwrap();
    assert!(!text.contains("acme-key-0123456789"), "{text}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&files[0].1).unwrap().permissions().mode() & 0o777, 0o600);
    }

    let all = leeway_log::read(&leeway_log::Query::default());
    let said: Vec<&str> = all.iter().map(|e| e.message.as_str()).collect();
    assert_eq!(said, ["started", "could not start: sent [redacted:ACME_API_KEY]", "now at debug"], "{text}");
    assert_eq!(all[0].fields["app"], "test");
    assert_eq!(all[1].fields["server"], "github");
    let warn = leeway_log::read(&leeway_log::Query {
        level: Some("warn".into()),
        session: Some("s-4".into()),
        ..Default::default()
    });
    assert_eq!(warn.len(), 1);
}
