//! Amazon Bedrock, through the Converse API, which serves every Bedrock model the same way. Requests are signed
//! with AWS credentials (SigV4) or carry a Bedrock API key (`AWS_BEARER_TOKEN_BEDROCK`).
//!
//! Settings: `"bedrock": {"region": "us-west-2", "profile": "dev", "api_key_env": "MY_BEDROCK_KEY"}` in config.json,
//! or AWS_REGION and AWS_PROFILE. The model is a Bedrock model or inference profile id, such as
//! `global.anthropic.claude-opus-5-5`.

use crate::cloud::{self, AwsCreds};
use crate::http;
use crate::sigv4;
use leeway_core::item::{Item, Part};
use leeway_core::provider::{Delta, Provider, ProviderError, Request, Response, StreamSink, Usage};
use leeway_core::Config;
use serde_json::{json, Map, Value};
use std::io::Read;
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const NAME: &str = "bedrock";
pub const DEFAULT_MODEL: &str = "global.anthropic.claude-opus-5-5";

pub struct Bedrock {
    base: String,
    host: String,
    region: String,
    /// A Bedrock API key, when there is one; else requests are signed with AWS credentials.
    auth: crate::helper::Auth,
    config: Config,
    creds: Mutex<Option<(AwsCreds, Instant)>>,
}

impl Bedrock {
    pub fn new(c: &Config) -> Bedrock {
        let region = cloud::aws_region(c);
        let base = http::base_url(c.api_base.as_ref(), &format!("https://bedrock-runtime.{region}.amazonaws.com"));
        let host = base.split_once("://").map(|(_, r)| r).unwrap_or(&base).split('/').next().unwrap_or("").to_string();
        let key_env = cloud::setting(c, "bedrock", "api_key_env", &[])
            .or_else(|| c.api_key_env.clone())
            .unwrap_or_else(|| "AWS_BEARER_TOKEN_BEDROCK".into());
        let auth = crate::helper::Auth::new(c, key_env);
        Bedrock { base, host, region, auth, config: c.clone(), creds: Mutex::new(None) }
    }

    fn creds(&self) -> Result<AwsCreds, ProviderError> {
        let mut slot = self.creds.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((c, until)) = slot.as_ref() {
            if Instant::now() < *until {
                return Ok(c.clone());
            }
        }
        let (c, lasts) = cloud::aws_creds(&self.config).map_err(ProviderError::Other)?;
        *slot = Some((c.clone(), Instant::now() + lasts.saturating_sub(Duration::from_secs(120))));
        Ok(c)
    }

    /// The URL and headers for a call to `action` (`converse` or `converse-stream`).
    fn prepare(
        &self,
        model: &str,
        action: &str,
        body: &[u8],
    ) -> Result<(String, Vec<(String, String)>), ProviderError> {
        let path_prefix = self
            .base
            .split_once("://")
            .map(|(_, r)| r)
            .unwrap_or("")
            .split_once('/')
            .map(|(_, p)| format!("/{p}"))
            .unwrap_or_default();
        let path = format!("{path_prefix}/model/{}/{action}", sigv4::uri_encode(model));
        let url = format!("{}/model/{}/{action}", self.base, sigv4::uri_encode(model));
        let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
        match self.auth.key()? {
            Some(k) => headers.push(("Authorization".into(), format!("Bearer {k}"))),
            None => {
                let creds = self.creds()?;
                let signed = sigv4::sign(
                    &creds,
                    &self.region,
                    "bedrock",
                    "POST",
                    &path,
                    "",
                    &[("host", self.host.clone()), ("content-type", "application/json".into())],
                    body,
                    cloud::now_secs(),
                );
                headers.extend(signed);
            }
        }
        Ok((url, headers))
    }

    fn forget_creds_on(&self, e: &ProviderError) {
        if matches!(e, ProviderError::Http { status: 403, .. }) {
            *self.creds.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }
}

fn image_format(mime: &str) -> &str {
    match mime {
        "image/jpeg" | "image/jpg" => "jpeg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "png",
    }
}

/// The Converse `messages`: consecutive items of one role merged, tool results first in a user message.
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
                    .filter_map(|p| match p {
                        Part::Text { text } if !text.is_empty() => Some(json!({"text": text})),
                        Part::Text { .. } => None,
                        Part::Image { data: Some(d), mime, .. } => Some(json!({"image": {
                            "format": image_format(mime.as_deref().unwrap_or("image/png")), "source": {"bytes": d}}})),
                        Part::Image { path, .. } => Some(
                            json!({"text": format!("[image not attached: {}]", path.as_deref().unwrap_or("no path"))}),
                        ),
                    })
                    .collect(),
            ),
            Item::Assistant { text } if !text.is_empty() => push("assistant", vec![json!({"text": text})]),
            Item::Assistant { .. } => {}
            Item::ToolCall { call_id, name, arguments } => {
                let input: Value = serde_json::from_str(arguments).unwrap_or_else(|_| json!({}));
                push("assistant", vec![json!({"toolUse": {"toolUseId": call_id, "name": name, "input": input}})]);
            }
            Item::ToolResult { call_id, output } => {
                let text = if output.is_empty() { "(no output)" } else { output };
                push("user", vec![json!({"toolResult": {"toolUseId": call_id, "content": [{"text": text}]}})])
            }
            Item::Note { text } => push("user", vec![json!({"text": text})]),
            Item::Reasoning { provider, data } if provider == NAME => push("assistant", vec![data.clone()]),
            Item::Reasoning { .. } => {}
        }
    }
    for m in out.iter_mut().filter(|m| m["role"] == "user") {
        if let Some(blocks) = m["content"].as_array_mut() {
            blocks.sort_by_key(|b| if b.get("toolResult").is_some() { 0 } else { 1 });
        }
    }
    out
}

/// Prompt caching is offered for Claude and Nova models.
fn caches(model: &str) -> bool {
    model.contains("anthropic.claude") || model.contains("amazon.nova")
}

pub fn request_body(req: &Request<'_>) -> Value {
    let c = req.config;
    let mut messages = to_messages(req.items);
    let mut system = vec![json!({"text": req.system})];
    if caches(&c.model) {
        // As for Anthropic's own API: after the system prompt, at the end of the previous call and at the end.
        system.push(json!({"cachePoint": {"type": "default"}}));
        let mut ends: Vec<usize> = crate::anthropic::previous_call_end(&messages).into_iter().collect();
        ends.extend(messages.len().checked_sub(1));
        for i in ends {
            if let Some(blocks) = messages[i]["content"].as_array_mut() {
                blocks.push(json!({"cachePoint": {"type": "default"}}));
            }
        }
    }
    let mut max_tokens = c.max_output_tokens.unwrap_or(crate::anthropic::DEFAULT_MAX_TOKENS);
    // Claude's thinking fields, and gpt-oss's effort, go to the model as they are.
    let extra = match c.reasoning_effort.as_deref() {
        Some(e) if c.model.contains("claude") => crate::anthropic::thinking_fields(&c.model, e, &mut max_tokens),
        Some(e) if c.model.contains("gpt-oss") => Some(json!({"reasoning_effort": e})),
        _ => None,
    };
    let mut body = json!({
        "system": system,
        "messages": messages,
        "inferenceConfig": {"maxTokens": max_tokens},
    });
    if let Some(x) = extra {
        body["additionalModelRequestFields"] = x;
    }
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| json!({"toolSpec": {"name": t.name, "description": t.description, "inputSchema": {"json": t.parameters}}}))
            .collect();
        body["toolConfig"] = json!({"tools": tools});
    }
    crate::merge_extra(&mut body, c.request_extra.as_ref());
    body
}

pub fn parse_response(v: &Value) -> Result<Response, ProviderError> {
    let content = v.pointer("/output/message/content").and_then(Value::as_array).ok_or_else(|| {
        ProviderError::Other(format!(
            "the response has no message: {}",
            v.to_string().chars().take(500).collect::<String>()
        ))
    })?;
    let mut items = vec![];
    for b in content {
        if let Some(t) = b.get("text").and_then(Value::as_str) {
            if !t.is_empty() {
                items.push(Item::Assistant { text: t.into() });
            }
        } else if let Some(u) = b.get("toolUse") {
            items.push(Item::ToolCall {
                call_id: u["toolUseId"].as_str().unwrap_or_default().into(),
                name: u["name"].as_str().unwrap_or_default().into(),
                arguments: u.get("input").map(Value::to_string).unwrap_or_else(|| "{}".into()),
            });
        } else if b.get("reasoningContent").is_some() {
            items.push(Item::Reasoning { provider: NAME.into(), data: b.clone() });
        }
    }
    let u = &v["usage"];
    let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
    let (fresh, read, write) = (n("inputTokens"), n("cacheReadInputTokens"), n("cacheWriteInputTokens"));
    let usage = Usage {
        input_tokens: fresh + read + write,
        cached_tokens: read,
        cache_write_tokens: write,
        output_tokens: n("outputTokens"),
        cost_usd: None,
    };
    let incomplete = (v["stopReason"] == "max_tokens").then(|| "the output token limit was reached".to_string());
    Ok(Response { items, usage, incomplete })
}

// ------------------------------------------------------------ event stream

/// One message of an `application/vnd.amazon.eventstream` body.
#[derive(Debug, PartialEq)]
pub struct Frame {
    pub headers: Map<String, Value>,
    pub payload: Vec<u8>,
}

/// Split complete frames off the front of `buf`. Returns an error for a frame that cannot be right.
pub fn take_frames(buf: &mut Vec<u8>) -> Result<Vec<Frame>, String> {
    let mut out = vec![];
    loop {
        if buf.len() < 12 {
            return Ok(out);
        }
        let total = u32::from_be_bytes(buf[0..4].try_into().expect("4 bytes")) as usize;
        let hlen = u32::from_be_bytes(buf[4..8].try_into().expect("4 bytes")) as usize;
        if total < 16 + hlen || total > 16 * 1024 * 1024 {
            return Err(format!("bad event-stream frame (length {total}, headers {hlen})"));
        }
        if buf.len() < total {
            return Ok(out);
        }
        let mut headers = Map::new();
        let mut i = 12;
        let end = 12 + hlen;
        while i < end {
            let nlen = buf[i] as usize;
            i += 1;
            let name = String::from_utf8_lossy(&buf[i..i + nlen]).to_string();
            i += nlen;
            let kind = buf[i];
            i += 1;
            let value = match kind {
                0 => json!(true),
                1 => json!(false),
                2 => {
                    i += 1;
                    json!(buf[i - 1])
                }
                3 => {
                    i += 2;
                    json!(i16::from_be_bytes([buf[i - 2], buf[i - 1]]))
                }
                4 => {
                    i += 4;
                    json!(i32::from_be_bytes(buf[i - 4..i].try_into().expect("4 bytes")))
                }
                5 | 8 => {
                    i += 8;
                    json!(i64::from_be_bytes(buf[i - 8..i].try_into().expect("8 bytes")))
                }
                6 | 7 => {
                    let l = u16::from_be_bytes([buf[i], buf[i + 1]]) as usize;
                    i += 2 + l;
                    json!(String::from_utf8_lossy(&buf[i - l..i]))
                }
                9 => {
                    i += 16;
                    Value::Null
                }
                k => return Err(format!("unknown event-stream header type {k}")),
            };
            headers.insert(name, value);
        }
        let payload = buf[end..total - 4].to_vec();
        buf.drain(..total);
        out.push(Frame { headers, payload });
    }
}

/// Gathers ConverseStream events into the shape of a Converse response.
#[derive(Default)]
pub struct StreamAccumulator {
    blocks: Vec<Value>,
    tool_input: Vec<String>,
    stop_reason: Option<String>,
    usage: Value,
    pub done: bool,
}

impl StreamAccumulator {
    fn block(&mut self, i: usize) -> &mut Value {
        while self.blocks.len() <= i {
            self.blocks.push(Value::Null);
            self.tool_input.push(String::new());
        }
        &mut self.blocks[i]
    }

    pub fn add(&mut self, event: &str, v: &Value, sink: &mut StreamSink<'_>) {
        let i = v.get("contentBlockIndex").and_then(Value::as_u64).unwrap_or(0) as usize;
        match event {
            "contentBlockStart" => {
                if let Some(u) = v.pointer("/start/toolUse") {
                    *self.block(i) = json!({"toolUse": {"toolUseId": u["toolUseId"], "name": u["name"], "input": {}}});
                }
            }
            "contentBlockDelta" => {
                let d = &v["delta"];
                if let Some(t) = d.get("text").and_then(Value::as_str) {
                    let b = self.block(i);
                    let cur = b.get("text").and_then(Value::as_str).unwrap_or("").to_string();
                    *b = json!({"text": cur + t});
                    sink.emit(Delta::Text(t.into()));
                } else if let Some(p) = d.pointer("/toolUse/input").and_then(Value::as_str) {
                    self.block(i);
                    self.tool_input[i].push_str(p);
                } else if let Some(r) = d.get("reasoningContent") {
                    let b = self.block(i);
                    if b.is_null() {
                        *b = json!({"reasoningContent": {"reasoningText": {"text": ""}}});
                    }
                    if let Some(t) = r.get("text").and_then(Value::as_str) {
                        let cur = b
                            .pointer("/reasoningContent/reasoningText/text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        b["reasoningContent"]["reasoningText"]["text"] = json!(cur + t);
                        sink.emit(Delta::Reasoning(t.into()));
                    }
                    if let Some(s) = r.get("signature").and_then(Value::as_str) {
                        let cur = b
                            .pointer("/reasoningContent/reasoningText/signature")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        b["reasoningContent"]["reasoningText"]["signature"] = json!(cur + s);
                    }
                    if let Some(x) = r.get("redactedContent") {
                        *b = json!({"reasoningContent": {"redactedContent": x}});
                    }
                }
            }
            "contentBlockStop" => {
                if let (Some(b), Some(p)) = (self.blocks.get_mut(i), self.tool_input.get(i)) {
                    if b.get("toolUse").is_some() && !p.trim().is_empty() {
                        b["toolUse"]["input"] = serde_json::from_str(p).unwrap_or_else(|_| json!({}));
                    }
                }
            }
            "messageStop" => self.stop_reason = v["stopReason"].as_str().map(str::to_string),
            "metadata" => {
                self.usage = v["usage"].clone();
                self.done = true;
            }
            _ => {}
        }
    }

    pub fn finish(self) -> Value {
        let content: Vec<Value> = self.blocks.into_iter().filter(|b| !b.is_null()).collect();
        json!({"output": {"message": {"role": "assistant", "content": content}}, "stopReason": self.stop_reason, "usage": self.usage})
    }
}

fn exception(kind: &str, payload: &[u8]) -> ProviderError {
    let msg = serde_json::from_slice::<Value>(payload)
        .ok()
        .and_then(|v| v.get("message").or_else(|| v.get("Message")).and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| String::from_utf8_lossy(payload).to_string());
    let status = match kind {
        "throttlingException" => 429,
        "serviceUnavailableException" => 503,
        "internalServerException" | "modelStreamErrorException" => 500,
        "validationException" => 400,
        _ => 0,
    };
    if status == 0 {
        ProviderError::Other(format!("{kind}: {msg}"))
    } else {
        ProviderError::Http { status, body: format!("{kind}: {msg}"), retry_after: None }
    }
}

enum Msg {
    Bytes(Vec<u8>),
    End,
    Fail(ProviderError),
}

fn post_bytes(
    url: &str,
    headers: &[(String, String)],
    body: &[u8],
    timeout_s: u64,
    overall: bool,
) -> Result<ureq::Response, ProviderError> {
    let agent =
        if overall { http::agent_for(url, Some(timeout_s), None) } else { http::agent_for(url, None, Some(timeout_s)) };
    let mut req = agent.post(url);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    req.send_bytes(body).map_err(http::map_error)
}

impl Provider for Bedrock {
    fn name(&self) -> &str {
        NAME
    }

    fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError> {
        let body = serde_json::to_vec(&request_body(req)).map_err(|e| ProviderError::Other(e.to_string()))?;
        let (url, headers) = self.prepare(&req.config.model, "converse", &body)?;
        let r = post_bytes(&url, &headers, &body, req.config.request_timeout_s, true)
            .inspect_err(|e| self.forget_creds_on(e))?;
        let v: Value = r.into_json().map_err(|e| ProviderError::Network(format!("reading the response: {e}")))?;
        parse_response(&v)
    }

    fn stream(&self, req: &Request<'_>, sink: &mut StreamSink<'_>) -> Result<Response, ProviderError> {
        let body = serde_json::to_vec(&request_body(req)).map_err(|e| ProviderError::Other(e.to_string()))?;
        let (url, headers) = self.prepare(&req.config.model, "converse-stream", &body)?;
        let (tx, rx) = mpsc::channel::<Msg>();
        let timeout = req.config.request_timeout_s;
        std::thread::spawn(move || {
            let resp = match post_bytes(&url, &headers, &body, timeout, false) {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(Msg::Fail(e));
                    return;
                }
            };
            let mut reader = resp.into_reader();
            let mut chunk = vec![0u8; 16 * 1024];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) => {
                        let _ = tx.send(Msg::End);
                        return;
                    }
                    Ok(n) => {
                        if tx.send(Msg::Bytes(chunk[..n].to_vec())).is_err() {
                            return;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Msg::Fail(ProviderError::Network(format!("reading the stream: {e}"))));
                        return;
                    }
                }
            }
        });
        let mut buf = vec![];
        let mut acc = StreamAccumulator::default();
        loop {
            if sink.cancelled() {
                return Err(ProviderError::Cancelled);
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Msg::Bytes(b)) => {
                    buf.extend(b);
                    for f in take_frames(&mut buf).map_err(ProviderError::Network)? {
                        let get = |k: &str| f.headers.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                        if get(":message-type") == "exception" {
                            return Err(exception(&get(":exception-type"), &f.payload));
                        }
                        let v: Value = serde_json::from_slice(&f.payload).unwrap_or(Value::Null);
                        acc.add(&get(":event-type"), &v, sink);
                    }
                    if acc.done {
                        break;
                    }
                }
                Ok(Msg::End) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Ok(Msg::Fail(e)) => {
                    self.forget_creds_on(&e);
                    return Err(e);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        if acc.stop_reason.is_none() {
            return Err(ProviderError::Network("the stream ended before the message was complete".into()));
        }
        parse_response(&acc.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leeway_core::tool::ToolSpec;
    use std::sync::atomic::AtomicBool;

    /// Encode one event-stream frame (CRCs left as zero: the reader does not check them).
    pub fn frame(event: &str, payload: &Value) -> Vec<u8> {
        let mut headers = vec![];
        for (k, v) in [(":event-type", event), (":content-type", "application/json"), (":message-type", "event")] {
            headers.push(k.len() as u8);
            headers.extend(k.as_bytes());
            headers.push(7);
            headers.extend((v.len() as u16).to_be_bytes());
            headers.extend(v.as_bytes());
        }
        let p = payload.to_string().into_bytes();
        let total = 16 + headers.len() + p.len();
        let mut out = vec![];
        out.extend((total as u32).to_be_bytes());
        out.extend((headers.len() as u32).to_be_bytes());
        out.extend([0u8; 4]);
        out.extend(headers);
        out.extend(p);
        out.extend([0u8; 4]);
        out
    }

    #[test]
    fn builds_a_converse_body() {
        let items = vec![
            Item::user_text("hi"),
            Item::ToolCall { call_id: "t1".into(), name: "bash".into(), arguments: "{\"command\":\"ls\"}".into() },
            Item::ToolResult { call_id: "t1".into(), output: "a.txt".into() },
            Item::Note { text: "note".into() },
        ];
        let config = Config { model: DEFAULT_MODEL.into(), ..Default::default() };
        let tools =
            vec![ToolSpec { name: "bash".into(), description: "run".into(), parameters: json!({"type": "object"}) }];
        let req = Request { system: "sys", items: &items, tools: &tools, config: &config, session_id: "s" };
        let b = request_body(&req);
        assert_eq!(b["system"], json!([{"text": "sys"}, {"cachePoint": {"type": "default"}}]));
        assert_eq!(b["messages"][1]["content"][0]["toolUse"]["input"], json!({"command": "ls"}));
        assert_eq!(b["messages"][2]["content"][0]["toolResult"]["content"][0]["text"], "a.txt");
        assert_eq!(b["messages"][2]["content"][1]["text"], "note");
        assert_eq!(b["messages"][2]["content"][2], json!({"cachePoint": {"type": "default"}}));
        assert_eq!(
            b["messages"][0]["content"][1],
            json!({"cachePoint": {"type": "default"}}),
            "the end of the previous call"
        );
        assert_eq!(b["toolConfig"]["tools"][0]["toolSpec"]["inputSchema"]["json"], json!({"type": "object"}));
    }

    #[test]
    fn parses_frames_and_a_stream() {
        let mut bytes = vec![];
        bytes.extend(frame("messageStart", &json!({"role": "assistant"})));
        bytes.extend(frame(
            "contentBlockDelta",
            &json!({"contentBlockIndex": 0, "delta": {"reasoningContent": {"text": "hmm"}}}),
        ));
        bytes.extend(frame(
            "contentBlockDelta",
            &json!({"contentBlockIndex": 0, "delta": {"reasoningContent": {"signature": "sig"}}}),
        ));
        bytes.extend(frame("contentBlockDelta", &json!({"contentBlockIndex": 1, "delta": {"text": "Hel"}})));
        bytes.extend(frame("contentBlockDelta", &json!({"contentBlockIndex": 1, "delta": {"text": "lo"}})));
        bytes.extend(frame(
            "contentBlockStart",
            &json!({"contentBlockIndex": 2, "start": {"toolUse": {"toolUseId": "t", "name": "bash"}}}),
        ));
        bytes.extend(frame(
            "contentBlockDelta",
            &json!({"contentBlockIndex": 2, "delta": {"toolUse": {"input": "{\"command\":"}}}),
        ));
        bytes.extend(frame(
            "contentBlockDelta",
            &json!({"contentBlockIndex": 2, "delta": {"toolUse": {"input": "\"ls\"}"}}}),
        ));
        bytes.extend(frame("contentBlockStop", &json!({"contentBlockIndex": 2})));
        bytes.extend(frame("messageStop", &json!({"stopReason": "tool_use"})));
        bytes.extend(frame(
            "metadata",
            &json!({"usage": {"inputTokens": 10, "outputTokens": 5, "cacheReadInputTokens": 90}}),
        ));
        // Feed it in awkward pieces.
        let mut buf = vec![];
        let mut acc = StreamAccumulator::default();
        let mut deltas = vec![];
        let mut on = |d: Delta| deltas.push(d);
        let cancel = AtomicBool::new(false);
        let mut sink = StreamSink { on_delta: &mut on, cancel: &cancel };
        for piece in bytes.chunks(7) {
            buf.extend(piece);
            for f in take_frames(&mut buf).unwrap() {
                let v: Value = serde_json::from_slice(&f.payload).unwrap();
                acc.add(f.headers[":event-type"].as_str().unwrap(), &v, &mut sink);
            }
        }
        assert!(buf.is_empty() && acc.done);
        let r = parse_response(&acc.finish()).unwrap();
        assert!(
            matches!(&r.items[0], Item::Reasoning { data, .. } if data["reasoningContent"]["reasoningText"] == json!({"text": "hmm", "signature": "sig"}))
        );
        assert_eq!(r.items[1], Item::Assistant { text: "Hello".into() });
        assert_eq!(
            r.items[2],
            Item::ToolCall { call_id: "t".into(), name: "bash".into(), arguments: "{\"command\":\"ls\"}".into() }
        );
        assert_eq!((r.usage.input_tokens, r.usage.cached_tokens, r.usage.output_tokens), (100, 90, 5));
        assert_eq!(deltas.len(), 3);
    }

    #[test]
    fn exceptions_map_to_errors() {
        assert!(exception("throttlingException", br#"{"message":"slow down"}"#).retryable());
        assert!(!exception("accessDeniedException", br#"{"message":"no"}"#).retryable());
    }

    #[test]
    fn bad_frames_are_errors() {
        let mut b = vec![0, 0, 0, 5, 0, 0, 0, 9, 0, 0, 0, 0];
        assert!(take_frames(&mut b).is_err());
    }

    #[test]
    fn effort_goes_in_the_model_fields() {
        let items = vec![Item::user_text("hi")];
        let body = |model: &str| {
            let cfg = Config { model: model.into(), reasoning_effort: Some("high".into()), ..Config::default() };
            request_body(&Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "s" })
        };
        let b = body("us.anthropic.claude-opus-4-6-v1");
        assert_eq!(b["additionalModelRequestFields"]["output_config"]["effort"], "high");
        let b = body("us.anthropic.claude-sonnet-4-5-20250929-v1:0");
        assert_eq!(b["additionalModelRequestFields"]["thinking"]["type"], "enabled");
        let b = body("openai.gpt-oss-120b-1:0");
        assert_eq!(b["additionalModelRequestFields"], json!({"reasoning_effort": "high"}));
        let b = body("amazon.nova-pro-v1:0");
        assert!(b.get("additionalModelRequestFields").is_none());
    }
}
