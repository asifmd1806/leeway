//! Test-only setup for scripted agent scenarios. Individual tests still own scripts, gates and observers.

#[path = "../../../test-support/isolated_home.rs"]
mod isolated_home;

use leeway_core::plugin::Registry;
use leeway_core::provider::ProviderError;
use leeway_core::session::Session;
use leeway_core::testing::ScriptedProvider;
use leeway_core::{Agent, Config, Response};
use serde_json::{json, Value};
use std::path::PathBuf;

pub fn enter(name: &str) -> bool {
    isolated_home::enter(name, false)
}

pub struct Fixture {
    pub root: PathBuf,
    pub work: PathBuf,
    // Keep each session/work folder alive until its Agent and Session are dropped. The outer process owns Leeway home.
    pub _tmp: tempfile::TempDir,
}

pub fn fixture() -> Fixture {
    let tmp = tempfile::tempdir_in(isolated_home::root()).unwrap();
    let root = tmp.path().join("sessions");
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    Fixture { root, work, _tmp: tmp }
}

pub fn agent(
    f: &Fixture,
    cfg: Value,
    script: Vec<Result<Response, ProviderError>>,
) -> (Agent, ScriptedProvider, Session) {
    agent_with(f, cfg, script, |_, _| {})
}

/// Configure a scenario-specific gate, hook or tool before constructing the agent (which may emit start events).
pub fn agent_with(
    f: &Fixture,
    cfg: Value,
    script: Vec<Result<Response, ProviderError>>,
    setup: impl FnOnce(&mut Registry, &ScriptedProvider),
) -> (Agent, ScriptedProvider, Session) {
    let cfg = Config::layered(&[cfg]).unwrap();
    let session = Session::create(&f.root, &f.work, &cfg).unwrap();
    let provider = ScriptedProvider::new(script);
    let mut reg = Registry::core(&cfg, &f.work);
    setup(&mut reg, &provider);
    let a = Agent::with_provider(cfg, session.clone(), reg, Box::new(provider.clone())).unwrap();
    (a, provider, session)
}

pub fn bash(cmd: &str) -> Value {
    json!({"command": cmd, "description": "test"})
}
