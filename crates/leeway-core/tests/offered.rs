//! A tool the person turned off (the browser's, Settings > Browser) leaves the model's tool list at the next request,
//! in a running chat too, and a call to it is refused without running it.
#![allow(clippy::unwrap_used)]

use leeway_core::plugin::Registry;
use leeway_core::session::Session;
use leeway_core::testing::{call, reply, ScriptedProvider};
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use leeway_core::{Agent, Config};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

struct Switchable {
    on: Arc<AtomicBool>,
    ran: Arc<AtomicUsize>,
}

impl Tool for Switchable {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "switchable".into(),
            description: "A tool that can be turned off.".into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }
    fn call(&self, _args: &Value, _ctx: &ToolContext<'_>) -> Result<String, String> {
        self.ran.fetch_add(1, Ordering::SeqCst);
        Ok("ran".into())
    }
    fn offered(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }
}

#[test]
fn a_tool_turned_off_is_not_offered_and_not_run() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = Config::layered(&[json!({"undo_files": false})]).unwrap();
    let session = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let provider = ScriptedProvider::new(vec![]);
    let mut reg = Registry::core(&cfg, &work);
    let (on, ran) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicUsize::new(0)));
    reg.add_tool(Arc::new(Switchable { on: on.clone(), ran: ran.clone() }));
    let mut agent = Agent::with_provider(cfg, session, reg, Box::new(provider.clone())).unwrap();
    let offered = |a: &Agent| a.tool_specs().iter().any(|t| t.name == "switchable");

    assert!(offered(&agent));
    provider.push(vec![call("c1", "switchable", json!({})), reply("Done.")]);
    agent.submit("Use it.", vec![]).unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 1);

    // Turned off while the chat runs: gone from the next request, and a call to it runs nothing.
    on.store(false, Ordering::SeqCst);
    assert!(!offered(&agent));
    provider.push(vec![call("c2", "switchable", json!({})), reply("It's off.")]);
    agent.submit("Use it again.", vec![]).unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    let last = provider.requests().pop().unwrap();
    assert!(
        last.iter().any(|i| i.text().contains("switchable is turned off")),
        "{:?}",
        last.iter().map(|i| i.text()).collect::<Vec<_>>()
    );

    // And back on.
    on.store(true, Ordering::SeqCst);
    assert!(offered(&agent));
}
