use leeway_core::config::Config;
use leeway_core::item::Item;
use leeway_core::plugin::Registry;
use leeway_core::provider::Provider;
use leeway_core::session::Session;
use leeway_core::testing::{call, reply, ScriptedProvider};
use leeway_core::{Agent, RunStatus};
use serde_json::json;
use std::sync::{Arc, Mutex};

#[test]
fn a_subagent_runs_on_its_tiers_model_and_its_reply_comes_back() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = Config::layered(&[json!({
        "provider": "main", "model": "big", "api_base": "https://main.example/v1",
        "model_tiers": {"fast": "cheap/small"}
    })])
    .unwrap();

    let child = ScriptedProvider::new(vec![reply("The config lives in src/config.rs.")]);
    let seen: Arc<Mutex<Vec<(String, Option<String>)>>> = Arc::default();
    let mut reg = Registry::core(&cfg, &work);
    let (c, s) = (child.clone(), seen.clone());
    reg.add_provider(
        "cheap",
        Arc::new(move |config: &Config| -> anyhow::Result<Box<dyn Provider>> {
            s.lock().unwrap().push((config.model.clone(), config.api_base.clone()));
            Ok(Box::new(c.clone()))
        }),
    );
    reg.add_provider("main", Arc::new(|_: &Config| -> anyhow::Result<Box<dyn Provider>> { anyhow::bail!("not used") }));

    let parent = ScriptedProvider::new(vec![
        call("c1", "subagent", json!({"task": "Find where the config is read.", "tier": "fast"})),
        reply("Done."),
    ]);
    let session = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let mut agent = Agent::with_provider(cfg, session.clone(), reg, Box::new(parent.clone())).unwrap();

    let spec = agent.tool_specs().into_iter().find(|t| t.name == "subagent").expect("the tool is there");
    assert!(spec.description.contains("fast: cheap/small"), "{}", spec.description);
    assert!(spec.description.contains("standard: main/big (unassigned"), "{}", spec.description);

    let (status, _) = agent.run("Where is the config read?").unwrap();
    assert_eq!(status, RunStatus::Done);
    // The subagent ran on the fast tier's provider and model, without the main provider's address.
    assert_eq!(seen.lock().unwrap().as_slice(), &[("small".to_string(), None)]);
    let child_reqs = child.requests();
    assert!(child_reqs[0][0].text().ends_with("Find where the config is read."));
    // ...and it had no subagent tool of its own.
    let child_cfg: Config = {
        let dirs: Vec<_> = std::fs::read_dir(session.dir.join("subagents")).unwrap().flatten().collect();
        assert_eq!(dirs.len(), 1);
        serde_json::from_str(&std::fs::read_to_string(dirs[0].path().join("config.json")).unwrap()).unwrap()
    };
    assert!(!child_cfg.subagents);
    let result = parent.requests()[1]
        .iter()
        .find_map(|i| match i {
            Item::ToolResult { output, .. } => Some(output.clone()),
            _ => None,
        })
        .unwrap();
    let result = result.split_once('\n').map(|(header, rest)| {
        assert!(header.starts_with("[full output: ") && header.ends_with(" bytes]"), "{header}");
        rest.to_string()
    }).unwrap();
    assert!(result.starts_with("[subagent, fast tier, on cheap/small: done, 1 model call(s)"), "{result}");
    assert!(result.ends_with("The config lives in src/config.rs."), "{result}");
}

#[test]
fn subagents_can_be_turned_off() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
    let cfg = Config::layered(&[json!({"subagents": false})]).unwrap();
    let session = Session::create(&tmp.path().join("s"), tmp.path(), &cfg).unwrap();
    let reg = Registry::core(&cfg, tmp.path());
    let agent = Agent::with_provider(cfg, session, reg, Box::new(ScriptedProvider::new(vec![]))).unwrap();
    assert!(agent.tool_specs().iter().all(|t| t.name != "subagent"));
}
