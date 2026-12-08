//! Built-in providers. Each converts the neutral transcript to its API's wire format and back.
//!
//! | name               | API                                      | key variable        |
//! |--------------------|------------------------------------------|---------------------|
//! | `openai-responses` | OpenAI Responses (`POST /responses`)      | `OPENAI_API_KEY`    |
//! | `openai-chat`      | any Chat Completions API                 | `OPENAI_API_KEY`    |
//! | `anthropic`        | Anthropic Messages (`POST /messages`)    | `ANTHROPIC_API_KEY` |
//! | `bedrock`          | Amazon Bedrock Converse                  | AWS credentials or `AWS_BEARER_TOKEN_BEDROCK` |
//! | `vertex`           | Google Vertex AI (Claude, Gemini)        | Google credentials (no key) |
//! | `azure-openai`     | Azure OpenAI v1 (Responses or Chat)      | `AZURE_OPENAI_API_KEY` or Entra ID |
//! | `chatgpt`          | OpenAI Responses on a ChatGPT plan       | `leeway login chatgpt` (no key) |
//!
//! The conversion functions (`*_body`, `parse_*`) are pure, so they are tested without a network.

pub mod anthropic;
pub mod azure;
pub mod bedrock;
pub mod chat;
pub mod chatgpt;
pub mod cloud;
pub mod http;
pub mod responses;
pub mod sigv4;
pub mod sse;
pub mod vertex;

use leeway_core::config::Config;
use leeway_core::plugin::{Plugin, Registry};
use leeway_core::provider::{Provider, ProviderFactory};
use std::sync::Arc;

struct Factory {
    make: fn(&Config) -> anyhow::Result<Box<dyn Provider>>,
    default_model: &'static str,
}

impl ProviderFactory for Factory {
    fn create(&self, config: &Config) -> anyhow::Result<Box<dyn Provider>> {
        (self.make)(config)
    }
    fn default_model(&self) -> Option<&str> {
        Some(self.default_model)
    }
}

/// Registers the built-in providers.
pub struct BuiltinProviders;

impl Plugin for BuiltinProviders {
    fn name(&self) -> &str {
        "builtin-providers"
    }

    fn description(&self) -> &str {
        "OpenAI Responses, OpenAI-compatible Chat Completions, Anthropic Messages, Amazon Bedrock, Google Vertex AI, Azure OpenAI and ChatGPT sign-in"
    }

    fn register(&self, r: &mut Registry, _config: &Config) -> anyhow::Result<()> {
        r.add_provider(
            responses::NAME,
            Arc::new(Factory { make: |c| Ok(Box::new(responses::Responses::new(c))), default_model: "gpt-6-astra" }),
        );
        r.add_provider(
            chat::NAME,
            Arc::new(Factory { make: |c| Ok(Box::new(chat::Chat::new(c))), default_model: "gpt-6-astra" }),
        );
        r.add_provider(
            anthropic::NAME,
            Arc::new(Factory { make: |c| Ok(Box::new(anthropic::Anthropic::new(c))), default_model: "claude-opus-5-5" }),
        );
        r.add_provider(
            bedrock::NAME,
            Arc::new(Factory { make: |c| Ok(Box::new(bedrock::Bedrock::new(c))), default_model: bedrock::DEFAULT_MODEL }),
        );
        r.add_provider(
            vertex::NAME,
            Arc::new(Factory { make: |c| Ok(Box::new(vertex::Vertex::new(c))), default_model: vertex::DEFAULT_MODEL }),
        );
        r.add_provider(
            chatgpt::NAME,
            Arc::new(Factory { make: |c| Ok(Box::new(chatgpt::ChatGpt::new(c))), default_model: chatgpt::DEFAULT_MODEL }),
        );
        r.add_provider(
            azure::NAME,
            Arc::new(Factory { make: |c| Ok(Box::new(azure::Azure::new(c))), default_model: azure::DEFAULT_MODEL }),
        );
        Ok(())
    }
}

/// Merge `extra` (an object) into `body`, key by key.
pub(crate) fn merge_extra(body: &mut serde_json::Value, extra: Option<&serde_json::Value>) {
    if let (Some(serde_json::Value::Object(e)), Some(b)) = (extra, body.as_object_mut()) {
        for (k, v) in e {
            b.insert(k.clone(), v.clone());
        }
    }
}

/// A `data:` URL for an image part.
pub(crate) fn data_url(mime: &str, data: &str) -> String {
    format!("data:{mime};base64,{data}")
}
