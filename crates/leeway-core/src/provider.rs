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
}

impl ProviderError {
    /// Whether waiting and sending the same request again can help.
    pub fn retryable(&self) -> bool {
        match self {
            ProviderError::Http { status, .. } => matches!(status, 408 | 409 | 429) || *status >= 500,
            ProviderError::Network(_) => true,
            ProviderError::Other(_) => false,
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
}

/// Builds a provider from the session's config. Registered by name in a [`crate::plugin::Registry`].
pub trait ProviderFactory: Send + Sync {
    fn create(&self, config: &Config) -> anyhow::Result<Box<dyn Provider>>;
    /// The model used when the person picks this provider without naming a model.
    fn default_model(&self) -> Option<&str> {
        None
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
