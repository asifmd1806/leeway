//! Azure OpenAI (Azure AI Foundry), through its v1 API. The model is the name of a deployment.
//!
//! Sign-in is an API key (AZURE_OPENAI_API_KEY, sent as `api-key`) or, without one, a Microsoft Entra ID token from a
//! service principal (AZURE_TENANT_ID, AZURE_CLIENT_ID, AZURE_CLIENT_SECRET) or the Azure CLI (`az login`). A key
//! command's output is sent as `api-key`, or as a bearer token when it is one.
//!
//! Settings: `"azure": {"endpoint": "https://NAME.openai.azure.com", "api": "responses"}` in config.json, or
//! AZURE_OPENAI_ENDPOINT. `api` is `responses` (the default) or `chat`.

use crate::cloud::{self, TokenCache};
use crate::{chat, http, responses};
use leeway_core::provider::{Provider, ProviderError, Request, Response, StreamSink};
use leeway_core::Config;
use serde_json::json;

pub const NAME: &str = "azure-openai";
pub const DEFAULT_MODEL: &str = "gpt-6-astra";

pub struct Azure {
    base: Option<String>,
    chat: bool,
    auth: crate::helper::Auth,
    tokens: TokenCache,
}

/// The v1 base URL for an Azure endpoint, whether or not it already ends with `/openai/v1`.
pub fn v1_base(endpoint: &str) -> String {
    let e = endpoint.trim().trim_end_matches('/');
    let e = e.strip_suffix("/openai/v1").or_else(|| e.strip_suffix("/openai")).unwrap_or(e);
    format!("{e}/openai/v1")
}

impl Azure {
    pub fn new(c: &Config) -> Azure {
        let endpoint =
            c.api_base.clone().or_else(|| cloud::setting(c, "azure", "endpoint", &["AZURE_OPENAI_ENDPOINT"]));
        let api = cloud::setting(c, "azure", "api", &[]).unwrap_or_default();
        let key_env = cloud::setting(c, "azure", "api_key_env", &[])
            .or_else(|| c.api_key_env.clone())
            .unwrap_or_else(|| "AZURE_OPENAI_API_KEY".into());
        Azure {
            base: endpoint.map(|e| v1_base(&e)),
            chat: api == "chat",
            auth: crate::helper::Auth::new(c, key_env),
            tokens: TokenCache::default(),
        }
    }

    fn url(&self) -> Result<String, ProviderError> {
        let base = self.base.as_ref().ok_or_else(|| {
            ProviderError::Other(
                "no Azure OpenAI endpoint: set \"azure\": {\"endpoint\": \"https://NAME.openai.azure.com\"} in config.json \
                 or set AZURE_OPENAI_ENDPOINT"
                    .into(),
            )
        })?;
        Ok(format!("{base}/{}", if self.chat { "chat/completions" } else { "responses" }))
    }

    /// Call with the API key if there is one, else with an Entra ID token.
    fn call<T>(&self, mut f: impl FnMut(&[(&str, String)]) -> Result<T, ProviderError>) -> Result<T, ProviderError> {
        let extra = self.auth.headers()?;
        match self.auth.key()? {
            // A command that prints an Entra ID token, rather than an API key, gets it sent as one.
            Some(k) if crate::helper::is_token(&k) => {
                f(&http::with_extra(vec![("Authorization", format!("Bearer {k}"))], &extra))
            }
            Some(k) => f(&http::with_extra(vec![("api-key", k)], &extra)),
            None => self.tokens.with(cloud::azure_token, |t| {
                f(&http::with_extra(vec![("Authorization", format!("Bearer {t}"))], &extra))
            }),
        }
    }
}

impl Provider for Azure {
    fn name(&self) -> &str {
        NAME
    }

    fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError> {
        let url = self.url()?;
        let timeout = req.config.request_timeout_s;
        if self.chat {
            let mut body = chat::request_body(req);
            let post = |body: &serde_json::Value| {
                self.call(|h| http::post_json(&url, h, body, timeout)).and_then(|v| chat::parse_response(&v))
            };
            match post(&body) {
                // Newer OpenAI models take reasoning effort with tools only on the Responses API, which is this
                // provider's default; on Chat Completions they ask for effort `none`.
                Err(e) if chat::sends_effort_with_tools(req, &body) && chat::refuses_effort_with_tools(&e) => {
                    chat::without_effort(&mut body);
                    post(&body)
                }
                out => out,
            }
        } else {
            let body = responses::request_body(req);
            responses::parse_response(&self.call(|h| http::post_json(&url, h, &body, timeout))?)
        }
    }

    fn stream(&self, req: &Request<'_>, sink: &mut StreamSink<'_>) -> Result<Response, ProviderError> {
        let url = self.url()?;
        let timeout = req.config.request_timeout_s;
        if self.chat {
            let mut body = chat::request_body(req);
            body["stream"] = json!(true);
            body["stream_options"] = json!({"include_usage": true});
            match self.call(|h| chat::read_stream(&url, h, &body, timeout, sink)) {
                Err(e) if chat::sends_effort_with_tools(req, &body) && chat::refuses_effort_with_tools(&e) => {
                    chat::without_effort(&mut body);
                    self.call(|h| chat::read_stream(&url, h, &body, timeout, sink))
                }
                out => out,
            }
        } else {
            let mut body = responses::request_body(req);
            body["stream"] = json!(true);
            self.call(|h| responses::read_stream(&url, h, &body, timeout, sink))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints() {
        assert_eq!(v1_base("https://x.openai.azure.com/"), "https://x.openai.azure.com/openai/v1");
        assert_eq!(v1_base("https://x.openai.azure.com/openai/v1"), "https://x.openai.azure.com/openai/v1");
        assert_eq!(v1_base("https://x.services.ai.azure.com/openai"), "https://x.services.ai.azure.com/openai/v1");
    }
}
