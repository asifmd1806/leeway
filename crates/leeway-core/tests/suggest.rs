use leeway_core::config::Config;
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::session::Session;
use leeway_core::testing::{reply, ScriptedProvider};
use leeway_core::Agent;
use serde_json::json;
use std::sync::{Arc, Mutex};

/// A session on main/big with the fast tier on cheap/small; `cheap` answers from `script`, and each model it is
/// asked for is noted in the returned list.
fn agent(tmp: &std::path::Path, cheap: Vec<Result<leeway_core::provider::Response, leeway_core::provider::ProviderError>>, main: &ScriptedProvider) -> (Agent, Arc<Mutex<Vec<String>>>) {
    std::env::set_var("LEEWAY_HOME", tmp.join("home"));
    let work = tmp.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = Config::layered(&[json!({"provider": "main", "model": "big", "model_tiers": {"fast": "cheap/small"}})]).unwrap();
    let cheap = ScriptedProvider::new(cheap);
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let mut reg = Registry::core(&cfg, &work);
    let (c, a) = (cheap.clone(), asked.clone());
    reg.add_provider(
        "cheap",
        Arc::new(move |config: &Config| -> anyhow::Result<Box<dyn Provider>> {
            a.lock().unwrap().push(format!("cheap/{}", config.model));
            Ok(Box::new(c.clone()))
        }),
    );
    reg.add_provider("main", Arc::new(|_: &Config| -> anyhow::Result<Box<dyn Provider>> { anyhow::bail!("not used") }));
    let session = Session::create(&tmp.join("sessions"), &work, &cfg).unwrap();
    (Agent::with_provider(cfg, session, reg, Box::new(main.clone())).unwrap(), asked)
}

#[test]
fn suggestions_go_to_the_fast_tier_and_fall_back_to_the_session_s_model() {
    // The fast tier answers: the session's model is asked only for the turn.
    let tmp = tempfile::tempdir().unwrap();
    let main = ScriptedProvider::new(vec![reply("Added the test.")]);
    let (mut a, asked) = agent(tmp.path(), vec![reply("Run the tests")], &main);
    a.run("Add a test for the parser.").unwrap();
    assert_eq!(a.suggest_next("").unwrap().as_deref(), Some("Run the tests"));
    assert_eq!(asked.lock().unwrap().as_slice(), &["cheap/small".to_string()]);
    assert_eq!(main.requests().len(), 1);

    // "session" skips the cheaper model.
    let tmp = tempfile::tempdir().unwrap();
    let main = ScriptedProvider::new(vec![reply("Added the test."), reply("Commit it")]);
    let (mut a, asked) = agent(tmp.path(), vec![], &main);
    a.run("Add a test for the parser.").unwrap();
    assert_eq!(a.suggest_next("session").unwrap().as_deref(), Some("Commit it"));
    assert!(asked.lock().unwrap().is_empty());

    // The cheaper model fails: the session's model makes the suggestion.
    let tmp = tempfile::tempdir().unwrap();
    let main = ScriptedProvider::new(vec![reply("Added the test."), reply("Commit it")]);
    let (mut a, asked) = agent(tmp.path(), vec![], &main);
    a.run("Add a test for the parser.").unwrap();
    assert_eq!(a.suggest_next("cheap/tiny").unwrap().as_deref(), Some("Commit it"));
    assert_eq!(asked.lock().unwrap().as_slice(), &["cheap/tiny".to_string()]);
    assert_eq!(main.requests().len(), 2);
}
