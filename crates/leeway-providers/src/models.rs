//! Asking provider APIs for their models, and reading the answers.
//!
//! * OpenAI and every OpenAI-compatible API (`GET /models`). Gateways add details in their own fields
//!   (OpenRouter: context length, prices, supported parameters; Groq: context window; Mistral: capabilities;
//!   Together: context length and prices), and [`parse_openai_models`] reads each of them where it is there.
//! * Anthropic (`GET /models`, paged).
//! * Amazon Bedrock (`GET /foundation-models` and `GET /inference-profiles` on the Bedrock control plane).
//!
//! The parsers are pure, so they are tested on recorded answers without a network.

use crate::{cloud, http, sigv4};
use leeway_core::catalog::{self, num, ModelInfo};
use leeway_core::meter::Pricing;
use leeway_core::Config;
use serde_json::Value;

const TIMEOUT_S: u64 = 30;

/// Names of OpenAI models that aren't for chat (embeddings, speech, images...), left out of OpenAI's own list.
const NOT_CHAT: &[&str] = &[
    "embedding",
    "tts",
    "whisper",
    "dall-e",
    "davinci",
    "babbage",
    "moderation",
    "transcribe",
    "realtime",
    "audio",
    "image",
    "sora",
    "search-api",
];

/// Whether an id from OpenAI's own list (which says nothing about what a model does) is a chat model.
pub fn looks_like_chat(id: &str) -> bool {
    let low = id.to_ascii_lowercase();
    !NOT_CHAT.iter().any(|w| low.contains(w))
}

fn u(v: Option<&Value>) -> Option<u64> {
    v.and_then(|x| {
        x.as_u64().or_else(|| x.as_f64().filter(|f| *f >= 1.0).map(|f| f as u64)).or_else(|| x.as_str()?.parse().ok())
    })
    .filter(|n| *n > 0)
}

fn first_u(m: &Value, paths: &[&[&str]]) -> Option<u64> {
    paths.iter().find_map(|p| u(p.iter().try_fold(m, |v, k| v.get(*k))))
}

fn has(list: Option<&Value>, words: &[&str]) -> Option<bool> {
    let a = list?.as_array()?;
    Some(a.iter().filter_map(Value::as_str).any(|s| words.iter().any(|w| s.eq_ignore_ascii_case(w))))
}

fn flag(v: Option<&Value>) -> Option<bool> {
    v.and_then(Value::as_bool)
}

/// Prices as an OpenAI-compatible list gives them: OpenRouter's `pricing.prompt` / `completion` are USD per token
/// (as strings); Together's `pricing.input` / `output` are USD per million tokens.
fn pricing(p: &Value) -> Option<Pricing> {
    if let (Some(i), Some(o)) = (p.get("prompt").and_then(num), p.get("completion").and_then(num)) {
        if i == 0.0 && o == 0.0 && p.get("prompt").and_then(Value::as_str) == Some("-1") {
            return None;
        }
        return Some(Pricing {
            input: i,
            cached_input: p.get("input_cache_read").and_then(num).unwrap_or(i),
            cache_write: p.get("input_cache_write").and_then(num),
            output: o,
            long: None,
            long_above: None,
        });
    }
    if let (Some(i), Some(o)) = (p.get("input").and_then(num), p.get("output").and_then(num)) {
        return Some(Pricing {
            input: i / 1e6,
            cached_input: p.get("cached_input").and_then(num).unwrap_or(i) / 1e6,
            cache_write: None,
            output: o / 1e6,
            long: None,
            long_above: None,
        });
    }
    None
}

/// One model from an OpenAI-compatible list, with whatever details the API adds.
pub fn parse_openai_model(m: &Value) -> Option<ModelInfo> {
    let raw = m.get("id").and_then(Value::as_str)?.trim();
    // Gemini's compatible endpoint names models `models/gemini-...`; requests take the bare name.
    let id = raw.strip_prefix("models/").unwrap_or(raw);
    if id.is_empty() {
        return None;
    }
    let mut info = ModelInfo::new(id);
    info.name = m
        .get("name")
        .or_else(|| m.get("display_name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty() && *n != raw)
        .map(str::to_string);
    info.description = m.get("description").and_then(Value::as_str).map(|d| d.trim().chars().take(600).collect());
    info.description = info.description.filter(|d: &String| !d.is_empty());
    info.context_window = first_u(
        m,
        &[
            &["context_length"],
            &["context_window"],
            &["max_context_length"],
            &["max_model_len"],
            &["max_input_tokens"],
            &["top_provider", "context_length"],
        ],
    );
    info.max_output_tokens = first_u(
        m,
        &[
            &["top_provider", "max_completion_tokens"],
            &["max_completion_tokens"],
            &["max_output_tokens"],
            &["max_tokens"],
        ],
    );
    let params = m.get("supported_parameters");
    let caps = m.get("capabilities");
    info.reasoning = has(params, &["reasoning", "include_reasoning", "reasoning_effort"])
        .or_else(|| flag(caps.and_then(|c| c.get("reasoning"))))
        .or_else(|| flag(m.get("supports_reasoning")));
    info.tools = has(params, &["tools", "tool_choice"])
        .or_else(|| flag(caps.and_then(|c| c.get("function_calling"))))
        .or_else(|| flag(m.get("supports_tools")));
    info.vision = has(m.get("architecture").and_then(|a| a.get("input_modalities")), &["image"])
        .or_else(|| flag(caps.and_then(|c| c.get("vision"))))
        .or_else(|| flag(m.get("supports_image_input")));
    if let Some(r) = m.get("reasoning").filter(|r| r.is_object()) {
        openrouter_reasoning(&mut info, r);
    }
    info.pricing = m.get("pricing").and_then(pricing);
    info.created = m.get("created").and_then(Value::as_i64).filter(|c| *c > 0);
    Some(info)
}

/// OpenRouter's `reasoning` on a model: `{"supported_efforts": [..] | null, "default_effort", "supports_max_tokens",
/// "mandatory"}`. A null list takes every level; with no list, a model that takes a token budget gets the common
/// levels (OpenRouter turns a level into a budget), and one that takes neither gets none.
fn openrouter_reasoning(info: &mut ModelInfo, r: &Value) {
    info.reasoning = Some(true);
    let mut levels: Vec<String> = match r.get("supported_efforts") {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        Some(Value::Null) => catalog::EFFORT_LEVELS.iter().map(|l| l.to_string()).collect(),
        _ if r.get("supports_max_tokens").and_then(Value::as_bool) == Some(true) => {
            catalog::COMMON_EFFORTS.iter().map(|l| l.to_string()).collect()
        }
        _ => vec![],
    };
    if r.get("mandatory").and_then(Value::as_bool) == Some(true) {
        levels.retain(|l| l != "none");
    }
    levels.sort_by_key(|l| catalog::EFFORT_LEVELS.iter().position(|x| x == l).unwrap_or(usize::MAX));
    levels.dedup();
    info.efforts = Some(levels);
    info.default_effort = r.get("default_effort").and_then(Value::as_str).map(str::to_string);
}

/// An OpenAI-compatible model list: `{"data": [...]}`, or a bare list (Together). Models a gateway marks as
/// something other than chat (embeddings, images, audio...) or as inactive are left out. OpenAI's own list says
/// nothing about what a model does: a name that isn't a chat model's is kept when it names speech, pictures or
/// video, with what it takes in and makes, and left out otherwise.
pub fn parse_openai_models(v: &Value, openai_names: bool) -> Vec<ModelInfo> {
    let list = v.get("data").and_then(Value::as_array).or_else(|| v.as_array());
    let mut out = vec![];
    for m in list.into_iter().flatten() {
        let kind = m.get("type").and_then(Value::as_str).unwrap_or("chat");
        if !matches!(kind, "chat" | "language" | "model" | "code" | "llm" | "base") {
            continue;
        }
        if m.get("active").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        if let Some(outs) = m.get("architecture").and_then(|a| a.get("output_modalities")).and_then(Value::as_array) {
            if !outs.iter().any(|o| o.as_str() == Some("text")) {
                continue;
            }
        }
        if m.get("capabilities").and_then(|c| c.get("completion_chat")).and_then(Value::as_bool) == Some(false) {
            continue;
        }
        if let Some(mut info) = parse_openai_model(m) {
            if openai_names && !looks_like_chat(&info.id) {
                // OpenAI's own speech, picture and video models are listed with what they do; the rest are left out.
                match crate::media::tag(crate::media::Protocol::OpenAi, &info.id) {
                    Some(t) => {
                        info.input = t.input;
                        info.output = t.output;
                    }
                    None => continue,
                }
            }
            if !out.iter().any(|x: &ModelInfo| x.id == info.id) {
                out.push(info);
            }
        }
    }
    out
}

/// Anthropic's `{"data": [{"id", "display_name", "created_at", ...}]}`, with token limits and capabilities where
/// the answer has them.
pub fn parse_anthropic_models(v: &Value) -> Vec<ModelInfo> {
    let mut out = vec![];
    for m in v.get("data").and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = m.get("id").and_then(Value::as_str) else { continue };
        let mut info = ModelInfo::new(id);
        info.name = m.get("display_name").and_then(Value::as_str).map(str::to_string);
        info.context_window = first_u(m, &[&["max_input_tokens"], &["context_window"]]);
        info.max_output_tokens = first_u(m, &[&["max_tokens"], &["max_output_tokens"]]);
        if let Some(c) = m.get("capabilities") {
            let yes = |k: &str| {
                c.get(k).map(|x| {
                    x.as_bool().unwrap_or_else(|| x.get("supported").and_then(Value::as_bool).unwrap_or(false))
                })
            };
            info.reasoning = yes("thinking").or_else(|| yes("extended_thinking"));
            // `effort: {"supported", "low": {"supported"}, ..}`; a model that thinks without it takes a budget.
            if let Some(e) = c.get("effort").filter(|e| e.is_object()) {
                let levels: Vec<String> = catalog::EFFORT_LEVELS
                    .iter()
                    .filter(|l| e.get(**l).and_then(|x| x.get("supported")).and_then(Value::as_bool) == Some(true))
                    .map(|l| l.to_string())
                    .collect();
                if e.get("supported").and_then(Value::as_bool) == Some(true) && !levels.is_empty() {
                    info.efforts = Some(levels);
                } else if info.reasoning == Some(true) {
                    info.efforts = Some(catalog::COMMON_EFFORTS.iter().map(|l| l.to_string()).collect());
                } else {
                    info.efforts = Some(vec![]);
                }
            }
            info.vision = yes("image_input").or_else(|| yes("vision"));
            info.tools = yes("tool_use").or_else(|| yes("tools"));
        }
        info.created = m.get("created_at").and_then(Value::as_str).and_then(rfc3339_secs);
        out.push(info);
    }
    out
}

/// `2025-02-19T00:00:00Z` as Unix seconds (the date and time only; offsets other than Z are read as UTC).
pub fn rfc3339_secs(s: &str) -> Option<i64> {
    let (date, time) = s.split_once('T').unwrap_or((s, "00:00:00"));
    let mut d = date.split('-').map(|x| x.parse::<i64>().ok());
    let (y, m, dd) = (d.next()??, d.next()??, d.next()??);
    let t: Vec<i64> = time.get(..8).unwrap_or("00:00:00").split(':').filter_map(|x| x.parse().ok()).collect();
    // Days from 1970-01-01 (Howard Hinnant's civil-from-days, reversed).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + dd - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(
        days * 86_400
            + t.first().copied().unwrap_or(0) * 3600
            + t.get(1).copied().unwrap_or(0) * 60
            + t.get(2).copied().unwrap_or(0),
    )
}

/// Bedrock's foundation models that answer in text, and its inference profiles (the `global.`/`us.` ids most
/// models are called through).
pub fn parse_bedrock_models(foundation: &Value, profiles: Option<&Value>) -> Vec<ModelInfo> {
    let mut out: Vec<ModelInfo> = vec![];
    for p in profiles.and_then(|p| p.get("inferenceProfileSummaries")).and_then(Value::as_array).into_iter().flatten() {
        if p.get("status").and_then(Value::as_str).is_some_and(|s| s != "ACTIVE") {
            continue;
        }
        let Some(id) = p.get("inferenceProfileId").and_then(Value::as_str) else { continue };
        let mut info = ModelInfo::new(id);
        info.name = p.get("inferenceProfileName").and_then(Value::as_str).map(str::to_string);
        info.description = p.get("description").and_then(Value::as_str).map(str::to_string).filter(|d| !d.is_empty());
        out.push(info);
    }
    for m in foundation.get("modelSummaries").and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = m.get("modelId").and_then(Value::as_str) else { continue };
        let modes = |k: &str| {
            m.get(k)
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>())
        };
        if !modes("outputModalities").unwrap_or_default().iter().any(|o| o == "TEXT") {
            continue;
        }
        // A model only reachable through an inference profile is listed under its profiles.
        let types = modes("inferenceTypesSupported").unwrap_or_default();
        if !types.is_empty() && !types.iter().any(|t| t == "ON_DEMAND") {
            continue;
        }
        if m.get("modelLifecycle").and_then(|l| l.get("status")).and_then(Value::as_str) == Some("LEGACY") {
            continue;
        }
        let mut info = ModelInfo::new(id);
        let provider = m.get("providerName").and_then(Value::as_str).unwrap_or("");
        info.name = m.get("modelName").and_then(Value::as_str).map(|n| {
            if provider.is_empty() {
                n.to_string()
            } else {
                format!("{provider} {n}")
            }
        });
        info.vision = modes("inputModalities").map(|i| i.iter().any(|x| x == "IMAGE"));
        if !out.iter().any(|x| x.id == info.id) {
            out.push(info);
        }
    }
    out
}

fn bearer(key: Option<String>) -> Vec<(&'static str, String)> {
    key.map(|k| vec![("Authorization", format!("Bearer {k}"))]).unwrap_or_default()
}

fn get(url: &str, headers: &[(&str, String)]) -> Result<Value, String> {
    http::get_json(url, headers, TIMEOUT_S).map_err(|e| e.to_string())
}

/// models.dev's public catalog of models: prices, context windows and abilities, no key needed. `LEEWAY_MODELS_DEV_URL`
/// points Leeway at a copy (a company mirror, say); `off` stops it asking.
pub const MODELS_DEV_URL: &str = "https://models.dev/api.json";

// When the catalog was last asked for and didn't come, so an offline computer isn't asked again for a while.
static MODELS_DEV_FAILED: std::sync::Mutex<f64> = std::sync::Mutex::new(0.0);

/// Fetch models.dev's catalog when the cached one is a day old, or now with `force`. A failure keeps the cached copy,
/// and isn't retried for ten minutes unless forced.
pub fn refresh_models_dev(force: bool) -> Result<(), String> {
    let url = std::env::var("LEEWAY_MODELS_DEV_URL")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| MODELS_DEV_URL.into());
    if url.trim() == "off" {
        return Ok(());
    }
    let now = leeway_core::util::now();
    let fresh = catalog::models_dev_fetched_at().is_some_and(|at| catalog::fresh(at, now));
    let failed = *MODELS_DEV_FAILED.lock().unwrap_or_else(|e| e.into_inner());
    if !force && (fresh || now - failed < 600.0) {
        return Ok(());
    }
    let got = http::get_json(&url, &[], 15)
        .map_err(|e| e.to_string())
        .and_then(|v| catalog::write_models_dev(&v, now).map_err(|e| e.to_string()));
    if got.is_err() {
        *MODELS_DEV_FAILED.lock().unwrap_or_else(|e| e.into_inner()) = now;
    }
    got
}

/// The address a provider's model list is asked for: its own `models_url` when it has one, else `base` + `/models`.
fn list_url(config: &Config, base: &str) -> String {
    match config.models_url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        Some(u) => u.trim_end_matches('/').to_string(),
        None => format!("{base}/models"),
    }
}

/// An OpenAI-compatible API's models. `default_base` and `default_key_env` are the provider's own.
pub fn list_openai(config: &Config, default_base: &str, default_key_env: &str) -> Result<Vec<ModelInfo>, String> {
    let base = http::base_url(config.api_base.as_ref(), default_base);
    let auth = crate::helper::Auth::new(config, config.api_key_env.as_deref().unwrap_or(default_key_env));
    let key = auth.key().map_err(|e| e.to_string())?;
    let extra = auth.headers().map_err(|e| e.to_string())?;
    let headers = http::with_extra(bearer(key), &extra);
    let openai = base.contains("api.openai.com");
    let mut list: Vec<ModelInfo> = vec![];
    let first = list_url(config, &base);
    let mut url = first.clone();
    // OpenRouter's list comes in pages (`links.next`); other APIs answer with one.
    for _ in 0..20 {
        let v = get(&url, &headers)?;
        let before = list.len();
        for m in parse_openai_models(&v, openai) {
            if !list.iter().any(|x| x.id == m.id) {
                list.push(m);
            }
        }
        match v.pointer("/links/next").and_then(Value::as_str).and_then(|n| next_page(&first, n)) {
            Some(n) if list.len() > before && n != url => url = n,
            _ => break,
        }
    }
    if list.is_empty() {
        return Err("the API listed no chat models".into());
    }
    Ok(list)
}

/// The address of a list's next page, from `links.next`: a path on the list's own host, a query for the same list,
/// or a whole address on that host. None for anything that points elsewhere. `list` is the first page's address.
fn next_page(list: &str, next: &str) -> Option<String> {
    let next = next.trim();
    let list = list.split('?').next().unwrap_or(list);
    let origin_end =
        list.find("://").map(|i| i + 3).and_then(|i| list[i..].find('/').map(|j| i + j)).unwrap_or(list.len());
    let origin = &list[..origin_end];
    if next.is_empty() {
        None
    } else if let Some(q) = next.strip_prefix('?') {
        Some(format!("{list}?{q}"))
    } else if next.starts_with('/') && !next.starts_with("//") {
        Some(format!("{origin}{next}"))
    } else if next.starts_with(&format!("{origin}/")) {
        Some(next.to_string())
    } else {
        None
    }
}

/// Anthropic's models, every page.
pub fn list_anthropic(config: &Config) -> Result<Vec<ModelInfo>, String> {
    let base = http::base_url(config.api_base.as_ref(), crate::anthropic::DEFAULT_BASE);
    let env = config.api_key_env.as_deref().unwrap_or("ANTHROPIC_API_KEY");
    let auth = crate::helper::Auth::new(config, env);
    let extra = auth.headers().map_err(|e| e.to_string())?;
    let mut headers = vec![("anthropic-version", "2023-06-01".to_string())];
    match auth.key().map_err(|e| e.to_string())? {
        Some(key) => headers.insert(0, ("x-api-key", key)),
        None if extra.is_empty() => return Err(format!("{env} is not set")),
        None => {}
    }
    let headers = http::with_extra(headers, &extra);
    let list = list_url(config, &base);
    let sep = if list.contains('?') { '&' } else { '?' };
    let mut out = vec![];
    let mut after: Option<String> = None;
    for _ in 0..20 {
        let url = match &after {
            Some(a) => format!("{list}{sep}limit=1000&after_id={}", sigv4::uri_encode(a)),
            None => format!("{list}{sep}limit=1000"),
        };
        let v = get(&url, &headers)?;
        out.extend(parse_anthropic_models(&v));
        match (v.get("has_more").and_then(Value::as_bool), v.get("last_id").and_then(Value::as_str)) {
            (Some(true), Some(last)) => after = Some(last.to_string()),
            _ => break,
        }
    }
    Ok(out)
}

/// Bedrock's models in the configured region, signed with the same credentials as model calls.
pub fn list_bedrock(config: &Config) -> Result<Vec<ModelInfo>, String> {
    let region = cloud::aws_region(config);
    let host = format!("bedrock.{region}.amazonaws.com");
    let key_env = cloud::setting(config, "bedrock", "api_key_env", &[])
        .or_else(|| config.api_key_env.clone())
        .unwrap_or_else(|| "AWS_BEARER_TOKEN_BEDROCK".into());
    let key = crate::helper::Auth::new(config, key_env).key().map_err(|e| e.to_string())?;
    let creds = if key.is_none() { Some(cloud::aws_creds(config)?.0) } else { None };
    let fetch = |path: &str, query: &str| -> Result<Value, String> {
        let url = format!("https://{host}{path}?{query}");
        let headers: Vec<(String, String)> = match (&key, &creds) {
            (Some(k), _) => vec![("Authorization".into(), format!("Bearer {k}"))],
            (None, Some(c)) => sigv4::sign(
                c,
                &region,
                "bedrock",
                "GET",
                path,
                query,
                &[("host", host.clone())],
                b"",
                cloud::now_secs(),
            ),
            (None, None) => vec![],
        };
        let h: Vec<(&str, String)> = headers.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        get(&url, &h)
    };
    let foundation = fetch("/foundation-models", "byOutputModality=TEXT")?;
    let profiles = fetch("/inference-profiles", "maxResults=1000&typeEquals=SYSTEM_DEFINED").ok();
    Ok(parse_bedrock_models(&foundation, profiles.as_ref()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn openai_list_keeps_chat_and_media_models() {
        let v = json!({"object": "list", "data": [
            {"id": "gpt-6-astra", "object": "model", "created": 1790000000, "owned_by": "openai"},
            {"id": "text-embedding-3-large", "object": "model", "created": 1, "owned_by": "system"},
            {"id": "gpt-6-luna-tts", "object": "model", "created": 2, "owned_by": "system"},
            {"id": "gpt-6-sol", "object": "model", "created": 1780000000, "owned_by": "openai"}
        ]});
        let list = parse_openai_models(&v, true);
        let chat: Vec<&str> = list.iter().filter(|m| m.is_chat()).map(|m| m.id.as_str()).collect();
        assert_eq!(chat, ["gpt-6-astra", "gpt-6-sol"]);
        // A speech model is listed with what it does; an embedding model isn't listed.
        let tts = list.iter().find(|m| m.id == "gpt-6-luna-tts").unwrap();
        assert_eq!((tts.input.clone().unwrap(), tts.output.as_deref()), (vec!["text".to_string()], Some("speech")));
        assert_eq!(list.len(), 3);
        // Another API's list isn't filtered by name.
        assert_eq!(parse_openai_models(&v, false).len(), 4);
    }

    #[test]
    fn next_pages_stay_on_the_api_host() {
        let base = "https://openrouter.ai/api/v1/models";
        assert_eq!(
            next_page(base, "/api/v1/models?offset=500").as_deref(),
            Some("https://openrouter.ai/api/v1/models?offset=500")
        );
        assert_eq!(next_page(base, "?offset=500").as_deref(), Some("https://openrouter.ai/api/v1/models?offset=500"));
        assert_eq!(
            next_page(base, "https://openrouter.ai/api/v1/models?offset=2").as_deref(),
            Some("https://openrouter.ai/api/v1/models?offset=2")
        );
        assert_eq!(next_page(base, "https://example.com/models"), None);
        assert_eq!(next_page(base, "//example.com/models"), None);
        assert_eq!(next_page(base, ""), None);
        // A list at its own address pages from there, on its own host.
        let own = "https://catalog.example.com/llm/list?kind=chat";
        assert_eq!(next_page(own, "?page=2").as_deref(), Some("https://catalog.example.com/llm/list?page=2"));
        assert_eq!(next_page(own, "/llm/list?page=3").as_deref(), Some("https://catalog.example.com/llm/list?page=3"));
        assert_eq!(next_page(own, "https://openrouter.ai/api/v1/models"), None);
    }

    #[test]
    fn the_list_address_can_be_its_own() {
        let mut c = Config::default();
        assert_eq!(list_url(&c, "https://llm.example.com/v1"), "https://llm.example.com/v1/models");
        c.models_url = Some(" https://catalog.example.com/v2/models/ ".into());
        assert_eq!(list_url(&c, "https://llm.example.com/v1"), "https://catalog.example.com/v2/models");
        c.models_url = Some("  ".into());
        assert_eq!(list_url(&c, "https://llm.example.com/v1"), "https://llm.example.com/v1/models");
    }

    #[test]
    fn openrouter_details_are_read() {
        let v = json!({"data": [{
            "id": "anthropic/claude-opus-5-5", "name": "Anthropic: Claude Opus 5.5", "created": 1790000000,
            "description": "Anthropic's most capable model.", "context_length": 1000000,
            "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]},
            "pricing": {"prompt": "0.000004", "completion": "0.00002", "input_cache_read": "0.0000002"},
            "top_provider": {"context_length": 1000000, "max_completion_tokens": 128000},
            "supported_parameters": ["tools", "tool_choice", "reasoning", "include_reasoning", "max_tokens"]
        }, {
            "id": "some/image-maker", "architecture": {"input_modalities": ["text"], "output_modalities": ["image"]}
        }]});
        let list = parse_openai_models(&v, false);
        assert_eq!(list.len(), 1);
        let m = &list[0];
        assert_eq!(m.name.as_deref(), Some("Anthropic: Claude Opus 5.5"));
        assert_eq!((m.context_window, m.max_output_tokens), (Some(1_000_000), Some(128_000)));
        assert_eq!((m.reasoning, m.tools, m.vision), (Some(true), Some(true), Some(true)));
        let p = m.pricing.as_ref().unwrap();
        assert!(
            (p.input - 4e-6).abs() < 1e-15 && (p.cached_input - 2e-7).abs() < 1e-15 && (p.output - 2e-5).abs() < 1e-15
        );
    }

    #[test]
    fn other_gateways_fields_are_read() {
        // Groq
        let g = parse_openai_models(
            &json!({"data": [{"id": "llama-x", "context_window": 131072, "max_completion_tokens": 32768, "active": true},
                                                     {"id": "old", "active": false}]}),
            false,
        );
        assert_eq!((g.len(), g[0].context_window, g[0].max_output_tokens), (1, Some(131_072), Some(32_768)));
        // Mistral
        let m = parse_openai_models(
            &json!({"data": [
                {"id": "mistral-large-latest", "max_context_length": 131072, "capabilities": {"completion_chat": true, "function_calling": true, "vision": false}},
                {"id": "mistral-embed", "capabilities": {"completion_chat": false}}
            ]}),
            false,
        );
        assert_eq!((m.len(), m[0].tools, m[0].vision), (1, Some(true), Some(false)));
        // Together: a bare list, prices per million, and a type
        let t = parse_openai_models(
            &json!([
                {"id": "meta/llama", "type": "chat", "context_length": 8192, "pricing": {"input": 0.88, "output": 0.88}},
                {"id": "bge", "type": "embedding"}
            ]),
            false,
        );
        assert_eq!(t.len(), 1);
        assert!((t[0].pricing.as_ref().unwrap().input - 0.88e-6).abs() < 1e-15);
        // Gemini's compatible endpoint
        let gm = parse_openai_models(
            &json!({"data": [{"id": "models/gemini-2.5-pro", "object": "model", "owned_by": "google"}]}),
            false,
        );
        assert_eq!(gm[0].id, "gemini-2.5-pro");
    }

    #[test]
    fn anthropic_list_is_read() {
        let v = json!({"data": [
            {"type": "model", "id": "claude-opus-5-5", "display_name": "Claude Opus 5.5", "created_at": "2026-11-24T00:00:00Z",
             "max_input_tokens": 1000000, "max_tokens": 128000,
             "capabilities": {"thinking": {"supported": true}, "image_input": {"supported": true}}},
            {"type": "model", "id": "claude-haiku-4-5", "display_name": "Claude Haiku 4.5", "created_at": "2025-10-01T00:00:00Z"}
        ], "has_more": false, "first_id": "claude-opus-5-5", "last_id": "claude-haiku-4-5"});
        let list = parse_anthropic_models(&v);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].context_window, Some(1_000_000));
        assert_eq!((list[0].reasoning, list[0].vision), (Some(true), Some(true)));
        assert_eq!(list[1].reasoning, None);
        assert!(list[0].created.unwrap() > list[1].created.unwrap());
        assert_eq!(rfc3339_secs("1970-01-02T00:00:01Z"), Some(86_401));
        assert_eq!(rfc3339_secs("2000-03-01T00:00:00Z"), Some(951_868_800));
    }

    #[test]
    fn bedrock_lists_profiles_and_on_demand_text_models() {
        let foundation = json!({"modelSummaries": [
            {"modelId": "amazon.nova-pro-v1:0", "modelName": "Nova Pro", "providerName": "Amazon",
             "inputModalities": ["TEXT", "IMAGE"], "outputModalities": ["TEXT"], "inferenceTypesSupported": ["ON_DEMAND"]},
            {"modelId": "anthropic.claude-opus-5-5", "modelName": "Claude Opus 5.5", "providerName": "Anthropic",
             "outputModalities": ["TEXT"], "inferenceTypesSupported": ["INFERENCE_PROFILE"]},
            {"modelId": "amazon.titan-embed", "outputModalities": ["EMBEDDING"], "inferenceTypesSupported": ["ON_DEMAND"]}
        ]});
        let profiles = json!({"inferenceProfileSummaries": [
            {"inferenceProfileId": "global.anthropic.claude-opus-5-5", "inferenceProfileName": "Global Claude Opus 5.5", "status": "ACTIVE"}
        ]});
        let list = parse_bedrock_models(&foundation, Some(&profiles));
        let ids: Vec<&str> = list.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["global.anthropic.claude-opus-5-5", "amazon.nova-pro-v1:0"]);
        assert_eq!(list[1].name.as_deref(), Some("Amazon Nova Pro"));
        assert_eq!(list[1].vision, Some(true));
    }

    #[test]
    fn reads_each_models_effort_levels() {
        let m = parse_openai_model(&json!({"id": "openai/gpt-6-sol", "reasoning":
            {"supported_efforts": ["high", "low", "medium", "none"], "default_effort": "medium", "mandatory": true}}))
        .unwrap();
        assert_eq!(m.efforts.as_deref(), Some(&["low".to_string(), "medium".into(), "high".into()][..]));
        assert_eq!(m.default_effort.as_deref(), Some("medium"));
        assert_eq!(m.reasoning, Some(true));
        // null means every level; a budget-only model gets the common three.
        let m = parse_openai_model(&json!({"id": "x/all", "reasoning": {"supported_efforts": null}})).unwrap();
        assert_eq!(m.efforts.as_ref().unwrap().len(), leeway_core::catalog::EFFORT_LEVELS.len());
        let m = parse_openai_model(&json!({"id": "x/budget", "reasoning": {"supports_max_tokens": true}})).unwrap();
        assert_eq!(m.efforts.as_deref().unwrap(), leeway_core::catalog::COMMON_EFFORTS);

        let list = parse_anthropic_models(&json!({"data": [
            {"id": "claude-next", "capabilities": {"effort": {"supported": true,
                "low": {"supported": true}, "medium": {"supported": true}, "high": {"supported": true},
                "xhigh": {"supported": false}, "max": {"supported": true}}}},
            {"id": "claude-old", "capabilities": {"effort": {"supported": false}, "thinking": {"supported": true}}}
        ]}));
        assert_eq!(list[0].efforts.as_deref().unwrap(), ["low", "medium", "high", "max"]);
        assert_eq!(list[1].efforts.as_deref().unwrap(), leeway_core::catalog::COMMON_EFFORTS);
    }
}
