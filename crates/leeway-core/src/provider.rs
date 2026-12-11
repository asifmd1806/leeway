//! The model API extension point.

use crate::config::Config;
use crate::item::Item;
use crate::tool::ToolSpec;
use std::fmt;

/// Everything a provider needs to make one call.
pub struct Request<'a> {
    pub system: &'a str,
    pub items: &'a [Item],
    pub tools: &'a [ToolSpec],
    pub config: &'a Config,
    /// A stable id for the session, for providers that route a session to one prompt cache.
    pub session_id: &'a str,
}

/// Token usage of one call. `input_tokens` counts every input token, cached or not.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub cache_write_tokens: u64,
    pub output_tokens: u64,
    /// What the call cost in USD, when the API says so itself (OpenRouter, xAI; 0 on a ChatGPT plan). None: only
    /// tokens came back, and the cost is worked out from the model's prices.
    pub cost_usd: Option<f64>,
}

/// What the model returned: new transcript items (text, tool calls, reasoning), usage, and whether the reply was cut
/// off (by the output limit, for instance).
#[derive(Clone, Debug, Default)]
pub struct Response {
    pub items: Vec<Item>,
    pub usage: Usage,
    pub incomplete: Option<String>,
}

#[derive(Debug, Clone)]
pub enum ProviderError {
    /// The API answered with an error status.
    Http { status: u16, body: String, retry_after: Option<f64> },
    /// The request did not get an answer (DNS, connection, timeout).
    Network(String),
    /// Anything else (no API key, an unreadable response...). Not retried.
    Other(String),
    /// The person interrupted a streaming call.
    Cancelled,
}

impl ProviderError {
    /// Whether waiting and sending the same request again can help.
    pub fn retryable(&self) -> bool {
        match self {
            ProviderError::Http { status, .. } => matches!(status, 408 | 409 | 429) || *status >= 500,
            ProviderError::Network(_) => true,
            ProviderError::Other(_) | ProviderError::Cancelled => false,
        }
    }

    pub fn status(&self) -> Option<u16> {
        match self {
            ProviderError::Http { status, .. } => Some(*status),
            _ => None,
        }
    }

    pub fn body(&self) -> &str {
        match self {
            ProviderError::Http { body, .. } => body,
            ProviderError::Network(s) | ProviderError::Other(s) => s,
            ProviderError::Cancelled => "cancelled",
        }
    }
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProviderError::Http { status, body, .. } => {
                let short: String = body.chars().take(1500).collect();
                write!(f, "HTTP {status}: {short}")
            }
            ProviderError::Network(s) => write!(f, "network error: {s}"),
            ProviderError::Other(s) => write!(f, "{s}"),
            ProviderError::Cancelled => write!(f, "interrupted"),
        }
    }
}

impl std::error::Error for ProviderError {}

/// A model API. Implementations convert the neutral transcript to their wire format and back.
pub trait Provider: Send + Sync {
    /// The name the provider is registered under.
    fn name(&self) -> &str;
    /// Make one call.
    fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError>;

    /// Make one call and report the reply as it arrives. The returned [`Response`] holds the whole reply, as
    /// [`Provider::complete`] would. The default makes a plain call and reports its text at the end, so a provider
    /// without streaming still works.
    fn stream(&self, req: &Request<'_>, sink: &mut StreamSink<'_>) -> Result<Response, ProviderError> {
        let r = self.complete(req)?;
        if sink.cancelled() {
            return Err(ProviderError::Cancelled);
        }
        for it in &r.items {
            if let Item::Assistant { text } = it {
                sink.emit(Delta::Text(text.clone()));
            }
        }
        Ok(r)
    }
}

/// Builds a provider from the session's config. Registered by name in a [`crate::plugin::Registry`].
pub trait ProviderFactory: Send + Sync {
    fn create(&self, config: &Config) -> anyhow::Result<Box<dyn Provider>>;
    /// The model used when the person picks this provider without naming a model.
    fn default_model(&self) -> Option<&str> {
        None
    }
    /// What displays show about the provider registered as `name`: its address, sign-in and featured models.
    fn meta(&self, name: &str) -> crate::catalog::ProviderMeta {
        crate::catalog::ProviderMeta {
            name: name.to_string(),
            label: name.to_string(),
            kind: name.to_string(),
            auth: "key".into(),
            default_model: self.default_model().map(str::to_string),
            ..Default::default()
        }
    }
    /// Ask the API for its models. `config` is the session's settings with this provider picked. Providers whose
    /// API has no list leave the default, and their featured models stand in.
    fn list_models(&self, _config: &Config) -> Result<Vec<crate::catalog::ModelInfo>, String> {
        Err("this provider's API doesn't list its models".into())
    }
}

impl<F> ProviderFactory for F
where
    F: Fn(&Config) -> anyhow::Result<Box<dyn Provider>> + Send + Sync,
{
    fn create(&self, config: &Config) -> anyhow::Result<Box<dyn Provider>> {
        self(config)
    }
}

/// A piece of the reply as it arrives.
#[derive(Clone, Debug, PartialEq)]
pub enum Delta {
    /// Visible text.
    Text(String),
    /// A reasoning summary or thinking text, where the API shows it.
    Reasoning(String),
}

/// Where a streaming call sends its pieces, and the flag that stops it.
pub struct StreamSink<'a> {
    pub on_delta: &'a mut dyn FnMut(Delta),
    /// Set when the person interrupts: the call stops reading and returns [`ProviderError::Cancelled`].
    pub cancel: &'a std::sync::atomic::AtomicBool,
}

impl StreamSink<'_> {
    pub fn emit(&mut self, d: Delta) {
        (self.on_delta)(d)
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(std::sync::atomic::Ordering::SeqCst)
    }
}
