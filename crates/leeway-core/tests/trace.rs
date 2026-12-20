//! A session's trace: one trace for the whole session, its subagent's run nested under the tool call that started
//! it, nothing written while traces are off.
#![allow(clippy::unwrap_used)]

use leeway_core::config::Config;
use leeway_core::plugin::Registry;
use leeway_core::provider::{Provider, ProviderError};
use leeway_core::session::Session;
use leeway_core::testing::{call, reply, ScriptedProvider};
use leeway_core::{trace, Agent, RunStatus};
use serde_json::json;
use std::sync::Arc;

#[test]
fn a_session_with_a_subagent_is_one_trace() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = Config::layered(&[json!({
        "provider": "main", "model": "big", "request_max_retries": 2,
        "providers": {"main": {"picker": ["big"]}, "cheap": {"picker": ["small"]}}
    })])
    .unwrap();
    let mut reg = Registry::core(&cfg, &work);
    let child = ScriptedProvider::new(vec![call("k1", "bash", json!({"command": "echo hi"})), reply("Found it.")]);
    let c = child.clone();
    reg.add_provider(
        "cheap",
        Arc::new(move |_: &Config| -> anyhow::Result<Box<dyn Provider>> { Ok(Box::new(c.clone())) }),
    );

    // Off: the session runs and no trace is written.
    trace::set_enabled(false);
    let quiet = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let mut agent = Agent::with_provider(
        cfg.clone(),
        quiet.clone(),
        reg.clone(),
        Box::new(ScriptedProvider::new(vec![reply("ok")])),
    )
    .unwrap();
    agent.run("hello").unwrap();
    assert!(!quiet.log_dir().join(trace::FILE).exists());

    trace::set_enabled(true);
    let parent = ScriptedProvider::new(vec![
        Err(ProviderError::Http { status: 429, body: "slow down".into(), retry_after: Some(0.01) }),
        call("c1", "subagent", json!({"task": "Find the config.", "model": "cheap/small"})),
        call("c2", "no_such_tool", json!({})),
        reply("Done."),
    ]);
    let session = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let mut agent = Agent::with_provider(cfg, session.clone(), reg, Box::new(parent)).unwrap();
    let (status, _) = agent.run("Where is the config?").unwrap();
    assert_eq!(status, RunStatus::Done);

    let spans = trace::read(&session.log_dir().join(trace::FILE));
    let by = |name: &str| spans.iter().filter(|s| s.name == name).collect::<Vec<_>>();
    let session_span = by("session");
    assert_eq!(session_span.len(), 1);
    assert_eq!(session_span[0].attrs["gen_ai.conversation.id"], agent.meta.session_id.as_str());
    let run = by("invoke_agent leeway");
    assert_eq!(run.len(), 1);
    assert_eq!(run[0].parent.as_deref(), Some(session_span[0].id.as_str()));
    let chats = by("chat big");
    assert_eq!(chats.len(), 3);
    assert!(chats.iter().all(|c| c.parent.as_deref() == Some(run[0].id.as_str())));
    // The rate limit was retried inside the first call: an event, not a failed span.
    assert_eq!(chats[0].events[0]["name"], "retry");
    assert_eq!(chats[0].events[0]["attrs"]["error.type"], "rate_limited");
    let sub = by("execute_tool subagent");
    assert_eq!(sub.len(), 1);
    let sub_run = by("invoke_agent subagent");
    assert_eq!(sub_run.len(), 1);
    assert_eq!(sub_run[0].parent.as_deref(), Some(sub[0].id.as_str()));
    let bash = by("execute_tool bash");
    assert_eq!(bash.len(), 1);
    assert_eq!(bash[0].attrs["gen_ai.tool.call.arguments"], r#"{"command":"echo hi"}"#);
    let child_chat = by("chat small");
    assert_eq!(child_chat.len(), 2);
    assert!(child_chat.iter().all(|c| c.parent.as_deref() == Some(sub_run[0].id.as_str())));
    let unknown = by("execute_tool no_such_tool");
    assert_eq!(unknown[0].attrs["error.type"], "bad_request");
    // Every span is in the same trace, in the parent's file; the subagent's own folder has none.
    let raw = trace::raw(&session.log_dir().join(trace::FILE));
    assert!(raw.iter().all(|s| s["traceId"] == trace::trace_id(&agent.meta.session_id)));
    let subdir = std::fs::read_dir(session.dir.join("subagents")).unwrap().flatten().next().unwrap().path();
    assert!(!subdir.join("log").join(trace::FILE).exists());
    trace::set_enabled(false);
}
