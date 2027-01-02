//! OpenAI Responses API.

use crate::http;
use crate::sse::{self, Flow};
use leeway_core::item::{Item, Part};
use leeway_core::provider::{Delta, Provider, ProviderError, Request, Response, StreamSink, Usage};
use leeway_core::Config;
use serde_json::{json, Value};

pub const NAME: &str = "openai-responses";
pub const DEFAULT_BASE: &str = "https://api.openai.com/v1";

pub struct Responses {
    base: String,
    auth: crate::helper::Auth,
}

impl Responses {
    pub fn new(c: &Config) -> Responses {
        Responses {
            base: http::base_url(c.api_base.as_ref(), DEFAULT_BASE),
            auth: crate::helper::Auth::new(c, c.api_key_env.clone().unwrap_or_else(|| "OPENAI_API_KEY".into())),
        }
    }

    /// Resolve headers in the same order for both transports. The configured or
    /// command-provided extra headers retain case-insensitive precedence over
    /// the default session ID and optional bearer key.
    fn with_headers<T>(
        &self,
        session_id: &str,
        send: impl FnOnce(&[(&str, String)]) -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        let extra = self.auth.headers()?;
        let mut headers = vec![("session_id", session_id.to_string())];
        if let Some(k) = self.auth.key()? {
            headers.push(("Authorization", format!("Bearer {k}")));
        }
        send(&http::with_extra(headers, &extra))
    }
}

fn input_parts(content: &[Part]) -> Vec<Value> {
    content
        .iter()
        .map(|p| match p {
            Part::Text { text } => json!({"type": "input_text", "text": text}),
            Part::Image { data: Some(d), mime, .. } => json!({"type": "input_image", "detail": "auto",
                "image_url": crate::data_url(mime.as_deref().unwrap_or("image/png"), d)}),
            Part::Image { path, .. } => json!({"type": "input_text",
                "text": format!("[image not attached: {}]", path.as_deref().unwrap_or("no path"))}),
        })
        .collect()
}

/// The `input` list for the transcript.
pub fn to_input(items: &[Item]) -> Vec<Value> {
    items
        .iter()
        .filter_map(|it| match it {
            Item::User { content } => Some(json!({"type": "message", "role": "user", "content": input_parts(content)})),
            Item::Assistant { text } => Some(json!({"type": "message", "role": "assistant",
                "content": [{"type": "output_text", "text": text}]})),
            Item::ToolCall { call_id, name, arguments } => Some(json!({"type": "function_call", "call_id": call_id,
                "name": name, "arguments": arguments})),
            Item::ToolResult { call_id, output, .. } => {
                Some(json!({"type": "function_call_output", "call_id": call_id,
                "output": output}))
            }
            Item::Note { text } => Some(json!({"type": "message", "role": "developer",
                "content": [{"type": "input_text", "text": text}]})),
            Item::Reasoning { provider, data } if provider == NAME && data.get("encrypted_content").is_some() => {
                Some(data.clone())
            }
            Item::Reasoning { .. } => None,
        })
        .collect()
}

pub fn request_body(req: &Request<'_>) -> Value {
    let c = req.config;
    let tools: Vec<Value> = req
        .tools
        .iter()
        .map(|t| json!({"type": "function", "name": t.name, "description": t.description, "parameters": t.parameters}))
        .collect();
    let mut body = json!({
        "model": c.model,
        "instructions": req.system,
        "input": to_input(req.items),
        "tools": tools,
        "parallel_tool_calls": true,
        "store": false,
        "include": ["reasoning.encrypted_content"],
        "prompt_cache_key": req.session_id,
    });
    if let Some(e) = &c.reasoning_effort {
        body["reasoning"] = json!({"effort": e});
    }
    if let Some(m) = c.max_output_tokens {
        body["max_output_tokens"] = json!(m);
    }
    crate::merge_extra(&mut body, c.request_extra.as_ref());
    body
}

pub fn parse_response(v: &Value) -> Result<Response, ProviderError> {
    let output = v.get("output").and_then(Value::as_array).ok_or_else(|| {
        ProviderError::Other(format!(
            "the response has no output: {}",
            v.to_string().chars().take(500).collect::<String>()
        ))
    })?;
    let mut items = vec![];
    for it in output {
        match it.get("type").and_then(Value::as_str) {
            Some("reasoning") => {
                let mut data = it.clone();
                if let Some(o) = data.as_object_mut() {
                    o.remove("id"); // with store=false nothing refers to it, and pooled upstreams reject foreign ids
                }
                items.push(Item::Reasoning { provider: NAME.into(), data });
            }
            Some("message") => {
                let text: String = it
                    .get("content")
                    .and_then(Value::as_array)
                    .map(|parts| {
                        parts.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("")
                    })
                    .unwrap_or_default();
                if !text.is_empty() {
                    items.push(Item::Assistant { text });
                }
            }
            Some("function_call") => items.push(Item::ToolCall {
                call_id: it.get("call_id").and_then(Value::as_str).unwrap_or_default().into(),
                name: it.get("name").and_then(Value::as_str).unwrap_or_default().into(),
                arguments: it.get("arguments").and_then(Value::as_str).unwrap_or("{}").into(),
            }),
            _ => {}
        }
    }
    let u = v.get("usage").cloned().unwrap_or(Value::Null);
    let n = |x: &Value| x.as_u64().unwrap_or(0);
    let usage = Usage {
        input_tokens: n(&u["input_tokens"]),
        cached_tokens: n(&u["input_tokens_details"]["cached_tokens"]),
        cache_write_tokens: n(&u["input_tokens_details"]["cache_write_tokens"]),
        output_tokens: n(&u["output_tokens"]),
        cost_usd: crate::chat::reported_cost(&u),
    };
    let incomplete = (v.get("status").and_then(Value::as_str) == Some("incomplete"))
        .then(|| v.get("incomplete_details").map(|d| d.to_string()).unwrap_or_else(|| "incomplete".into()));
    Ok(Response { items, usage, incomplete })
}

/// Read a Responses event stream into the final response, reporting text as it arrives.
pub fn read_stream(
    url: &str,
    headers: &[(&str, String)],
    body: &Value,
    timeout_s: u64,
    sink: &mut StreamSink<'_>,
) -> Result<Response, ProviderError> {
    let mut done: Option<Response> = None;
    let finished = sse::post_stream(url, headers, body, timeout_s, sink, |ev, sink| {
        if ev.data.trim() == "[DONE]" {
            return Ok(Flow::Done);
        }
        let v = sse::json(ev)?;
        let kind = v.get("type").and_then(Value::as_str).unwrap_or(ev.event.as_str());
        match kind {
            "response.output_text.delta" => {
                if let Some(d) = v.get("delta").and_then(Value::as_str) {
                    sink.emit(Delta::Text(d.into()));
                }
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                if let Some(d) = v.get("delta").and_then(Value::as_str) {
                    sink.emit(Delta::Reasoning(d.into()));
                }
            }
            "response.reasoning_summary_part.done" => sink.emit(Delta::Reasoning("\n".into())),
            "response.completed" | "response.incomplete" | "response.done" => {
                done = Some(parse_response(&v["response"])?);
                return Ok(Flow::Done);
            }
            "response.failed" => {
                let e = &v["response"]["error"];
                return Err(sse::stream_error(
                    e.get("code").and_then(Value::as_str).unwrap_or("server_error"),
                    e.get("message").and_then(Value::as_str).unwrap_or("the response failed"),
                ));
            }
            "error" => {
                let e = if v.get("error").is_some() { &v["error"] } else { &v };
                return Err(sse::stream_error(
                    e.get("code").or_else(|| e.get("type")).and_then(Value::as_str).unwrap_or("server_error"),
                    e.get("message").and_then(Value::as_str).unwrap_or("stream error"),
                ));
            }
            _ => {}
        }
        Ok(Flow::Continue)
    })?;
    match done {
        Some(r) => Ok(r),
        None if !finished => Err(ProviderError::Network("the stream ended before the response was complete".into())),
        None => Err(ProviderError::Network("the stream ended without a response".into())),
    }
}

impl Provider for Responses {
    fn name(&self) -> &str {
        NAME
    }

    fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError> {
        self.with_headers(req.session_id, |headers| {
            let v = http::post_json(
                &format!("{}/responses", self.base),
                headers,
                &request_body(req),
                req.config.request_timeout_s,
            )?;
            parse_response(&v)
        })
    }

    fn stream(&self, req: &Request<'_>, sink: &mut StreamSink<'_>) -> Result<Response, ProviderError> {
        self.with_headers(req.session_id, |headers| {
            let mut body = request_body(req);
            body["stream"] = json!(true);
            read_stream(&format!("{}/responses", self.base), headers, &body, req.config.request_timeout_s, sink)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leeway_core::tool::ToolSpec;

    #[test]
    fn bearer_key_is_optional_for_a_header_authenticated_gateway() {
        let key = "LEEWAY_TEST_RESPONSES_NO_BEARER_KEY";
        assert_eq!(http::api_key(key), None);
        let config = Config {
            api_key_env: Some(key.into()),
            headers: [("X-Gateway".into(), "fixture".into())].into(),
            ..Config::default()
        };
        Responses::new(&config)
            .with_headers("session", |headers| {
                assert_eq!(headers, &[("session_id", "session".to_string()), ("X-Gateway", "fixture".to_string())]);
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn builds_and_parses() {
        let items = vec![
            Item::User {
                content: vec![
                    Part::Text { text: "hi".into() },
                    Part::Image { path: None, data: Some("AAA".into()), mime: Some("image/png".into()) },
                ],
            },
            Item::ToolCall { call_id: "c1".into(), name: "bash".into(), arguments: "{\"command\":\"ls\"}".into() },
            Item::ToolResult {
                call_id: "c1".into(),
                output: "a\n[exit 0, 0.0s]".into(),
                outcome: None,
                duration_s: None,
            },
            Item::note("[harness] turn 1"),
            Item::Reasoning { provider: "anthropic".into(), data: json!({"type": "thinking"}) },
        ];
        let cfg = Config { request_extra: Some(json!({"service_tier": "priority"})), ..Config::default() };
        let tools = vec![ToolSpec { name: "bash".into(), description: "d".into(), parameters: json!({}) }];
        let req = Request { system: "sys", items: &items, tools: &tools, config: &cfg, session_id: "s1" };
        let b = request_body(&req);
        assert_eq!(b["instructions"], "sys");
        assert_eq!(b["input"].as_array().unwrap().len(), 4, "other providers' reasoning is skipped");
        assert_eq!(b["input"][0]["content"][1]["image_url"], "data:image/png;base64,AAA");
        assert_eq!(b["input"][3]["role"], "developer");
        assert_eq!(b["service_tier"], "priority");
        assert_eq!(b["tools"][0]["name"], "bash");

        let resp = parse_response(&json!({
            "status": "completed",
            "output": [
                {"type": "reasoning", "id": "r1", "encrypted_content": "xyz", "summary": []},
                {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Done."}]},
                {"type": "function_call", "call_id": "c2", "name": "bash", "arguments": "{}"}
            ],
            "usage": {"input_tokens": 100, "input_tokens_details": {"cached_tokens": 40}, "output_tokens": 7}
        }))
        .unwrap();
        assert_eq!(resp.items.len(), 3);
        assert!(matches!(&resp.items[0], Item::Reasoning { data, .. } if data.get("id").is_none()));
        assert_eq!(
            resp.usage,
            Usage { input_tokens: 100, cached_tokens: 40, cache_write_tokens: 0, output_tokens: 7, cost_usd: None }
        );
        // reasoning from this provider goes back as it came
        assert_eq!(to_input(&resp.items[..1])[0]["encrypted_content"], "xyz");
    }
}
