//! Verify the model's callable name stays separate from the original MCP identity and legacy hook spelling.
#![allow(clippy::unwrap_used)]

use leeway_core::hooks::{Hook, HookResponse, Permission, SessionEvent, ToolEvent, ToolOutcome};
use leeway_core::permission::{Gate, Mode};
use leeway_core::plugin::Registry;
use leeway_core::session::Session;
use leeway_core::testing::{call, reply, ScriptedProvider};
use leeway_core::tool::{McpIdentity, Tool, ToolContext, ToolSpec};
use leeway_core::{Agent, Config};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

const API: &str = "mcp-digest";
const HOOK: &str = "files__write_file";

struct Mapped;
impl Tool for Mapped {
    fn spec(&self) -> ToolSpec {
        ToolSpec { name: API.into(), description: "test MCP tool".into(), parameters: json!({"type": "object"}) }
    }

    fn hook_name(&self) -> String {
        HOOK.into()
    }

    fn mcp_identity(&self) -> Option<McpIdentity> {
        Some(McpIdentity { server: "files".into(), tool: "write/file".into() })
    }

    fn call(&self, _: &Value, _: &ToolContext<'_>) -> Result<String, String> {
        Ok("completed".into())
    }
}

struct RecordingHook(Mutex<Vec<(String, String)>>);
impl RecordingHook {
    fn record(&self, event: &str, subject: &str, info: &leeway_core::hooks::HookInfo) {
        assert_eq!(subject, HOOK);
        assert_eq!(info.mcp_tool.as_ref().unwrap().tool, "write/file");
        assert_eq!(info.mcp_tool.as_ref().unwrap().server, "files");
        self.0.lock().unwrap().push((event.into(), subject.into()));
    }
}

impl Hook for RecordingHook {
    fn before_tool(&self, ev: &ToolEvent<'_>) -> HookResponse {
        self.record("pre", ev.tool, ev.info);
        if ev.args["block"] == true {
            HookResponse::blocked("denied by the legacy hook".into())
        } else {
            HookResponse::default()
        }
    }
    fn after_tool(&self, ev: &ToolEvent<'_>, _: &ToolOutcome<'_>) -> HookResponse {
        self.record("post", ev.tool, ev.info);
        HookResponse::default()
    }
    fn moment(&self, ev: &SessionEvent<'_>, event: &str, subject: &str, fields: &Value) -> HookResponse {
        if event == "PermissionRequest" {
            self.record("permission", subject, ev.info);
            assert_eq!(fields["tool_name"], HOOK);
            HookResponse { permission: Some(Permission::Allow), ..Default::default() }
        } else {
            HookResponse::default()
        }
    }
}

struct AskingGate;
impl Gate for AskingGate {
    fn mode(&self) -> Mode {
        Mode::Ask
    }
    fn ask(&self, _: &str, _: &Value, _: Option<&str>) -> Option<String> {
        panic!("permission hook should provide the decision");
    }
}

#[test]
fn actual_agent_uses_legacy_hook_identity_for_direct_mcp_calls() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", tmp.path().join("home"));
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = Config::layered(&[json!({"undo_files": false})]).unwrap();
    let session = Session::create(&tmp.path().join("sessions"), &work, &cfg).unwrap();
    let provider = ScriptedProvider::new(vec![]);
    let mut reg = Registry::core(&cfg, &work);
    let hook = Arc::new(RecordingHook(Mutex::new(vec![])));
    reg.add_tool(Arc::new(Mapped));
    reg.add_hook(hook.clone());
    reg.set_gate(Arc::new(AskingGate));
    let mut agent = Agent::with_provider(cfg, session, reg, Box::new(provider.clone())).unwrap();
    provider.push(vec![call("c1", API, json!({"block": true})), call("c2", API, json!({})), reply("Done.")]);
    agent.submit("Use the MCP tool.", vec![]).unwrap();
    let got = hook.0.lock().unwrap().iter().map(|(e, _)| e.clone()).collect::<Vec<_>>();
    assert_eq!(got, ["pre", "pre", "permission", "post"]);
}
