//! OpenAI-compatible Chat Completions: OpenAI, OpenRouter, vLLM, Ollama, LiteLLM and most gateways.

use crate::http;
use leeway_core::item::{Item, Part};
use leeway_core::provider::{Provider, ProviderError, Request, Response, Usage};
use leeway_core::Config;
use serde_json::{json, Value};

pub const NAME: &str = "openai-chat";
pub const DEFAULT_BASE: &str = "https://api.openai.com/v1";

pub struct Chat {
    base: String,
    key_env: String,
}

impl Chat {
    pub fn new(c: &Config) -> Chat {
        Chat {
            base: http::base_url(c.api_base.as_ref(), DEFAULT_BASE),
            key_env: c.api_key_env.clone().unwrap_or_else(|| "OPENAI_API_KEY".into()),
        }
    }
}

fn user_content(content: &[Part]) -> Value {
    if let [Part::Text { text }] = content {
        return json!(text);
    }
    Value::Array(
        content
            .iter()
            .map(|p| match p {
                Part::Text { text } => json!({"type": "text", "text": text}),
                Part::Image { data: Some(d), mime, .. } => json!({"type": "image_url",
                    "image_url": {"url": crate::data_url(mime.as_deref().unwrap_or("image/png"), d)}}),
                Part::Image { path, .. } => json!({"type": "text",
                    "text": format!("[image not attached: {}]", path.as_deref().unwrap_or("no path"))}),
            })
            .collect(),
    )
}

/// The `messages` list: the system prompt, then the transcript. Assistant text and the tool calls after it become one
/// assistant message; harness notes go as user text.
pub fn to_messages(system: &str, items: &[Item]) -> Vec<Value> {
    let mut out = vec![json!({"role": "system", "content": system})];
    let mut pending: Option<(String, Vec<Value>)> = None;
    let flush = |out: &mut Vec<Value>, pending: &mut Option<(String, Vec<Value>)>| {
        if let Some((text, calls)) = pending.take() {
            let mut m = json!({"role": "assistant", "content": if text.is_empty() { Value::Null } else { json!(text) }});
            if !calls.is_empty() {
                m["tool_calls"] = Value::Array(calls);
            }
            out.push(m);
        }
    };
    for it in items {
        match it {
            Item::Assistant { text } => {
                let p = pending.get_or_insert_with(|| (String::new(), vec![]));
                if !p.1.is_empty() {
                    flush(&mut out, &mut pending);
                    pending = Some((text.clone(), vec![]));
                } else {
                    if !p.0.is_empty() {
                        p.0.push('\n');
                    }
                    p.0.push_str(text);
                }
            }
            Item::ToolCall { call_id, name, arguments } => {
                let p = pending.get_or_insert_with(|| (String::new(), vec![]));
                p.1.push(json!({"id": call_id, "type": "function", "function": {"name": name, "arguments": arguments}}));
            }
            Item::ToolResult { call_id, output } => {
                flush(&mut out, &mut pending);
                out.push(json!({"role": "tool", "tool_call_id": call_id, "content": output}));
            }
            Item::User { content } => {
                flush(&mut out, &mut pending);
                out.push(json!({"role": "user", "content": user_content(content)}));
            }
            Item::Note { text } => {
                flush(&mut out, &mut pending);
                out.push(json!({"role": "user", "content": text}));
            }
            Item::Reasoning { .. } => {}
        }
    }
    flush(&mut out, &mut pending);
    out
}

pub fn request_body(req: &Request<'_>) -> Value {
    let c = req.config;
    let tools: Vec<Value> = req
        .tools
        .iter()
        .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.parameters}}))
        .collect();
    let mut body = json!({"model": c.model, "messages": to_messages(req.system, req.items), "tools": tools});
    if let Some(m) = c.max_output_tokens {
        body["max_tokens"] = json!(m);
    }
    crate::merge_extra(&mut body, c.request_extra.as_ref());
    body
}

pub fn parse_response(v: &Value) -> Result<Response, ProviderError> {
    let choice = v.get("choices").and_then(|c| c.get(0)).ok_or_else(|| {
        ProviderError::Other(format!("the response has no choices: {}", v.to_string().chars().take(500).collect::<String>()))
    })?;
    let msg = &choice["message"];
    let mut items = vec![];
    if let Some(text) = msg.get("content").and_then(Value::as_str).filter(|t| !t.is_empty()) {
        items.push(Item::Assistant { text: text.into() });
    }
    for (i, call) in msg.get("tool_calls").and_then(Value::as_array).into_iter().flatten().enumerate() {
        let id = call.get("id").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("call_{i}"));
        let f = &call["function"];
        let args = match &f["arguments"] {
            Value::String(s) => s.clone(),
            Value::Null => "{}".into(),
            other => other.to_string(),
        };
        items.push(Item::ToolCall { call_id: id, name: f["name"].as_str().unwrap_or_default().into(), arguments: args });
    }
    let u = &v["usage"];
    let n = |x: &Value| x.as_u64().unwrap_or(0);
    let usage = Usage {
        input_tokens: n(&u["prompt_tokens"]),
        cached_tokens: n(&u["prompt_tokens_details"]["cached_tokens"]),
        cache_write_tokens: 0,
        output_tokens: n(&u["completion_tokens"]),
    };
    let incomplete = (choice.get("finish_reason").and_then(Value::as_str) == Some("length"))
        .then(|| "the output token limit was reached".to_string());
    Ok(Response { items, usage, incomplete })
}

impl Provider for Chat {
    fn name(&self) -> &str {
        NAME
    }

    fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError> {
        let mut headers = vec![];
        if let Some(k) = http::api_key(&self.key_env) {
            headers.push(("Authorization", format!("Bearer {k}")));
        }
        let url = format!("{}/chat/completions", self.base);
        let v = http::post_json(&url, &headers, &request_body(req), req.config.request_timeout_s)?;
        parse_response(&v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_calls_and_parses() {
        let items = vec![
            Item::user_text("go"),
            Item::Assistant { text: "Looking.".into() },
            Item::ToolCall { call_id: "a".into(), name: "bash".into(), arguments: "{}".into() },
            Item::ToolCall { call_id: "b".into(), name: "bash".into(), arguments: "{}".into() },
            Item::ToolResult { call_id: "a".into(), output: "1".into() },
            Item::ToolResult { call_id: "b".into(), output: "2".into() },
            Item::note("[harness] turn 1"),
        ];
        let m = to_messages("sys", &items);
        assert_eq!(m.len(), 6);
        assert_eq!(m[1]["content"], "go");
        assert_eq!(m[2]["content"], "Looking.");
        assert_eq!(m[2]["tool_calls"].as_array().unwrap().len(), 2);
        assert_eq!(m[3]["role"], "tool");
        assert_eq!(m[5]["role"], "user");

        let r = parse_response(&json!({
            "choices": [{"message": {"role": "assistant", "content": null,
                "tool_calls": [{"id": "x", "type": "function", "function": {"name": "bash", "arguments": "{\"command\":\"ls\"}"}}]},
                "finish_reason": "tool_calls"}],
            "usage": {"prompt_tokens": 50, "completion_tokens": 5, "prompt_tokens_details": {"cached_tokens": 10}}
        }))
        .unwrap();
        assert_eq!(r.items.len(), 1);
        assert_eq!(r.usage.cached_tokens, 10);
        assert!(r.incomplete.is_none());
    }
}
