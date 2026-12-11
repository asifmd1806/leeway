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
pub fn tool_name(server: &str, tool: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    let full = format!("{}__{}", clean(server), clean(tool));
    if full.len() <= 64 {
        return full;
    }
    // Keep it unique when cut: the head plus a short hash of the whole name.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in full.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    format!("{}_{:08x}", &full[..55], h as u32)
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
    pub fn new(
        link: Arc<Link>,
        server: &str,
        def: &Value,
        timeout: Duration,
    ) -> Option<McpTool> {
        let remote = def.get("name").and_then(Value::as_str)?.to_string();
        let mut description = def
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let title = def
            .get("title")
            .or_else(|| def.pointer("/annotations/title"))
            .and_then(Value::as_str);
        if description.is_empty() {
            description = title.unwrap_or(&remote).to_string();
        }
        description.push_str(&format!(
            "\n\n(Tool `{remote}` from the MCP server `{server}`.)"
        ));
        let mut parameters = def
            .get("inputSchema")
            .cloned()
            .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
        if parameters.get("type").is_none() {
            parameters["type"] = json!("object");
        }
        if parameters.get("properties").is_none() {
            parameters["properties"] = json!({});
        }
        Some(McpTool {
            spec: ToolSpec {
                name: tool_name(server, &remote),
                description,
                parameters,
            },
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
        let stem = ctx
            .output_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("mcp")
            .to_string();
        let path = ctx.output_path.with_file_name(format!("{stem}-{n}.{ext}"));
        match base64::engine::general_purpose::STANDARD.decode(data.trim()) {
            Ok(bytes) => match std::fs::write(&path, bytes) {
                Ok(()) => path.display().to_string(),
                Err(e) => format!("(could not save: {e})"),
            },
            Err(e) => format!("(unreadable base64: {e})"),
        }
    };
    let ext_of = |mime: &str| {
        mime.rsplit('/')
            .next()
            .unwrap_or("bin")
            .split(['+', ';'])
            .next()
            .unwrap_or("bin")
            .to_string()
    };
    for c in result
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let mime = c
            .get("mimeType")
            .and_then(Value::as_str)
            .unwrap_or("application/octet-stream");
        match c.get("type").and_then(Value::as_str).unwrap_or("") {
            "text" => parts.push(
                c.get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            ),
            "image" | "audio" => {
                let kind = c["type"].as_str().unwrap_or("file");
                let p = save(
                    c.get("data").and_then(Value::as_str).unwrap_or(""),
                    &ext_of(mime),
                );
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
        Err(if text.trim().is_empty() {
            "the tool reported an error".into()
        } else {
            text
        })
    } else {
        Ok(text)
    }
}

impl Tool for McpTool {
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    fn mcp_server(&self) -> Option<String> {
        Some(self.server().to_string())
    }

    fn call(&self, args: &Value, ctx: &ToolContext<'_>) -> Result<String, String> {
        match self.call_raw(args, Some(&ctx.cancel)) {
            Ok(r) => render_result(&r, ctx),
            Err(CallError::Timeout) => Err(format!(
                "{}: no answer within {}s; the call was cancelled",
                self.spec.name,
                self.timeout.as_secs()
            )),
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
    let mut kept = vec![];
    for d in &defs {
        let Some(mut t) = McpTool::new(link.clone(), &spec.name, d, timeout) else {
            continue;
        };
        t.mode = spec.mode;
        if let Some(only) = &spec.tools {
            if !only.iter().any(|n| n == t.remote_name()) {
                continue;
            }
        }
        kept.push(d.clone());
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
        assert_eq!(tool_name("my server", "a.b/c"), "my_server__a_b_c");
        let long = tool_name(&"s".repeat(40), &"t".repeat(40));
        assert_eq!(long.len(), 64);
        assert_ne!(
            long,
            tool_name(&"s".repeat(40), &format!("{}u", "t".repeat(39)))
        );
    }
}
