//! Built-in providers. Each converts the neutral transcript to its API's wire format and back.
//!
//! | name               | API                                      | key variable        |
//! |--------------------|------------------------------------------|---------------------|
//! | `openai-responses` | OpenAI Responses (`POST /responses`)      | `OPENAI_API_KEY`    |
//! | `openai-chat`      | any Chat Completions API                 | `OPENAI_API_KEY`    |
//! | `anthropic`        | Anthropic Messages (`POST /messages`)    | `ANTHROPIC_API_KEY` |
//!
//! The conversion functions (`*_body`, `parse_*`) are pure, so they are tested without a network.

pub mod anthropic;
pub mod chat;
pub mod http;
pub mod responses;
pub mod sse;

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

/// Registers the three built-in providers.
pub struct BuiltinProviders;

impl Plugin for BuiltinProviders {
    fn name(&self) -> &str {
        "builtin-providers"
    }

    fn description(&self) -> &str {
        "OpenAI Responses, OpenAI-compatible Chat Completions and Anthropic Messages"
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
