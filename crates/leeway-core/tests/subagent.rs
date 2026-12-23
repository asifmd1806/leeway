#![allow(clippy::unwrap_used)]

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
fn a_subagent_runs_on_the_model_and_effort_it_picks_and_its_reply_comes_back() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = Config::layered(&[json!({
        "provider": "main", "model": "big", "api_base": "https://main.example/v1", "reasoning_effort": "max",
        "providers": {
            "main": {"picker": ["big"], "models": {"big": {"pricing_per_million": {"input": 10, "output": 50}, "efforts": ["low", "high", "max"]}}},
            "cheap": {"picker": ["small"], "models": {"small": {"pricing_per_million": {"input": 0.1, "output": 0.5}, "efforts": ["minimal", "low"]}}}
        }
    })])
    .unwrap();

    let child = ScriptedProvider::new(vec![reply("The config lives in src/config.rs.")]);
    type Seen = Arc<Mutex<Vec<(String, Option<String>)>>>;
    let seen: Seen = Arc::default();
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
        call(
            "c1",
            "subagent",
            json!({"task": "Find where the config is read.", "model": "cheap/small", "effort": "medium"}),
        ),
        reply("Done."),
    ]);
    let session = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let mut agent = Agent::with_provider(cfg, session.clone(), reg, Box::new(parent.clone())).unwrap();

    let spec = agent.tool_specs().into_iter().find(|t| t.name == "subagent").expect("the tool is there");
    // The models file is in the description, cheapest first, with the rule and the default.
    let d = &spec.description;
    assert!(d.contains(&leeway_core::models_file::rule()), "{d}");
    assert!(d.contains("default: main/big, effort max"), "{d}");
    let (small, big) =
        (d.find("cheap/small | minimal, low |").unwrap(), d.find("main/big | low, high, max |").unwrap());
    assert!(small < big, "{d}");
    assert_eq!(spec.parameters["properties"]["model"]["enum"], json!(["cheap/small", "main/big"]));
    assert!(spec.parameters["properties"].get("tier").is_none());

    let (status, _) = agent.run("Where is the config read?").unwrap();
    assert_eq!(status, RunStatus::Done);
    // The subagent ran on the model it picked, without the main provider's address.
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
    // Medium isn't one of its levels: it got the nearest, low (the higher on a tie), not the session's max.
    assert_eq!(child_cfg.reasoning_effort.as_deref(), Some("low"));
    let result = parent.requests()[1]
        .iter()
        .find_map(|i| match i {
            Item::ToolResult { output, .. } => Some(output.clone()),
            _ => None,
        })
        .unwrap();
    let result = result
        .split_once('\n')
        .map(|(header, rest)| {
            assert!(header.starts_with("[full output: ") && header.ends_with(" bytes]"), "{header}");
            rest.to_string()
        })
        .unwrap();
    assert!(result.starts_with("[subagent on cheap/small, effort low (cheap/small doesn't take effort \"medium\", so it got \"low\"): done, 1 model call(s)"), "{result}");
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

#[test]
fn a_task_handed_to_a_named_agent_runs_by_its_instructions_and_is_recorded() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
    let work = tmp.path().join("work");
    let agents = leeway_core::agents::project_dir(&work);
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(
        agents.join("reviewer.md"),
        leeway_core::agents::render("reviewer", "Reviews diffs", Some("main/small"), None, "Look for bugs only."),
    )
    .unwrap();
    let cfg = Config::layered(&[
        json!({"provider": "main", "model": "big", "providers": {"main": {"picker": ["big", "small"]}}}),
    ])
    .unwrap();

    let child = ScriptedProvider::new(vec![reply("No bugs.")]);
    let mut reg = Registry::core(&cfg, &work);
    let c = child.clone();
    reg.add_provider(
        "main",
        Arc::new(move |_: &Config| -> anyhow::Result<Box<dyn Provider>> { Ok(Box::new(c.clone())) }),
    );
    let parent = ScriptedProvider::new(vec![
        call("c1", "subagent", json!({"task": "Review the change.", "model": "main/big", "agent": "reviewer"})),
        reply("Done."),
    ]);
    let session = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let mut agent = Agent::with_provider(cfg, session.clone(), reg, Box::new(parent.clone())).unwrap();
    let spec = agent.tool_specs().into_iter().find(|t| t.name == "subagent").unwrap();
    assert!(spec.description.contains("reviewer (Reviews diffs)"), "{}", spec.description);
    assert_eq!(spec.parameters["properties"]["agent"]["enum"], json!(["reviewer"]));

    agent.run("Check my change.").unwrap();
    let dirs: Vec<_> = std::fs::read_dir(session.dir.join("subagents")).unwrap().flatten().collect();
    let child_session = Session::open(&dirs[0].path()).unwrap();
    assert_eq!(child_session.load_meta().unwrap().agent.as_deref(), Some("reviewer"));
    assert!(std::fs::read_to_string(child_session.prompt_path())
        .unwrap()
        .ends_with("# Your role: reviewer\n\nLook for bugs only.\n"));
    // The agent's own model wins over the one asked for.
    let cfg: Config = serde_json::from_str(&std::fs::read_to_string(child_session.config_path()).unwrap()).unwrap();
    assert_eq!(cfg.model, "small");
}

/// Counts the person's messages and session ends a hook is told about.
#[derive(Default)]
struct Prompts(Mutex<Vec<String>>);

impl leeway_core::hooks::Hook for Prompts {
    fn on_user_prompt(&self, _ev: &leeway_core::hooks::SessionEvent<'_>, prompt: &str) {
        self.0.lock().unwrap().push(format!("prompt {prompt}"));
    }
    fn on_session_end(&self, _ev: &leeway_core::hooks::SessionEvent<'_>, reason: &str) {
        self.0.lock().unwrap().push(format!("end {reason}"));
    }
}

#[test]
fn a_subagents_task_is_not_the_persons_message() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = Config::layered(&[json!({"provider": "main", "model": "big"})]).unwrap();
    let child = ScriptedProvider::new(vec![reply("found it")]);
    let mut reg = Registry::core(&cfg, &work);
    let c = child.clone();
    reg.add_provider(
        "main",
        Arc::new(move |_: &Config| -> anyhow::Result<Box<dyn Provider>> { Ok(Box::new(c.clone())) }),
    );
    let hook = Arc::new(Prompts::default());
    reg.add_hook(hook.clone());
    let parent = ScriptedProvider::new(vec![call("c1", "subagent", json!({"task": "Look around."})), reply("Done.")]);
    let session = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let mut agent = Agent::with_provider(cfg, session, reg, Box::new(parent)).unwrap();
    agent.run("Find it").unwrap();
    assert_eq!(child.requests().len(), 1, "the subagent ran");
    drop(agent);
    assert_eq!(*hook.0.lock().unwrap(), vec!["prompt Find it".to_string(), "end other".to_string()]);
}
