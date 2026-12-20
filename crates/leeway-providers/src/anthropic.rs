//! Anthropic Messages API.

use crate::http;
use crate::sse::{self, Flow};
use leeway_core::item::{Item, Part};
use leeway_core::provider::{Delta, Provider, ProviderError, Request, Response, StreamSink, Usage};
use leeway_core::Config;
use serde_json::{json, Value};

pub const NAME: &str = "anthropic";
pub const DEFAULT_BASE: &str = "https://api.anthropic.com/v1";
pub const DEFAULT_MAX_TOKENS: u64 = 32_000;

pub struct Anthropic {
    base: String,
    auth: crate::helper::Auth,
}

impl Anthropic {
    pub fn new(c: &Config) -> Anthropic {
        Anthropic {
            base: http::base_url(c.api_base.as_ref(), DEFAULT_BASE),
            auth: crate::helper::Auth::new(c, c.api_key_env.clone().unwrap_or_else(|| "ANTHROPIC_API_KEY".into())),
        }
    }

    /// The key, the API version and the person's own headers. A gateway that signs in through its own headers needs
    /// no key.
    fn headers(&self) -> Result<Vec<(String, String)>, ProviderError> {
        let extra = self.auth.headers()?;
        let mut out = vec![];
        match self.auth.key()? {
            Some(k) => out.push(("x-api-key".to_string(), k)),
            None if extra.is_empty() => {
                return Err(ProviderError::Other(format!("no API key: set {}", self.auth.key_env)))
            }
            None => {}
        }
        out.push(("anthropic-version".to_string(), "2023-06-01".to_string()));
        for (k, v) in extra {
            out.retain(|(h, _)| !h.eq_ignore_ascii_case(&k));
            out.push((k, v));
        }
        Ok(out)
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
            Item::Assistant { text } if !text.is_empty() => {
                push("assistant", vec![json!({"type": "text", "text": text})])
            }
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

/// The message that ended the previous call: the user message just before the newest assistant message. A cache
/// mark there finds what the previous call wrote to the cache even when a turn adds more blocks than the cache looks
/// back over (20), as a batch of tool results can.
pub fn previous_call_end(messages: &[Value]) -> Option<usize> {
    let a = messages.iter().rposition(|m| m["role"] == "assistant")?;
    a.checked_sub(1).filter(|&u| messages[u]["role"] == "user")
}

pub fn request_body(req: &Request<'_>) -> Value {
    let c = req.config;
    let mut messages = to_messages(req.items);
    // Cache the conversation so far: the next call re-reads it at the cached rate. The system prompt (which, with the
    // tools before it, starts every call) and the end of the previous call are marked too, so a hit doesn't depend on
    // how much the newest turn added. That's 3 of the 4 marks a call may carry.
    let mut ends: Vec<usize> = previous_call_end(&messages).into_iter().collect();
    ends.extend(messages.len().checked_sub(1));
    for i in ends {
        if let Some(last) = messages[i]["content"].as_array_mut().and_then(|b| b.last_mut()) {
            if last["type"] != "thinking" && last["type"] != "redacted_thinking" {
                last["cache_control"] = json!({"type": "ephemeral"});
            }
        }
    }
    let tools: Vec<Value> = req
        .tools
        .iter()
        .map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.parameters}))
        .collect();
    let mut max_tokens = c.max_output_tokens.unwrap_or(DEFAULT_MAX_TOKENS);
    let thinking = c.reasoning_effort.as_deref().and_then(|e| thinking_fields(&c.model, e, &mut max_tokens));
    let mut body = json!({
        "model": c.model,
        "max_tokens": max_tokens,
        "system": [{"type": "text", "text": req.system, "cache_control": {"type": "ephemeral"}}],
        "messages": messages,
        "tools": tools,
    });
    if let (Some(Value::Object(fields)), Some(o)) = (thinking, body.as_object_mut()) {
        o.extend(fields);
    }
    crate::merge_extra(&mut body, c.request_extra.as_ref());
    body
}

/// Thinking budgets for the Claude models that take one, by effort level.
fn thinking_budget(effort: &str) -> u64 {
    match effort {
        "none" | "minimal" | "low" => 4_096,
        "medium" => 12_000,
        _ => 24_000,
    }
}

/// The request fields that set how hard a Claude model thinks: adaptive thinking and `output_config.effort` on 4.6
/// and later, a thinking budget (kept under `max_tokens`) on the models before. Bedrock and Vertex take the same
/// fields. None when the level turns thinking off or `max_tokens` leaves no room for a budget.
pub fn thinking_fields(model: &str, effort: &str, max_tokens: &mut u64) -> Option<Value> {
    if effort == "none" {
        return None;
    }
    if leeway_core::catalog::claude_budget_thinking(model) {
        if *max_tokens < 2_048 {
            return None;
        }
        let budget = thinking_budget(effort).min(*max_tokens - 1_024).max(1_024);
        return Some(json!({"thinking": {"type": "enabled", "budget_tokens": budget}}));
    }
    Some(json!({"thinking": {"type": "adaptive"}, "output_config": {"effort": effort}}))
}

pub fn parse_response(v: &Value) -> Result<Response, ProviderError> {
    let content = v.get("content").and_then(Value::as_array).ok_or_else(|| {
        ProviderError::Other(format!(
            "the response has no content: {}",
            v.to_string().chars().take(500).collect::<String>()
        ))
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
    let (fresh, read, write) =
        (n(&u["input_tokens"]), n(&u["cache_read_input_tokens"]), n(&u["cache_creation_input_tokens"]));
    let usage = Usage {
        input_tokens: fresh + read + write,
        cached_tokens: read,
        cache_write_tokens: write,
        output_tokens: n(&u["output_tokens"]),
        cost_usd: None,
    };
    let incomplete = (v.get("stop_reason").and_then(Value::as_str) == Some("max_tokens"))
        .then(|| "the output token limit was reached".to_string());
    Ok(Response { items, usage, incomplete })
}

/// Gathers a Messages event stream into the shape of a whole message.
#[derive(Default)]
pub struct MessageAccumulator {
    blocks: Vec<Value>,
    partial_json: Vec<String>,
    usage: Value,
    stop_reason: Option<String>,
    pub stopped: bool,
}

impl MessageAccumulator {
    /// Take one event's data, reporting text. Errors come from `error` events.
    pub fn add(&mut self, v: &Value, sink: &mut StreamSink<'_>) -> Result<(), ProviderError> {
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "message_start" => {
                self.usage = v["message"]["usage"].clone();
            }
            "content_block_start" => {
                let i = v["index"].as_u64().unwrap_or(self.blocks.len() as u64) as usize;
                while self.blocks.len() <= i {
                    self.blocks.push(Value::Null);
                    self.partial_json.push(String::new());
                }
                self.blocks[i] = v["content_block"].clone();
                if let Some(t) = self.blocks[i].get("text").and_then(Value::as_str).filter(|t| !t.is_empty()) {
                    sink.emit(Delta::Text(t.into()));
                }
            }
            "content_block_delta" => {
                let i = v["index"].as_u64().unwrap_or(0) as usize;
                let Some(b) = self.blocks.get_mut(i) else { return Ok(()) };
                let d = &v["delta"];
                match d.get("type").and_then(Value::as_str).unwrap_or("") {
                    "text_delta" => {
                        let t = d["text"].as_str().unwrap_or_default();
                        let cur = b["text"].as_str().unwrap_or_default().to_string();
                        b["text"] = json!(cur + t);
                        sink.emit(Delta::Text(t.into()));
                    }
                    "thinking_delta" => {
                        let t = d["thinking"].as_str().unwrap_or_default();
                        let cur = b["thinking"].as_str().unwrap_or_default().to_string();
                        b["thinking"] = json!(cur + t);
                        sink.emit(Delta::Reasoning(t.into()));
                    }
                    "signature_delta" => {
                        let cur = b["signature"].as_str().unwrap_or_default().to_string();
                        b["signature"] = json!(cur + d["signature"].as_str().unwrap_or_default());
                    }
                    "input_json_delta" => self.partial_json[i].push_str(d["partial_json"].as_str().unwrap_or_default()),
                    _ => {}
                }
            }
            "content_block_stop" => {
                let i = v["index"].as_u64().unwrap_or(0) as usize;
                if let (Some(b), Some(p)) = (self.blocks.get_mut(i), self.partial_json.get(i)) {
                    if b["type"] == "tool_use" && !p.trim().is_empty() {
                        b["input"] = serde_json::from_str(p).unwrap_or_else(|_| json!({}));
                    }
                }
            }
            "message_delta" => {
                if let Some(r) = v["delta"].get("stop_reason").and_then(Value::as_str) {
                    self.stop_reason = Some(r.to_string());
                }
                if let Some(u) = v.get("usage").and_then(Value::as_object) {
                    if !self.usage.is_object() {
                        self.usage = json!({});
                    }
                    for (k, val) in u {
                        if !val.is_null() {
                            self.usage[k] = val.clone();
                        }
                    }
                }
            }
            "message_stop" => self.stopped = true,
            "error" => {
                let e = &v["error"];
                return Err(sse::stream_error(
                    e.get("type").and_then(Value::as_str).unwrap_or("api_error"),
                    e.get("message").and_then(Value::as_str).unwrap_or("stream error"),
                ));
            }
            _ => {}
        }
        Ok(())
    }

    /// The whole message, as the non-streaming API would have sent it.
    pub fn finish(self) -> Value {
        let content: Vec<Value> = self.blocks.into_iter().filter(|b| !b.is_null()).collect();
        json!({"content": content, "stop_reason": self.stop_reason, "usage": self.usage})
    }
}

/// Read a Messages stream into the final response.
pub fn read_stream(
    url: &str,
    headers: &[(&str, String)],
    body: &Value,
    timeout_s: u64,
    sink: &mut StreamSink<'_>,
) -> Result<Response, ProviderError> {
    let mut acc = MessageAccumulator::default();
    sse::post_stream(url, headers, body, timeout_s, sink, |ev, sink| {
        if ev.data.trim().is_empty() {
            return Ok(Flow::Continue);
        }
        acc.add(&sse::json(ev)?, sink)?;
        Ok(if acc.stopped { Flow::Done } else { Flow::Continue })
    })?;
    if !acc.stopped {
        return Err(ProviderError::Network("the stream ended before the message was complete".into()));
    }
    parse_response(&acc.finish())
}

impl Provider for Anthropic {
    fn name(&self) -> &str {
        NAME
    }

    fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError> {
        let owned = self.headers()?;
        let headers: Vec<(&str, String)> = owned.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        let v = http::post_json(
            &format!("{}/messages", self.base),
            &headers,
            &request_body(req),
            req.config.request_timeout_s,
        )?;
        parse_response(&v)
    }

    fn stream(&self, req: &Request<'_>, sink: &mut StreamSink<'_>) -> Result<Response, ProviderError> {
        let owned = self.headers()?;
        let headers: Vec<(&str, String)> = owned.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        let mut body = request_body(req);
        body["stream"] = json!(true);
        read_stream(&format!("{}/messages", self.base), &headers, &body, req.config.request_timeout_s, sink)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_roles_and_parses() {
        let items = vec![
            Item::user_text("go"),
            Item::Reasoning {
                provider: NAME.into(),
                data: json!({"type": "thinking", "thinking": "t", "signature": "s"}),
            },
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
        assert!(b["messages"][0]["content"][0]["cache_control"].is_object(), "the end of the previous call");
        assert!(b["messages"][1]["content"].as_array().unwrap().iter().all(|x| x.get("cache_control").is_none()));
        assert!(b["system"][0]["cache_control"].is_object());

        let r = parse_response(&json!({
            "content": [{"type": "thinking", "thinking": "..", "signature": "sig"},
                        {"type": "text", "text": "ok"},
                        {"type": "tool_use", "id": "t1", "name": "bash", "input": {"command": "pwd"}}],
            "stop_reason": "tool_use",
            "usage": {"input_tokens": 10, "cache_read_input_tokens": 80, "cache_creation_input_tokens": 5, "output_tokens": 3}
        }))
        .unwrap();
        assert_eq!(r.items.len(), 3);
        assert_eq!(
            r.usage,
            Usage { input_tokens: 95, cached_tokens: 80, cache_write_tokens: 5, output_tokens: 3, cost_usd: None }
        );
        assert!(matches!(&r.items[2], Item::ToolCall { arguments, .. } if arguments.contains("pwd")));
    }

    #[test]
    fn thinking_follows_the_model() {
        let mut max = 32_000;
        assert_eq!(
            thinking_fields("claude-opus-5-5", "xhigh", &mut max),
            Some(json!({"thinking": {"type": "adaptive"}, "output_config": {"effort": "xhigh"}}))
        );
        assert_eq!(
            thinking_fields("claude-haiku-4-5", "medium", &mut max),
            Some(json!({"thinking": {"type": "enabled", "budget_tokens": 12000}}))
        );
        // The budget stays below max_tokens, and a tiny max_tokens leaves thinking off.
        let mut small = 4_096;
        assert_eq!(
            thinking_fields("claude-sonnet-4-5", "high", &mut small).unwrap()["thinking"]["budget_tokens"],
            3072
        );
        let mut tiny = 1_500;
        assert_eq!(thinking_fields("claude-sonnet-4-5", "high", &mut tiny), None);
        assert_eq!(thinking_fields("claude-opus-5-5", "none", &mut max), None);

        let cfg =
            Config { model: "claude-opus-5-5".into(), reasoning_effort: Some("high".into()), ..Config::default() };
        let items = vec![Item::user_text("go")];
        let b = request_body(&Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "s" });
        assert_eq!(b["thinking"]["type"], "adaptive");
        assert_eq!(b["output_config"]["effort"], "high");
        let cfg = Config { model: "claude-opus-5-5".into(), ..Config::default() };
        let b = request_body(&Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "s" });
        assert!(b.get("thinking").is_none() && b.get("output_config").is_none(), "no effort picked sends nothing");
    }
}
