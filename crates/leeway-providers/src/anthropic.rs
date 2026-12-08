//! Anthropic Messages API.

use crate::http;
use leeway_core::item::{Item, Part};
use leeway_core::provider::{Provider, ProviderError, Request, Response, Usage};
use leeway_core::Config;
use serde_json::{json, Value};

pub const NAME: &str = "anthropic";
pub const DEFAULT_BASE: &str = "https://api.anthropic.com/v1";
pub const DEFAULT_MAX_TOKENS: u64 = 32_000;

pub struct Anthropic {
    base: String,
    key_env: String,
}

impl Anthropic {
    pub fn new(c: &Config) -> Anthropic {
        Anthropic {
            base: http::base_url(c.api_base.as_ref(), DEFAULT_BASE),
            key_env: c.api_key_env.clone().unwrap_or_else(|| "ANTHROPIC_API_KEY".into()),
        }
    }
}

/// The `messages` list. Consecutive items of one role are merged into one message, as the API requires; tool
/// results and harness notes are user content.
pub fn to_messages(items: &[Item]) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    let mut push = |role: &str, blocks: Vec<Value>| {
        if blocks.is_empty() {
            return;
        }
        if let Some(last) = out.last_mut() {
            if last["role"] == role {
                last["content"].as_array_mut().expect("content list").extend(blocks);
                return;
            }
        }
        out.push(json!({"role": role, "content": blocks}));
    };
    for it in items {
        match it {
            Item::User { content } => push(
                "user",
                content
                    .iter()
                    .map(|p| match p {
                        Part::Text { text } => json!({"type": "text", "text": text}),
                        Part::Image { data: Some(d), mime, .. } => json!({"type": "image", "source":
                            {"type": "base64", "media_type": mime.as_deref().unwrap_or("image/png"), "data": d}}),
                        Part::Image { path, .. } => json!({"type": "text",
                            "text": format!("[image not attached: {}]", path.as_deref().unwrap_or("no path"))}),
                    })
                    .filter(|b| b["type"] != "text" || b["text"].as_str().is_some_and(|t| !t.is_empty()))
                    .collect(),
            ),
            Item::Assistant { text } if !text.is_empty() => push("assistant", vec![json!({"type": "text", "text": text})]),
            Item::Assistant { .. } => {}
            Item::ToolCall { call_id, name, arguments } => {
                let input: Value = serde_json::from_str(arguments).unwrap_or_else(|_| json!({}));
                push("assistant", vec![json!({"type": "tool_use", "id": call_id, "name": name, "input": input})]);
            }
            Item::ToolResult { call_id, output } => {
                push("user", vec![json!({"type": "tool_result", "tool_use_id": call_id, "content": output})])
            }
            Item::Note { text } => push("user", vec![json!({"type": "text", "text": text})]),
            Item::Reasoning { provider, data } if provider == NAME => push("assistant", vec![data.clone()]),
            Item::Reasoning { .. } => {}
        }
    }
    // Tool results must open the user message that answers a tool call.
    for m in out.iter_mut().filter(|m| m["role"] == "user") {
        if let Some(blocks) = m["content"].as_array_mut() {
            blocks.sort_by_key(|b| if b["type"] == "tool_result" { 0 } else { 1 });
        }
    }
    out
}

pub fn request_body(req: &Request<'_>) -> Value {
    let c = req.config;
    let mut messages = to_messages(req.items);
    // Cache the conversation so far: the next call re-reads it at the cached rate.
    if let Some(last) = messages.last_mut().and_then(|m| m["content"].as_array_mut()).and_then(|b| b.last_mut()) {
        if last["type"] != "thinking" && last["type"] != "redacted_thinking" {
            last["cache_control"] = json!({"type": "ephemeral"});
        }
    }
    let tools: Vec<Value> = req
        .tools
        .iter()
        .map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.parameters}))
        .collect();
    let mut body = json!({
        "model": c.model,
        "max_tokens": c.max_output_tokens.unwrap_or(DEFAULT_MAX_TOKENS),
        "system": [{"type": "text", "text": req.system, "cache_control": {"type": "ephemeral"}}],
        "messages": messages,
        "tools": tools,
    });
    crate::merge_extra(&mut body, c.request_extra.as_ref());
    body
}

pub fn parse_response(v: &Value) -> Result<Response, ProviderError> {
    let content = v.get("content").and_then(Value::as_array).ok_or_else(|| {
        ProviderError::Other(format!("the response has no content: {}", v.to_string().chars().take(500).collect::<String>()))
    })?;
    let mut items = vec![];
    for b in content {
        match b.get("type").and_then(Value::as_str) {
            Some("text") => {
                let t = b["text"].as_str().unwrap_or_default();
                if !t.is_empty() {
                    items.push(Item::Assistant { text: t.into() });
                }
            }
            Some("tool_use") => items.push(Item::ToolCall {
                call_id: b["id"].as_str().unwrap_or_default().into(),
                name: b["name"].as_str().unwrap_or_default().into(),
                arguments: b.get("input").map(Value::to_string).unwrap_or_else(|| "{}".into()),
            }),
            Some("thinking") | Some("redacted_thinking") => {
                items.push(Item::Reasoning { provider: NAME.into(), data: b.clone() })
            }
            _ => {}
        }
    }
    let u = &v["usage"];
    let n = |x: &Value| x.as_u64().unwrap_or(0);
    let (fresh, read, write) = (n(&u["input_tokens"]), n(&u["cache_read_input_tokens"]), n(&u["cache_creation_input_tokens"]));
    let usage = Usage {
        input_tokens: fresh + read + write,
        cached_tokens: read,
        cache_write_tokens: write,
        output_tokens: n(&u["output_tokens"]),
    };
    let incomplete = (v.get("stop_reason").and_then(Value::as_str) == Some("max_tokens"))
        .then(|| "the output token limit was reached".to_string());
    Ok(Response { items, usage, incomplete })
}

impl Provider for Anthropic {
    fn name(&self) -> &str {
        NAME
    }

    fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError> {
        let key = http::api_key(&self.key_env)
            .ok_or_else(|| ProviderError::Other(format!("no API key: set {}", self.key_env)))?;
        let headers = vec![("x-api-key", key), ("anthropic-version", "2023-06-01".to_string())];
        let v = http::post_json(&format!("{}/messages", self.base), &headers, &request_body(req), req.config.request_timeout_s)?;
        parse_response(&v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_roles_and_parses() {
        let items = vec![
            Item::user_text("go"),
            Item::Reasoning { provider: NAME.into(), data: json!({"type": "thinking", "thinking": "t", "signature": "s"}) },
            Item::Assistant { text: "Running.".into() },
            Item::ToolCall { call_id: "a".into(), name: "bash".into(), arguments: "{\"command\":\"ls\"}".into() },
            Item::note("[harness] status"),
            Item::ToolResult { call_id: "a".into(), output: "x".into() },
        ];
        let m = to_messages(&items);
        assert_eq!(m.len(), 3);
        assert_eq!(m[1]["content"].as_array().unwrap().len(), 3);
        assert_eq!(m[1]["content"][2]["input"]["command"], "ls");
        assert_eq!(m[2]["content"][0]["type"], "tool_result", "tool results come first");

        let cfg = Config::default();
        let req = Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "s" };
        let b = request_body(&req);
        assert_eq!(b["max_tokens"], 32000);
        assert!(b["messages"][2]["content"][1]["cache_control"].is_object());

        let r = parse_response(&json!({
            "content": [{"type": "thinking", "thinking": "..", "signature": "sig"},
                        {"type": "text", "text": "ok"},
                        {"type": "tool_use", "id": "t1", "name": "bash", "input": {"command": "pwd"}}],
            "stop_reason": "tool_use",
            "usage": {"input_tokens": 10, "cache_read_input_tokens": 80, "cache_creation_input_tokens": 5, "output_tokens": 3}
        }))
        .unwrap();
        assert_eq!(r.items.len(), 3);
        assert_eq!(r.usage, Usage { input_tokens: 95, cached_tokens: 80, cache_write_tokens: 5, output_tokens: 3 });
        assert!(matches!(&r.items[2], Item::ToolCall { arguments, .. } if arguments.contains("pwd")));
    }
}
