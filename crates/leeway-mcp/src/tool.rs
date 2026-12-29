//! One MCP server tool, offered to the model as a Leeway tool.

use crate::client::{CallError, ServerSpec};
use crate::link::Link;
use base64::Engine;
use leeway_core::tool::{Tool, ToolContext, ToolSpec};
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

/// A rejected MCP tool catalog, distinct from a transport failure or malformed individual schema.
#[derive(Clone, Debug)]
pub struct CatalogError(pub String);

impl std::fmt::Display for CatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for CatalogError {}

/// Tool names reach model APIs that accept `[A-Za-z0-9_-]{1,64}`.
/// Use the established readable SERVER__TOOL normalization, never truncate or hash an identity.
/// Callers validate uniqueness across the complete catalog before registering any tools.
pub fn tool_name(server: &str, tool: &str) -> Result<String, CatalogError> {
    let invalid = |s: &str| s.trim().is_empty() || s.chars().any(char::is_control);
    if invalid(server) || invalid(tool) {
        return Err(CatalogError(format!("invalid MCP tool identity: server {server:?}, tool {tool:?}")));
    }
    let clean = |s: &str| -> String {
        s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
    };
    let name = format!("{}__{}", clean(server), clean(tool));
    if name.len() > 64 {
        return Err(CatalogError(format!(
            "MCP server {server:?} tool {tool:?} has a normalized name longer than 64 characters"
        )));
    }
    Ok(name)
}

/// Check original identities together, before any route is installed or exposed in a catalog.
pub fn validate_identities<'a>(
    identities: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<(), CatalogError> {
    let mut seen = std::collections::BTreeMap::new();
    for (server, tool) in identities {
        let name = tool_name(server, tool)?;
        if let Some((old_server, old_tool)) = seen.insert(name.clone(), (server, tool)) {
            return Err(CatalogError(format!(
                "duplicate MCP tool name {name:?}: server {old_server:?} tool {old_tool:?} conflicts with server {server:?} tool {tool:?}"
            )));
        }
    }
    Ok(())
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

/// Validate the selected tool identities as a batch, then isolate malformed individual input schemas.
/// A duplicate name is a catalog error, not a tool whose route can be chosen arbitrarily.
pub(crate) fn valid_definitions(
    server: &str,
    defs: Vec<Value>,
    only: Option<&[String]>,
) -> Result<Vec<Value>, CatalogError> {
    let selected: Vec<Value> = defs.into_iter().filter(|d| only.is_none_or(|o| {
        d.get("name").and_then(Value::as_str).is_some_and(|name| o.iter().any(|n| n == name))
    })).collect();
    let names: Result<Vec<_>, _> = selected.iter().map(|d| {
        d.get("name").and_then(Value::as_str).ok_or_else(|| {
            CatalogError(format!("MCP server {server:?} listed a tool without a string name"))
        })
    }).collect();
    validate_identities(names?.into_iter().map(|name| (server, name)))?;
    Ok(selected.into_iter().filter_map(|mut d| {
        match input_schema(&d) {
            Ok(schema) => {
                d["inputSchema"] = schema;
                Some(d)
            }
            Err(error) => {
                tracing::warn!(target: "mcp", server, tool = d["name"].as_str().unwrap_or(""), %error, "Invalid MCP tool schema; skipped");
                None
            }
        }
    }).collect())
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
            spec: ToolSpec { name: tool_name(server, &remote).ok()?, description, parameters },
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
    let kept = valid_definitions(&spec.name, defs, spec.tools.as_deref())?;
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
    fn names_are_readable_normalized_and_bounded() {
        assert_eq!(tool_name("files", "read_file").unwrap(), "files__read_file");
        assert_eq!(tool_name("my server", "a.b/c").unwrap(), "my_server__a_b_c");
        assert!(tool_name(&"s".repeat(40), &"t".repeat(40)).unwrap_err().to_string().contains("64"));
        assert!(tool_name("files", "").is_err());
        assert!(tool_name("files", "bad\nname").is_err());
    }

    #[test]
    fn duplicate_normalized_identities_are_errors_with_both_originals() {
        for pairs in [
            [("files", "read.foo"), ("files", "read/foo")],
            [("a.b", "write"), ("a_b", "write")],
            [("a__b", "c"), ("a", "b__c")],
            [("a_", "b"), ("a", "_b")],
            [("a", "b"), ("a", "b")],
        ] {
            let error = validate_identities(pairs).unwrap_err().to_string();
            for (server, tool) in pairs {
                assert!(error.contains(&format!("server {server:?} tool {tool:?}")), "{error}");
            }
        }
        validate_identities([("files", "read"), ("files", "write")]).unwrap();
    }

    #[test]
    fn malformed_schemas_are_isolated_but_duplicate_names_reject_the_catalog() {
        let defs = vec![
            json!({"name": "malformed", "inputSchema": "bad"}),
            json!({"name": "array", "inputSchema": []}),
            json!({"name": "nonobject", "inputSchema": {"type": "string"}}),
            json!({"name": "properties", "inputSchema": {"properties": []}}),
            json!({"name": "required", "inputSchema": {"required": [null]}}),
            json!({"name": "good", "inputSchema": {"description": "kept"}}),
            json!({"name": "older"}),
        ];
        let kept = valid_definitions("fake", defs, None).unwrap();
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0], json!({"name": "good", "inputSchema": {"description": "kept", "type": "object", "properties": {}}}));
        assert_eq!(kept[1]["name"], "older");
        assert!(valid_definitions("fake", vec![json!({"name": "same"}), json!({"name": "same"})], None).is_err());
    }
}
