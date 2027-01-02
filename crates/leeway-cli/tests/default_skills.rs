//! Exercise the real CLI's default skill listing and local discovery, with no model or network.
#![allow(clippy::unwrap_used)]

use serde_json::Value;
use std::process::Command;

#[test]
fn default_skills_are_listed_and_searchable_in_the_cli_without_project_files() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(home.join("config.json"), r#"{"tool_search_model":"off"}"#).unwrap();
    let run = |args: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_leeway"))
            .current_dir(&work)
            .env("LEEWAY_HOME", &home)
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        String::from_utf8(result.stdout).unwrap()
    };
    let listed = run(&["--no-project-files", "skills"]);
    assert!(listed.contains("browser:") && listed.contains("computer-use:"), "{listed}");
    for (query, name) in [("browser web tabs", "browser"), ("computer desktop screenshot input", "computer-use")] {
        let found: Value = serde_json::from_str(&run(&["skills", "search", query, "--all", "--json"])).unwrap();
        assert_eq!(found["hits"][0]["name"], name, "{found}");
        let row = found["hits"].as_array().unwrap().iter().find(|r| r["name"] == name).unwrap();
        assert_eq!(row["source"], "built-in");
        assert!(row["path"].as_str().unwrap().contains("builtin-skills"));
        assert!(row["score"].as_f64().unwrap() > 0.0, "{row}");
    }
    // An ordinary user override remains authoritative even when workspace files are disabled.
    let mine = home.join("skills/browser");
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::write(mine.join("SKILL.md"), "---\nname: browser\ndescription: User browser policy\n---\n").unwrap();
    let listed = run(&["--no-project-files", "skills"]);
    assert_eq!(listed.lines().filter(|line| line.starts_with("browser:")).count(), 1);
    assert!(listed.contains("browser: User browser policy"), "{listed}");
}
