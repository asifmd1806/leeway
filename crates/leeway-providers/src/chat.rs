//! OpenAI-compatible Chat Completions: OpenAI, OpenRouter, vLLM, Ollama, LiteLLM and most gateways.

use crate::http;
use crate::sse::{self, Flow};
use leeway_core::item::{Item, Part};
use leeway_core::provider::{Delta, Provider, ProviderError, Request, Response, StreamSink, Usage};
use leeway_core::Config;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Mutex;

pub const NAME: &str = "openai-chat";
pub const DEFAULT_BASE: &str = "https://api.openai.com/v1";

pub struct Chat {
    base: String,
    auth: crate::helper::Auth,
    /// The same address through the Responses API, for models that take reasoning effort with tools only there.
    responses: crate::responses::Responses,
}

impl Chat {
    pub fn new(c: &Config) -> Chat {
        Chat {
            base: http::base_url(c.api_base.as_ref(), DEFAULT_BASE),
            auth: crate::helper::Auth::new(c, c.api_key_env.clone().unwrap_or_else(|| "OPENAI_API_KEY".into())),
            responses: crate::responses::Responses::new(c),
        }
    }

    fn bearer(&self) -> Result<Vec<(&'static str, String)>, ProviderError> {
        Ok(self.auth.key()?.map(|k| ("Authorization", format!("Bearer {k}"))).into_iter().collect())
    }

    fn key(&self, req: &Request<'_>) -> (String, String) {
        (self.base.clone(), req.config.model.clone())
    }
}

/// Where a call goes once the API has turned down `reasoning_effort` next to function tools on Chat Completions, as
/// OpenAI's newer models do (HTTP 400: "use /v1/responses or set reasoning_effort to 'none'").
#[derive(Clone, Copy, Debug, PartialEq)]
enum Route {
    /// Ordinary Chat Completions, before any compatibility fallback. Never cached.
    Chat,
    /// The Responses API at the same address, which keeps the effort.
    Responses,
    /// Chat Completions with `reasoning_effort` set to `none`, where the address has no Responses API.
    NoEffort,
}

/// The route found for each address and model, kept for the life of the process so only the first call is refused.
static ROUTES: Mutex<BTreeMap<(String, String), Route>> = Mutex::new(BTreeMap::new());

fn remembered(key: &(String, String)) -> Option<Route> {
    ROUTES.lock().ok().and_then(|m| m.get(key).copied())
}

fn remember(key: (String, String), route: Route) {
    if let Ok(mut m) = ROUTES.lock() {
        m.insert(key, route);
    }
}

/// Whether a request sends both function tools and `reasoning_effort`, the pair some APIs refuse.
pub fn sends_effort_with_tools(req: &Request<'_>, body: &Value) -> bool {
    !req.tools.is_empty() && body.get("reasoning_effort").and_then(Value::as_str).is_some_and(|e| e != "none")
}

/// Whether an error is the API refusing `reasoning_effort` together with function tools. Gateways pass OpenAI's
/// message on inside their own, so the text is matched wherever it sits in the body.
pub fn refuses_effort_with_tools(e: &ProviderError) -> bool {
    let text = match e {
        ProviderError::Http { status: 400, body, .. } => body,
        ProviderError::Other(m) => m,
        _ => return false,
    }
    .to_lowercase();
    text.contains("reasoning_effort") && text.contains("tools")
}

/// Turn reasoning off in a Chat Completions body, the setting those APIs accept with tools.
pub fn without_effort(body: &mut Value) {
    body["reasoning_effort"] = json!("none");
}

/// Whether a failed call through the Responses API means the address doesn't offer it (as opposed to a failure
/// that would hit Chat Completions too, like a rate limit, an access error or a dropped connection).
fn no_responses_api(e: &ProviderError) -> bool {
    if e.retryable() || matches!(e, ProviderError::Cancelled | ProviderError::Http { status: 401 | 402 | 403, .. }) {
        return false;
    }
    if let ProviderError::Other(text) = e {
        // Keep the original error class; these are local credential failures or explicit SSE access errors, not
        // evidence that the endpoint cannot speak Responses. Other gateway/parse errors retain the old fallback.
        if text.starts_with("couldn't get the API key") || text.starts_with("couldn't get the headers") {
            return false;
        }
        if text
            .strip_prefix("the API reported an error during the stream: ")
            .and_then(|body| body.split_once(':'))
            .is_some_and(|(kind, _)| {
                let kind = kind.to_ascii_lowercase();
                kind.contains("authentication")
                    || kind.contains("authorization")
                    || kind.contains("permission")
                    || matches!(
                        kind.as_str(),
                        "invalid_api_key" | "access_denied" | "insufficient_quota" | "billing_error"
                    )
            })
        {
            return false;
        }
    }
    true
}

/// A compatibility attempt: the result, and whether the transport already published any part of its response.
/// A streamed response that has begun must never be replayed through another endpoint or with lower effort.
pub(crate) struct Attempt {
    result: Result<Response, ProviderError>,
    emitted: bool,
}

impl Attempt {
    pub(crate) fn complete(result: Result<Response, ProviderError>) -> Self {
        Self { result, emitted: false }
    }

    pub(crate) fn stream(
        sink: &mut StreamSink<'_>,
        call: impl FnOnce(&mut StreamSink<'_>) -> Result<Response, ProviderError>,
    ) -> Self {
        if sink.cancelled() {
            return Self::complete(Err(ProviderError::Cancelled));
        }
        let cancel = sink.cancel;
        let mut emitted = false;
        let mut on_delta = |d| {
            emitted = true;
            sink.emit(d);
        };
        let mut tracked = StreamSink { on_delta: &mut on_delta, cancel };
        let result = call(&mut tracked);
        Self { result, emitted }
    }
}

/// One bounded decision policy for both transports. An unknown compatible route can go from ordinary Chat to
/// Responses (when available), then to Chat with no effort; a fixed Chat endpoint can only go to no effort.
fn fallback(route: Route, e: &ProviderError, has_responses: bool) -> Option<Route> {
    match route {
        Route::Chat if refuses_effort_with_tools(e) => {
            Some(if has_responses { Route::Responses } else { Route::NoEffort })
        }
        Route::Responses if no_responses_api(e) => Some(Route::NoEffort),
        _ => None,
    }
}

/// Keep compatibility policy independent of the transport and its authentication. A cache key means the endpoint
/// can try Responses and cache a successful discovery. Fixed Chat endpoints (Azure) supply no key.
fn compatible_call(
    req: &Request<'_>,
    mut body: Value,
    key: Option<(String, String)>,
    mut call: impl FnMut(Route, &Value) -> Attempt,
) -> Result<Response, ProviderError> {
    if !sends_effort_with_tools(req, &body) {
        return call(Route::Chat, &body).result;
    }
    let cached = key.as_ref().and_then(remembered);
    let mut route = cached.unwrap_or(Route::Chat);
    loop {
        if route == Route::NoEffort {
            without_effort(&mut body);
        }
        let Attempt { result, emitted } = call(route, &body);
        match result {
            Ok(r) => {
                if let Some(key) = key.filter(|_| cached.is_none() && route != Route::Chat) {
                    remember(key, route);
                }
                return Ok(r);
            }
            Err(e) => {
                // A remembered route is already selected, and an attempt with output is not safe to replay.
                if cached.is_some() || emitted {
                    return Err(e);
                }
                match fallback(route, &e, key.is_some()) {
                    Some(next) => route = next,
                    None => return Err(e),
                }
            }
        }
    }
}

/// Same policy for a provider configured to use Chat Completions only; it cannot switch protocols or cache routes.
pub(crate) fn fixed_chat_call(
    req: &Request<'_>,
    body: Value,
    mut call: impl FnMut(&Value) -> Attempt,
) -> Result<Response, ProviderError> {
    compatible_call(req, body, None, |_, body| call(body))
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
            let mut m =
                json!({"role": "assistant", "content": if text.is_empty() { Value::Null } else { json!(text) }});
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
                p.1.push(
                    json!({"id": call_id, "type": "function", "function": {"name": name, "arguments": arguments}}),
                );
            }
            Item::ToolResult { call_id, output, .. } => {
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
    if let Some(e) = &c.reasoning_effort {
        // OpenRouter takes a `reasoning` object for every model it routes to; the rest take OpenAI's field.
        if c.api_base.as_deref().is_some_and(|b| b.contains("openrouter.ai")) {
            body["reasoning"] = json!({"effort": e});
        } else {
            body["reasoning_effort"] = json!(e);
        }
    }
    crate::merge_extra(&mut body, c.request_extra.as_ref());
    body
}

/// Prompt caching on the services that take a hint for it. All of them cache a repeated start of a request by
/// themselves; `prompt_cache_key` (OpenAI, xAI, OpenRouter) sends a session's calls to the same cache, which raises
/// the hit rate, and OpenRouter caches Claude only when asked, by a `cache_control` at the top. Other addresses get
/// nothing extra, since some refuse fields they don't know. A field set in `request_extra` is left as it is.
pub fn add_cache_fields(base: &str, req: &Request<'_>, body: &mut Value) {
    let host = base.split("://").nth(1).unwrap_or(base).split(['/', ':']).next().unwrap_or("").to_ascii_lowercase();
    let on = |h: &str| host == h || host.ends_with(&format!(".{h}"));
    let Some(o) = body.as_object_mut() else { return };
    if !req.session_id.is_empty() && (on("api.openai.com") || on("api.x.ai") || on("openrouter.ai")) {
        o.entry("prompt_cache_key").or_insert_with(|| json!(req.session_id));
    }
    if on("openrouter.ai") && req.config.model.starts_with("anthropic/") {
        o.entry("cache_control").or_insert_with(|| json!({"type": "ephemeral"}));
    }
}

pub fn parse_response(v: &Value) -> Result<Response, ProviderError> {
    let choice = v.get("choices").and_then(|c| c.get(0)).ok_or_else(|| {
        ProviderError::Other(format!(
            "the response has no choices: {}",
            v.to_string().chars().take(500).collect::<String>()
        ))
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
        items.push(Item::ToolCall {
            call_id: id,
            name: f["name"].as_str().unwrap_or_default().into(),
            arguments: args,
        });
    }
    let u = &v["usage"];
    let n = |x: &Value| x.as_u64().unwrap_or(0);
    let details = &u["prompt_tokens_details"];
    // Cached input: `prompt_tokens_details.cached_tokens` (OpenAI and most others), DeepSeek's
    // `prompt_cache_hit_tokens`, or a top-level `cached_tokens` (Moonshot).
    let cached = details["cached_tokens"]
        .as_u64()
        .or_else(|| u["prompt_cache_hit_tokens"].as_u64())
        .or_else(|| u["cached_tokens"].as_u64())
        .unwrap_or(0);
    let usage = Usage {
        input_tokens: n(&u["prompt_tokens"]),
        cached_tokens: cached,
        // Written to the cache on this call (OpenRouter, for models priced that way).
        cache_write_tokens: n(&details["cache_write_tokens"]),
        output_tokens: n(&u["completion_tokens"]),
        cost_usd: reported_cost(u),
    };
    let incomplete = (choice.get("finish_reason").and_then(Value::as_str) == Some("length"))
        .then(|| "the output token limit was reached".to_string());
    Ok(Response { items, usage, incomplete })
}

/// What a call cost in USD, when the API says so in its `usage`: OpenRouter's `cost` (plus, on your own key,
/// `cost_details.upstream_inference_cost`, which the provider charged you directly) or xAI's `cost_in_usd_ticks`
/// (1e-10 USD each). Most APIs send token counts only, and then this is None.
pub fn reported_cost(u: &Value) -> Option<f64> {
    if let Some(ticks) = u.get("cost_in_usd_ticks").and_then(Value::as_f64) {
        return Some(ticks / 1e10);
    }
    let cost = u.get("cost").and_then(Value::as_f64)?;
    let upstream = if u.get("is_byok").and_then(Value::as_bool) == Some(true) {
        u["cost_details"]["upstream_inference_cost"].as_f64().unwrap_or(0.0)
    } else {
        0.0
    };
    (cost.is_finite() && cost >= 0.0).then_some(cost + upstream)
}

/// Gathers streamed Chat Completions chunks into the shape of a whole response.
#[derive(Default)]
pub struct ChunkAccumulator {
    content: String,
    calls: Vec<(String, String, String)>,
    finish: Option<String>,
    usage: Value,
}

impl ChunkAccumulator {
    /// Take one chunk, reporting its text.
    pub fn add(&mut self, chunk: &Value, sink: &mut StreamSink<'_>) {
        if let Some(u) = chunk.get("usage").filter(|u| u.is_object()) {
            self.usage = u.clone();
        }
        let Some(choice) = chunk.get("choices").and_then(|c| c.get(0)) else { return };
        if let Some(f) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish = Some(f.to_string());
        }
        let d = &choice["delta"];
        if let Some(t) = d.get("content").and_then(Value::as_str).filter(|t| !t.is_empty()) {
            self.content.push_str(t);
            sink.emit(Delta::Text(t.into()));
        }
        for key in ["reasoning_content", "reasoning"] {
            if let Some(t) = d.get(key).and_then(Value::as_str).filter(|t| !t.is_empty()) {
                sink.emit(Delta::Reasoning(t.into()));
            }
        }
        for tc in d.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
            let idx = tc.get("index").and_then(Value::as_u64).unwrap_or(self.calls.len() as u64) as usize;
            while self.calls.len() <= idx {
                self.calls.push(Default::default());
            }
            let slot = &mut self.calls[idx];
            if let Some(id) = tc.get("id").and_then(Value::as_str) {
                slot.0 = id.to_string();
            }
            if let Some(n) = tc["function"].get("name").and_then(Value::as_str) {
                slot.1.push_str(n);
            }
            if let Some(a) = tc["function"].get("arguments").and_then(Value::as_str) {
                slot.2.push_str(a);
            }
        }
    }

    /// The whole response, as the non-streaming API would have sent it.
    pub fn finish(self) -> Value {
        let calls: Vec<Value> = self
            .calls
            .into_iter()
            .filter(|c| !c.1.is_empty())
            .enumerate()
            .map(|(i, (id, name, args))| {
                let id = if id.is_empty() { format!("call_{i}") } else { id };
                json!({"id": id, "type": "function", "function": {"name": name, "arguments": args}})
            })
            .collect();
        let mut msg = json!({"role": "assistant", "content": self.content});
        if !calls.is_empty() {
            msg["tool_calls"] = Value::Array(calls);
        }
        json!({"choices": [{"message": msg, "finish_reason": self.finish}], "usage": self.usage})
    }
}

/// Read a Chat Completions stream into the final response.
pub fn read_stream(
    url: &str,
    headers: &[(&str, String)],
    body: &Value,
    timeout_s: u64,
    sink: &mut StreamSink<'_>,
) -> Result<Response, ProviderError> {
    let mut acc = ChunkAccumulator::default();
    let mut seen = false;
    let finished = sse::post_stream(url, headers, body, timeout_s, sink, |ev, sink| {
        if ev.data.trim() == "[DONE]" {
            return Ok(Flow::Done);
        }
        let v = sse::json(ev)?;
        if let Some(e) = v.get("error") {
            return Err(sse::stream_error(
                e.get("code").or_else(|| e.get("type")).and_then(Value::as_str).unwrap_or("server_error"),
                e.get("message").and_then(Value::as_str).unwrap_or("stream error"),
            ));
        }
        seen = true;
        acc.add(&v, sink);
        Ok(Flow::Continue)
    })?;
    if !finished && acc.finish.is_none() {
        return Err(ProviderError::Network("the stream ended before the response was complete".into()));
    }
    if !seen {
        return Err(ProviderError::Network("the stream sent no data".into()));
    }
    parse_response(&acc.finish())
}

impl Provider for Chat {
    fn name(&self) -> &str {
        NAME
    }

    fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError> {
        let extra = self.auth.headers()?;
        let headers = http::with_extra(self.bearer()?, &extra);
        let url = format!("{}/chat/completions", self.base);
        let timeout = req.config.request_timeout_s;
        let post = |body: &Value| http::post_json(&url, &headers, body, timeout).and_then(|v| parse_response(&v));
        let mut body = request_body(req);
        add_cache_fields(&self.base, req, &mut body);
        compatible_call(req, body, Some(self.key(req)), |route, body| {
            Attempt::complete(match route {
                Route::Responses => self.responses.complete(req),
                Route::Chat | Route::NoEffort => post(body),
            })
        })
    }

    fn stream(&self, req: &Request<'_>, sink: &mut StreamSink<'_>) -> Result<Response, ProviderError> {
        let extra = self.auth.headers()?;
        let headers = http::with_extra(self.bearer()?, &extra);
        let url = format!("{}/chat/completions", self.base);
        let timeout = req.config.request_timeout_s;
        let mut body = request_body(req);
        add_cache_fields(&self.base, req, &mut body);
        body["stream"] = json!(true);
        body["stream_options"] = json!({"include_usage": true});
        compatible_call(req, body, Some(self.key(req)), |route, body| {
            Attempt::stream(sink, |sink| match route {
                Route::Responses => self.responses.stream(req, sink),
                Route::Chat | Route::NoEffort => read_stream(&url, &headers, body, timeout, sink),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compatibility_decisions_do_not_confuse_transient_or_access_failures_with_missing_responses() {
        let http = |status| ProviderError::Http { status, body: "not the endpoint".into(), retry_after: None };
        for error in [
            ProviderError::Cancelled,
            ProviderError::Network("connection dropped".into()),
            ProviderError::Other("couldn't get the API key: expired".into()),
            ProviderError::Other("couldn't get the headers: failed".into()),
            http(401),
            http(402),
            http(403),
            http(408),
            http(409),
            http(429),
            http(500),
        ] {
            assert_eq!(fallback(Route::Responses, &error, true), None, "{error}");
        }
        assert_eq!(fallback(Route::Responses, &http(404), true), Some(Route::NoEffort));
        // Preserve compatibility with gateways returning a non-Responses payload instead of a status code.
        let parse_error = ProviderError::Other("the response has no output".into());
        assert_eq!(fallback(Route::Responses, &parse_error, true), Some(Route::NoEffort));
        assert_eq!(fallback(Route::NoEffort, &http(404), true), None);
    }

    #[test]
    fn reads_the_cost_the_api_reports() {
        let r = |usage: Value| {
            parse_response(&json!({"choices": [{"message": {"role": "assistant", "content": "hi"}, "finish_reason": "stop"}], "usage": usage}))
                .unwrap()
                .usage
        };
        // OpenRouter: cost, cache reads and writes.
        let u = r(json!({"prompt_tokens": 1000, "completion_tokens": 10, "cost": 0.0123,
            "prompt_tokens_details": {"cached_tokens": 800, "cache_write_tokens": 150}}));
        assert_eq!((u.cached_tokens, u.cache_write_tokens, u.cost_usd), (800, 150, Some(0.0123)));
        // OpenRouter on your own key: the provider's charge is added to OpenRouter's fee.
        let u = r(json!({"prompt_tokens": 10, "completion_tokens": 1, "cost": 0.001, "is_byok": true,
            "cost_details": {"upstream_inference_cost": 0.02}}));
        assert!((u.cost_usd.unwrap() - 0.021).abs() < 1e-12);
        // xAI: ticks of 1e-10 USD.
        let u = r(json!({"prompt_tokens": 10, "completion_tokens": 1, "cost_in_usd_ticks": 158_000_000u64}));
        assert!((u.cost_usd.unwrap() - 0.0158).abs() < 1e-12);
        // DeepSeek's cache hits; no cost reported.
        let u = r(json!({"prompt_tokens": 100, "completion_tokens": 1, "prompt_cache_hit_tokens": 64}));
        assert_eq!((u.cached_tokens, u.cost_usd), (64, None));
    }

    #[test]
    fn groups_calls_and_parses() {
        let items = vec![
            Item::user_text("go"),
            Item::Assistant { text: "Looking.".into() },
            Item::ToolCall { call_id: "a".into(), name: "bash".into(), arguments: "{}".into() },
            Item::ToolCall { call_id: "b".into(), name: "bash".into(), arguments: "{}".into() },
            Item::ToolResult { call_id: "a".into(), output: "1".into(), outcome: None, duration_s: None },
            Item::ToolResult { call_id: "b".into(), output: "2".into(), outcome: None, duration_s: None },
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

    #[test]
    fn knows_the_refusal_of_effort_with_tools() {
        let gateway =
            "error, status code: 400, status: , message: process error: Function tools with reasoning_effort are \
            not supported for gpt-6.1-sol in /v1/chat/completions. To use function tools, use /v1/responses or set \
            reasoning_effort to 'none'.";
        assert!(refuses_effort_with_tools(&ProviderError::Http {
            status: 400,
            body: gateway.into(),
            retry_after: None
        }));
        assert!(refuses_effort_with_tools(&ProviderError::Other(format!(
            "the API reported an error during the stream: {gateway}"
        ))));
        assert!(!refuses_effort_with_tools(&ProviderError::Http {
            status: 500,
            body: gateway.into(),
            retry_after: None
        }));
        assert!(!refuses_effort_with_tools(&ProviderError::Http {
            status: 400,
            body: "context too long".into(),
            retry_after: None
        }));
    }

    #[test]
    fn only_tools_with_an_effort_are_at_risk() {
        let items = vec![Item::user_text("hi")];
        let tools =
            vec![leeway_core::tool::ToolSpec { name: "bash".into(), description: "d".into(), parameters: json!({}) }];
        let at_risk = |effort: Option<&str>, tools: &[leeway_core::tool::ToolSpec], base: &str| {
            let cfg = Config {
                reasoning_effort: effort.map(str::to_string),
                api_base: Some(base.into()),
                ..Config::default()
            };
            let req = Request { system: "sys", items: &items, tools, config: &cfg, session_id: "s" };
            sends_effort_with_tools(&req, &request_body(&req))
        };
        let openai = "https://api.openai.com/v1";
        assert!(at_risk(Some("high"), &tools, openai));
        assert!(!at_risk(Some("high"), &[], openai));
        assert!(!at_risk(None, &tools, openai));
        assert!(!at_risk(Some("none"), &tools, openai));
        // OpenRouter takes its own `reasoning` object with tools.
        assert!(!at_risk(Some("high"), &tools, "https://openrouter.ai/api/v1"));
        let mut b = json!({"reasoning_effort": "high"});
        without_effort(&mut b);
        assert_eq!(b["reasoning_effort"], "none");
    }

    #[test]
    fn effort_uses_each_api_field() {
        let items = vec![Item::user_text("hi")];
        let body = |api_base: Option<&str>| {
            let cfg = Config {
                model: "o4-mini".into(),
                reasoning_effort: Some("low".into()),
                api_base: api_base.map(str::to_string),
                ..Config::default()
            };
            request_body(&Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "s" })
        };
        let b = body(Some("https://api.openai.com/v1"));
        assert_eq!(b["reasoning_effort"], "low");
        let b = body(Some("https://openrouter.ai/api/v1"));
        assert_eq!(b["reasoning"], json!({"effort": "low"}));
        assert!(b.get("reasoning_effort").is_none());
    }

    #[test]
    fn cache_hints_only_where_taken() {
        let items = vec![Item::user_text("hi")];
        let body = |base: &str, model: &str, extra: Option<Value>| {
            let cfg = Config { model: model.into(), request_extra: extra, ..Config::default() };
            let req = Request { system: "sys", items: &items, tools: &[], config: &cfg, session_id: "sess-1" };
            let mut b = request_body(&req);
            add_cache_fields(base, &req, &mut b);
            b
        };
        for base in ["https://api.openai.com/v1", "https://api.x.ai/v1", "https://openrouter.ai/api/v1"] {
            assert_eq!(body(base, "m", None)["prompt_cache_key"], "sess-1", "{base}");
        }
        let b = body("https://openrouter.ai/api/v1", "anthropic/claude-sonnet-4.5", None);
        assert_eq!(b["cache_control"], json!({"type": "ephemeral"}));
        assert!(body("https://openrouter.ai/api/v1", "openai/gpt-5", None).get("cache_control").is_none());
        for base in [
            "https://api.deepseek.com/v1",
            "http://localhost:11434/v1",
            "https://llm.work/v1",
            "https://x.openrouter.ai.evil.example/v1",
        ] {
            let b = body(base, "anthropic/claude", None);
            assert!(b.get("prompt_cache_key").is_none() && b.get("cache_control").is_none(), "{base}");
        }
        let b = body("https://api.openai.com/v1", "m", Some(json!({"prompt_cache_key": "mine"})));
        assert_eq!(b["prompt_cache_key"], "mine");
    }
}
