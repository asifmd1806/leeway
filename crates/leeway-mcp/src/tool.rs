//! One MCP server tool, offered to the model as a Leeway tool.

use crate::client::{CallError, ServerSpec};
use crate::link::Link;
use base64::Engine;
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

/// Tool names reach model APIs that accept `[A-Za-z0-9_-]{1,64}`.
/// Preserve the usual SERVER__TOOL spelling when its separator is unambiguous.
/// Other names use a digest of the original, length-delimited identity (never of a lossy sanitized name).
pub fn tool_name(server: &str, tool: &str) -> String {
    let safe = |s: &str| {
        !s.is_empty() && !s.contains("__") && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    if safe(server)
        && safe(tool)
        && !server.ends_with('_')
        && !tool.starts_with('_')
        && server.len() + tool.len() + 2 <= 64
    {
        return format!("{server}__{tool}");
    }
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    hash.update(&(server.len() as u64).to_be_bytes());
    hash.update(server.as_bytes());
    hash.update(tool.as_bytes());
    let digest = hash.finish();
    // This namespace has no double underscore, so it cannot collide with a legacy-form name.
    let suffix: String = digest.as_ref()[..30].iter().map(|b| format!("{b:02x}")).collect();
    format!("mcp-{suffix}")
}

/// Compatibility spelling for existing hooks. Reconstruct from the original server/tool
/// rather than attempting to reverse the callable name's digest. Hook matching must not
/// change just because a provider API requires a collision-resistant name.
fn legacy_hook_name(server: &str, tool: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
    };
    let full = format!("{}__{}", clean(server), clean(tool));
    if full.len() <= 64 {
        return full;
    }
    let mut h: u64 = 0xcbf29ce484222325;
    for b in full.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    format!("{}_{:08x}", &full[..55], h as u32)
}

/// Check the object-shaped input schema before modifying or presenting it.
/// Missing inputSchema/type/properties are accepted for older servers; malformed supplied values are not.
fn input_schema(def: &Value) -> Result<Value, String> {
    let mut schema = match def.get("inputSchema") {
        None => json!({}),
        Some(Value::Object(o)) => Value::Object(o.clone()),
        Some(_) => return Err("inputSchema must be an object".into()),
    };
    match schema.get("type") {
        None => schema["type"] = json!("object"),
        Some(Value::String(t)) if t == "object" => {}
        _ => return Err("inputSchema.type must be object".into()),
    }
    match schema.get("properties") {
        None => schema["properties"] = json!({}),
        Some(Value::Object(_)) => {}
        _ => return Err("inputSchema.properties must be an object".into()),
    }
    if let Some(required) = schema.get("required") {
        if !required.as_array().is_some_and(|a| a.iter().all(Value::is_string)) {
            return Err("inputSchema.required must be an array of strings".into());
        }
    }
    Ok(schema)
}

/// Exclude invalid and ambiguous definitions, without discarding healthy siblings or a server's connection.
/// A duplicate raw name is ambiguous even if the definitions happen to have different descriptions.
pub(crate) fn valid_definitions(server: &str, defs: Vec<Value>, only: Option<&[String]>) -> Vec<Value> {
    let mut counts = std::collections::HashMap::new();
    for d in &defs {
        if let Some(name) = d.get("name").and_then(Value::as_str) {
            *counts.entry(name.to_string()).or_insert(0usize) += 1;
        }
    }
    defs.into_iter()
        .filter_map(|mut d| {
            let Some(name) = d.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()) else {
                tracing::warn!(target: "mcp", server, "MCP tool has no valid name; skipped");
                return None;
            };
            if only.is_some_and(|o| !o.iter().any(|n| n == name)) {
                return None;
            }
            if counts.get(name).copied().unwrap_or(0) > 1 {
                tracing::warn!(target: "mcp", server, tool = name, "Duplicate MCP tool name; skipped");
                return None;
            }
            match input_schema(&d) {
                Ok(schema) => {
                    d["inputSchema"] = schema;
                    Some(d)
                }
                Err(error) => {
                    tracing::warn!(target: "mcp", server, tool = name, %error, "Invalid MCP tool schema; skipped");
                    None
                }
            }
        })
        .collect()
}

pub struct McpTool {
    link: Arc<Link>,
    /// The name the server knows the tool by.
    remote: String,
    spec: ToolSpec,
    timeout: Duration,
    /// The tool's definition as the server listed it.
    def: Value,
    /// The server's own `mode`, if it set one.
    pub mode: Option<crate::Mode>,
}

impl McpTool {
    pub fn new(link: Arc<Link>, server: &str, def: &Value, timeout: Duration) -> Option<McpTool> {
        let remote = def.get("name").and_then(Value::as_str)?.to_string();
        let mut description = def.get("description").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let title = def.get("title").or_else(|| def.pointer("/annotations/title")).and_then(Value::as_str);
        if description.is_empty() {
            description = title.unwrap_or(&remote).to_string();
        }
        description.push_str(&format!("\n\n(Tool `{remote}` from the MCP server `{server}`.)"));
        let parameters = input_schema(def).ok()?;
        Some(McpTool {
            spec: ToolSpec { name: tool_name(server, &remote), description, parameters },
            link,
            remote,
            timeout,
            def: def.clone(),
            mode: None,
        })
    }

    /// The tool's definition as the server listed it (`name`, `description`, `inputSchema`, ...).
    pub fn definition(&self) -> &Value {
        &self.def
    }

    /// Call the tool and return the server's `tools/call` result as it came.
    pub fn call_raw(&self, args: &Value, cancel: Option<&AtomicBool>) -> Result<Value, CallError> {
        let arguments = if args.is_object() { args.clone() } else { json!({}) };
        let params = json!({"name": self.remote, "arguments": arguments});
        self.link.request("tools/call", params, self.timeout, cancel)
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// The server this tool comes from.
    pub fn server(&self) -> &str {
        self.link.name()
    }

    /// The server's connection.
    pub fn link(&self) -> &Arc<Link> {
        &self.link
    }

    /// The server's name for this tool.
    pub fn remote_name(&self) -> &str {
        &self.remote
    }
}

/// Turn a `tools/call` result into text for the model. Images and binary resources are saved next to the tool's
/// output file and named in the text.
pub fn render_result(result: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
    let mut parts: Vec<String> = vec![];
    let mut n = 0;
    let mut save = |data: &str, ext: &str| -> String {
        n += 1;
        let stem = ctx.output_path.file_stem().and_then(|s| s.to_str()).unwrap_or("mcp").to_string();
        let path = ctx.output_path.with_file_name(format!("{stem}-{n}.{ext}"));
        match base64::engine::general_purpose::STANDARD.decode(data.trim()) {
            Ok(bytes) => match std::fs::write(&path, bytes) {
                Ok(()) => path.display().to_string(),
                Err(e) => format!("(could not save: {e})"),
            },
            Err(e) => format!("(unreadable base64: {e})"),
        }
    };
    let ext_of =
        |mime: &str| mime.rsplit('/').next().unwrap_or("bin").split(['+', ';']).next().unwrap_or("bin").to_string();
    for c in result.get("content").and_then(Value::as_array).into_iter().flatten() {
        let mime = c.get("mimeType").and_then(Value::as_str).unwrap_or("application/octet-stream");
        match c.get("type").and_then(Value::as_str).unwrap_or("") {
            "text" => parts.push(c.get("text").and_then(Value::as_str).unwrap_or("").to_string()),
            "image" | "audio" => {
                let kind = c["type"].as_str().unwrap_or("file");
                let p = save(c.get("data").and_then(Value::as_str).unwrap_or(""), &ext_of(mime));
                parts.push(format!("[{kind} {mime} saved to {p}]"));
            }
            "resource" => {
                let r = &c["resource"];
                let uri = r.get("uri").and_then(Value::as_str).unwrap_or("");
                if let Some(t) = r.get("text").and_then(Value::as_str) {
                    parts.push(format!("[resource {uri}]\n{t}"));
                } else if let Some(b) = r.get("blob").and_then(Value::as_str) {
                    let mime = r.get("mimeType").and_then(Value::as_str).unwrap_or(mime);
                    let p = save(b, &ext_of(mime));
                    parts.push(format!("[resource {uri} ({mime}) saved to {p}]"));
                }
            }
            "resource_link" => {
                let uri = c.get("uri").and_then(Value::as_str).unwrap_or("");
                let name = c.get("name").and_then(Value::as_str).unwrap_or("");
                parts.push(format!("[resource link {name} {uri}]").replace("  ", " "));
            }
            other => parts.push(format!("[{other} content]\n{c}")),
        }
    }
    if parts.is_empty() {
        if let Some(s) = result.get("structuredContent") {
            parts.push(serde_json::to_string_pretty(s).unwrap_or_default());
        }
    }
    let text = parts.join("\n");
    let limit = ctx.config.tool_output_max_chars;
    let text = if limit > 0 && text.chars().count() > limit {
        let _ = std::fs::write(&ctx.output_path, &text);
        leeway_core::util::truncate_middle(&text, limit, None)
    } else {
        text
    };
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        Err(if text.trim().is_empty() { "the tool reported an error".into() } else { text })
    } else {
        Ok(text)
    }
}

impl Tool for McpTool {
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    fn hook_name(&self) -> String {
        legacy_hook_name(self.server(), self.remote_name())
    }

    fn mcp_identity(&self) -> Option<leeway_core::tool::McpIdentity> {
        Some(leeway_core::tool::McpIdentity { server: self.server().to_string(), tool: self.remote_name().to_string() })
    }

    fn mcp_server(&self) -> Option<String> {
        Some(self.server().to_string())
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        match self.call_raw(args, Some(&ctx.cancel)) {
            Ok(r) => render_result(&r, ctx),
            Err(CallError::Timeout) => {
                Err(format!("{}: no answer within {}s; the call was cancelled", self.spec.name, self.timeout.as_secs()))
            }
            Err(e) => Err(format!("{}: {e}", self.spec.name)),
        }
    }
}

/// The server's tools as Leeway tools, filtered by the server's `tools` setting.
pub fn tools_of(link: &Arc<Link>, spec: &ServerSpec) -> anyhow::Result<Vec<Arc<McpTool>>> {
    let defs = link
        .client()
        .list_tools(Duration::from_secs(spec.startup_timeout_s))
        .map_err(|e| anyhow::anyhow!("tools/list failed: {e}"))?;
    let timeout = Duration::from_secs(spec.tool_timeout_s.max(1));
    let mut out = vec![];
    let kept = valid_definitions(&spec.name, defs, spec.tools.as_deref());
    for d in &kept {
        let Some(mut t) = McpTool::new(link.clone(), &spec.name, d, timeout) else {
            continue;
        };
        t.mode = spec.mode;
        out.push(Arc::new(t));
    }
    crate::search::index::listed(&spec.name, &kept);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe_and_short() {
        assert_eq!(tool_name("files", "read_file"), "files__read_file");
        assert_ne!(tool_name("my server", "a.b/c"), tool_name("my_server", "a_b_c"));
        let long = tool_name(&"s".repeat(40), &"t".repeat(40));
        assert_eq!(long.len(), 64);
        assert_ne!(long, tool_name(&"s".repeat(40), &format!("{}u", "t".repeat(39))));
    }

    #[test]
    fn identities_with_punctuation_or_separators_do_not_alias() {
        let pairs = [
            ("files", "read.foo"),
            ("files", "read/foo"),
            ("files", "read_foo"),
            ("a.b", "write"),
            ("a_b", "write"),
            ("a__b", "c"),
            ("a", "b__c"),
            ("a_", "b"),
            ("a", "_b"),
            ("🐱", "read"),
        ];
        let names: std::collections::HashSet<_> = pairs.iter().map(|(s, t)| tool_name(s, t)).collect();
        assert_eq!(names.len(), pairs.len());
        for (s, t) in pairs {
            let n = tool_name(s, t);
            assert!(n.len() <= 64 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'));
            assert_eq!(n, tool_name(s, t));
        }
    }

    #[test]
    fn hooks_keep_the_previous_names_for_nonstandard_mcp_tools() {
        assert_eq!(legacy_hook_name("files", "read_file"), tool_name("files", "read_file"));
        assert_eq!(legacy_hook_name("my server", "a.b/c"), "my_server__a_b_c");
        assert_ne!(legacy_hook_name("my server", "a.b/c"), tool_name("my server", "a.b/c"));
        assert!(legacy_hook_name(&"server".repeat(9), &"tool".repeat(9)).contains("__"));
    }

    #[test]
    fn malformed_and_duplicate_definitions_are_isolated() {
        let defs = vec![
            json!({"name": "malformed", "inputSchema": "bad"}),
            json!({"name": "array", "inputSchema": []}),
            json!({"name": "nonobject", "inputSchema": {"type": "string"}}),
            json!({"name": "properties", "inputSchema": {"properties": []}}),
            json!({"name": "required", "inputSchema": {"required": [null]}}),
            json!({"name": "duplicate"}),
            json!({"name": "duplicate"}),
            json!({"name": "good", "inputSchema": {"description": "kept"}}),
            json!({"name": "older"}),
        ];
        let kept = valid_definitions("fake", defs, None);
        assert_eq!(kept.len(), 2);
        assert_eq!(
            kept[0],
            json!({"name": "good", "inputSchema": {"description": "kept", "type": "object", "properties": {}}})
        );
        assert_eq!(kept[1]["name"], "older");
    }
}
