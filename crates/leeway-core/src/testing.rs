//! Test helpers: a provider that plays back scripted responses and records what it was sent. Useful for testing
//! plugins and tools without a model.

use crate::item::Item;
use crate::provider::{Provider, ProviderError, Request, Response, Usage};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct ScriptedProvider {
    script: Arc<Mutex<VecDeque<Result<Response, ProviderError>>>>,
    /// The items of every request, in order.
    pub sent: Arc<Mutex<Vec<Vec<Item>>>>,
    /// The system prompt of the last request.
    pub last_system: Arc<Mutex<String>>,
    /// The config of every request, in order.
    pub configs: Arc<Mutex<Vec<crate::Config>>>,
}

impl ScriptedProvider {
    pub fn new(script: Vec<Result<Response, ProviderError>>) -> ScriptedProvider {
        ScriptedProvider { script: Arc::new(Mutex::new(script.into())), ..Default::default() }
    }

    /// Add responses after the ones left (the script is shared by clones).
    pub fn push(&self, more: Vec<Result<Response, ProviderError>>) {
        self.script.lock().expect("lock").extend(more);
    }

    pub fn requests(&self) -> Vec<Vec<Item>> {
        self.sent.lock().expect("lock").clone()
    }
}

impl Provider for ScriptedProvider {
    fn name(&self) -> &str {
        "scripted"
    }

    fn complete(&self, req: &Request<'_>) -> Result<Response, ProviderError> {
        self.sent.lock().expect("lock").push(req.items.to_vec());
        *self.last_system.lock().expect("lock") = req.system.to_string();
        self.configs.lock().expect("lock").push(req.config.clone());
        self.script
            .lock()
            .expect("lock")
            .pop_front()
            .unwrap_or_else(|| Err(ProviderError::Other("the script has no more responses".into())))
    }
}

/// A response with a text reply and no tool call.
pub fn reply(text: &str) -> Result<Response, ProviderError> {
    Ok(Response { items: vec![Item::Assistant { text: text.into() }], usage: usage(), incomplete: None })
}

/// A response that calls `name` with `args`.
pub fn call(call_id: &str, name: &str, args: serde_json::Value) -> Result<Response, ProviderError> {
    Ok(Response {
        items: vec![Item::ToolCall { call_id: call_id.into(), name: name.into(), arguments: args.to_string() }],
        usage: usage(),
        incomplete: None,
    })
}

fn usage() -> Usage {
    Usage { input_tokens: 1000, cached_tokens: 0, cache_write_tokens: 0, output_tokens: 100, cost_usd: None }
}
