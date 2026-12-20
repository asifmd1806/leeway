//! Google Cloud Vertex AI, signed in with Google credentials (`gcloud auth application-default login`, a service
//! account key, or the metadata server on Google Cloud), or with the access token a key command prints.
//!
//! Claude models (`claude-…`) go through Vertex's Anthropic endpoint, which takes the Messages API body. Other models,
//! such as Gemini, go through Vertex's OpenAI-compatible Chat Completions endpoint.
//!
//! Settings: `"vertex": {"project": "my-project", "region": "global"}` in config.json, or GOOGLE_CLOUD_PROJECT and
//! CLOUD_ML_REGION (or GOOGLE_CLOUD_LOCATION).

use crate::cloud::{self, TokenCache};
use crate::{anthropic, chat, http};
use leeway_core::provider::{Provider, ProviderError, Request, Response, StreamSink};
use leeway_core::Config;
use serde_json::{json, Value};

pub const NAME: &str = "vertex";
pub const DEFAULT_MODEL: &str = "claude-opus-5-5";
pub const DEFAULT_REGION: &str = "global";

pub struct Vertex {
    /// `https://HOST/v1/projects/P/locations/R`, or an error to report when a call is made.
    location: Result<String, String>,
    tokens: TokenCache,
    auth: crate::helper::Auth,
}

/// The Vertex AI host for a region.
pub fn host(region: &str) -> String {
    match region {
        "global" => "aiplatform.googleapis.com".into(),
        "us" | "eu" => format!("aiplatform.{region}.rep.googleapis.com"),
        r => format!("{r}-aiplatform.googleapis.com"),
    }
}

/// Whether the model is served through the Anthropic endpoint.
pub fn is_claude(model: &str) -> bool {
    model.trim_start_matches("anthropic/").starts_with("claude")
}

/// The Messages API body as Vertex takes it: no `model`, and Vertex's `anthropic_version`.
pub fn claude_body(req: &Request<'_>) -> Value {
    let mut body = anthropic::request_body(req);
    if let Some(o) = body.as_object_mut() {
        o.remove("model");
        o.entry("anthropic_version").or_insert(json!("vertex-2023-10-16"));
    }
    body
}

/// The Chat Completions body for Vertex's OpenAI-compatible endpoint, which names models `publisher/model`.
pub fn chat_body(req: &Request<'_>) -> Value {
    let mut body = chat::request_body(req);
    let m = &req.config.model;
    body["model"] = json!(if m.contains('/') { m.clone() } else { format!("google/{m}") });
    body
}

impl Vertex {
    pub fn new(c: &Config) -> Vertex {
        let region =
            cloud::setting(c, "vertex", "region", &["CLOUD_ML_REGION", "GOOGLE_CLOUD_LOCATION", "GOOGLE_CLOUD_REGION"])
                .unwrap_or_else(|| DEFAULT_REGION.into());
        let location = match cloud::google_project(c) {
            Some(p) => {
                let base = http::base_url(c.api_base.as_ref(), &format!("https://{}", host(&region)));
                Ok(format!("{base}/v1/projects/{p}/locations/{region}"))
            }
            None => Err(
                "no Google Cloud project: set \"vertex\": {\"project\": …} in config.json, set GOOGLE_CLOUD_PROJECT, \
                         or run `gcloud config set project …`"
                    .into(),
            ),
        };
        Vertex { location, tokens: TokenCache::default(), auth: crate::helper::Auth::new(c, "") }
    }

    fn location(&self) -> Result<&str, ProviderError> {
        self.location.as_deref().map_err(|e| ProviderError::Other(e.clone()))
    }

    fn claude_url(&self, model: &str, stream: bool) -> Result<String, ProviderError> {
        let verb = if stream { "streamRawPredict" } else { "rawPredict" };
        Ok(format!(
            "{}/publishers/anthropic/models/{}:{verb}",
            self.location()?,
            model.trim_start_matches("anthropic/")
        ))
    }

    fn chat_url(&self) -> Result<String, ProviderError> {
        Ok(format!("{}/endpoints/openapi/chat/completions", self.location()?))
    }

    /// Call with the access token the key command prints, else with Google credentials, and the extra headers.
    fn call<T>(&self, mut f: impl FnMut(&[(&str, String)]) -> Result<T, ProviderError>) -> Result<T, ProviderError> {
        let extra = self.auth.headers()?;
        match self.auth.key()?.filter(|_| self.auth.key_from_command()) {
            Some(t) => f(&http::with_extra(vec![("Authorization", format!("Bearer {t}"))], &extra)),
            None => self.tokens.with(cloud::google_token, |t| {
                f(&http::with_extra(vec![("Authorization", format!("Bearer {t}"))], &extra))
            }),
        }
    }
}

impl Provider for Vertex {
    fn name(&self) -> &str {
        NAME
    }

    fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError> {
        let timeout = req.config.request_timeout_s;
        if is_claude(&req.config.model) {
            let (url, body) = (self.claude_url(&req.config.model, false)?, claude_body(req));
            let v = self.call(|h| http::post_json(&url, h, &body, timeout))?;
            anthropic::parse_response(&v)
        } else {
            let (url, body) = (self.chat_url()?, chat_body(req));
            let v = self.call(|h| http::post_json(&url, h, &body, timeout))?;
            chat::parse_response(&v)
        }
    }

    fn stream(&self, req: &Request<'_>, sink: &mut StreamSink<'_>) -> Result<Response, ProviderError> {
        let timeout = req.config.request_timeout_s;
        if is_claude(&req.config.model) {
            let url = self.claude_url(&req.config.model, true)?;
            let mut body = claude_body(req);
            body["stream"] = json!(true);
            self.call(|h| anthropic::read_stream(&url, h, &body, timeout, sink))
        } else {
            let url = self.chat_url()?;
            let mut body = chat_body(req);
            body["stream"] = json!(true);
            body["stream_options"] = json!({"include_usage": true});
            self.call(|h| chat::read_stream(&url, h, &body, timeout, sink))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leeway_core::item::Item;

    #[test]
    fn hosts_and_bodies() {
        assert_eq!(host("global"), "aiplatform.googleapis.com");
        assert_eq!(host("eu"), "aiplatform.eu.rep.googleapis.com");
        assert_eq!(host("us-east5"), "us-east5-aiplatform.googleapis.com");
        let items = vec![Item::user_text("hi")];
        let config = Config { model: "claude-opus-5-5".into(), ..Default::default() };
        let req = Request { system: "s", items: &items, tools: &[], config: &config, session_id: "x" };
        let b = claude_body(&req);
        assert!(b.get("model").is_none());
        assert_eq!(b["anthropic_version"], "vertex-2023-10-16");
        let config = Config { model: "gemini-3-pro".into(), ..Default::default() };
        let req = Request { system: "s", items: &items, tools: &[], config: &config, session_id: "x" };
        assert_eq!(chat_body(&req)["model"], "google/gemini-3-pro");
        assert!(is_claude("anthropic/claude-x") && !is_claude("gemini-3-pro"));
    }
}
