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
//! Presets add well-known Chat Completions services under their own names (`openrouter`, `gemini`, `deepseek`,
//! `xai`, `mistral`, `groq`, `together`, `fireworks`, `ollama`, `lmstudio`), and `providers` in config.json adds
//! more. Each provider can list its models ([`models`]) and describes itself for displays.
//!
//! The conversion functions (`*_body`, `parse_*`) are pure, so they are tested without a network.

pub mod anthropic;
pub mod azure;
pub mod bedrock;
pub mod chat;
pub mod chatgpt;
pub mod cloud;
pub mod helper;
pub mod http;
pub mod media;
mod message_style;
pub mod models;
pub mod responses;
pub mod sigv4;
pub mod sse;
pub mod vertex;

use leeway_core::catalog::{self, ModelInfo, ProviderMeta};
use leeway_core::config::Config;
use leeway_core::plugin::{Plugin, Registry};
use leeway_core::provider::{Provider, ProviderFactory};
use std::sync::Arc;

type Make = fn(&Config) -> anyhow::Result<Box<dyn Provider>>;
type List = fn(&Config) -> Result<Vec<ModelInfo>, String>;

/// A registered provider: how to build it, how to list its models, and what displays show about it. A preset or a
/// provider from config.json is one of the built-ins with its own address and key variable, which apply when the
/// session's config doesn't name others.
#[derive(Clone)]
struct Factory {
    make: Make,
    list: Option<List>,
    api_base: Option<String>,
    key_env: Option<String>,
    /// Where its model list is asked for, when that isn't the address + `/models`.
    models_url: Option<String>,
    headers: std::collections::BTreeMap<String, String>,
    /// Commands that print its key and headers, and how long their output is reused.
    commands: Commands,
    meta: ProviderMeta,
}

/// A provider's `api_key_command`, `headers_command` and `key_command_ttl_s`.
#[derive(Clone, Default)]
struct Commands {
    key: Option<String>,
    headers: Option<String>,
    ttl_s: Option<u64>,
}

impl Factory {
    fn config(&self, config: &Config) -> Config {
        let mut c = config.clone();
        if c.api_base.is_none() {
            c.api_base = self.api_base.clone();
        }
        if c.api_key_env.is_none() {
            c.api_key_env = self.key_env.clone();
        }
        if c.models_url.is_none() {
            c.models_url = self.models_url.clone();
        }
        if c.headers.is_empty() {
            c.headers = self.headers.clone();
        }
        c.api_key_command = self.commands.key.clone();
        c.headers_command = self.commands.headers.clone();
        c.key_command_ttl_s = self.commands.ttl_s;
        c
    }
}

/// A provider whose key or headers a command prints. When the API turns them down (HTTP 401 or 403), what the
/// command printed is dropped and the call made once more, so the command runs again: an expired token is renewed
/// rather than reported.
struct Renewing {
    inner: Box<dyn Provider>,
    auth: helper::Auth,
}

impl Provider for Renewing {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn complete(
        &self,
        req: &leeway_core::provider::Request<'_>,
    ) -> Result<leeway_core::provider::Response, leeway_core::provider::ProviderError> {
        match self.inner.complete(req) {
            Err(e) if helper::refused(&e) => {
                self.auth.forget();
                self.inner.complete(req)
            }
            r => r,
        }
    }

    fn stream(
        &self,
        req: &leeway_core::provider::Request<'_>,
        sink: &mut leeway_core::provider::StreamSink<'_>,
    ) -> Result<leeway_core::provider::Response, leeway_core::provider::ProviderError> {
        match self.inner.stream(req, sink) {
            Err(e) if helper::refused(&e) => {
                self.auth.forget();
                self.inner.stream(req, sink)
            }
            r => r,
        }
    }
}

impl ProviderFactory for Factory {
    fn create(&self, config: &Config) -> anyhow::Result<Box<dyn Provider>> {
        let mut c = self.config(config);
        // A level picked for one model is fitted to this one: its nearest level, or none if it takes none.
        if c.reasoning_effort.is_some() {
            let info = catalog::lookup(&c, &c.provider, &c.model);
            c.reasoning_effort = catalog::fit_effort(&info, c.reasoning_effort.as_deref());
        }
        let auth = helper::Auth::new(&c, "");
        let inner = (self.make)(&c)?;
        Ok(if auth.runs_commands() { Box::new(Renewing { inner, auth }) } else { inner })
    }
    fn default_model(&self) -> Option<&str> {
        self.meta.default_model.as_deref()
    }
    fn meta(&self, name: &str) -> ProviderMeta {
        ProviderMeta { name: name.to_string(), ..self.meta.clone() }
    }
    fn list_models(&self, config: &Config) -> Result<Vec<ModelInfo>, String> {
        let Some(list) = self.list else { return Err("this provider's API doesn't list its models".into()) };
        let c = self.config(config);
        let auth = helper::Auth::new(&c, "");
        match list(&c) {
            Err(e) if auth.runs_commands() && (e.starts_with("HTTP 401") || e.starts_with("HTTP 403")) => {
                auth.forget();
                list(&c)
            }
            r => r,
        }
    }
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

const OPENAI_MODELS: &[&str] = &["gpt-6.2-astra", "gpt-6.2-sol", "gpt-6-astra", "gpt-6-sol", "gpt-6-luna"];
const CLAUDE_MODELS: &[&str] = &["claude-fable-5-2", "claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"];

#[allow(clippy::too_many_arguments)]
fn builtin(
    kind: &str,
    label: &str,
    make: Make,
    list: Option<List>,
    base: Option<&str>,
    key_env: Option<&str>,
    auth: &str,
    default_model: &str,
    featured: &[&str],
    note: &str,
) -> (String, Factory) {
    let meta = ProviderMeta {
        name: kind.into(),
        label: label.into(),
        kind: kind.into(),
        api_base: base.map(str::to_string),
        key_env: key_env.map(str::to_string),
        auth: auth.into(),
        default_model: (!default_model.is_empty()).then(|| default_model.to_string()),
        lists_models: list.is_some(),
        featured: strings(featured),
        note: (!note.is_empty()).then(|| note.to_string()),
        custom: false,
        media_only: false,
        known: media::notes(kind),
    };
    (
        kind.to_string(),
        Factory {
            make,
            list,
            api_base: None,
            key_env: None,
            models_url: None,
            headers: Default::default(),
            commands: Commands::default(),
            meta,
        },
    )
}

fn list_responses(c: &Config) -> Result<Vec<ModelInfo>, String> {
    models::list_openai(c, responses::DEFAULT_BASE, "OPENAI_API_KEY")
}

fn list_chat(c: &Config) -> Result<Vec<ModelInfo>, String> {
    models::list_openai(c, chat::DEFAULT_BASE, "OPENAI_API_KEY")
}

/// Google's list, from the Gemini API itself rather than its OpenAI-compatible address, whose list gives bare ids:
/// each model once, with its name, limits and what it makes.
fn list_gemini(c: &Config) -> Result<Vec<ModelInfo>, String> {
    let base = http::base_url(c.api_base.as_ref(), GEMINI_BASE);
    let base = base.trim_end_matches('/').trim_end_matches("/openai");
    let auth = helper::Auth::new(c, c.api_key_env.as_deref().unwrap_or("GEMINI_API_KEY"));
    let key = auth.key().map_err(|e| e.to_string())?.unwrap_or_default();
    let extra = auth.headers().map_err(|e| e.to_string())?;
    let headers = http::with_extra(vec![("x-goog-api-key", key)], &extra);
    let v = http::get_json(&format!("{base}/models?pageSize=1000"), &headers, 30).map_err(|e| e.to_string())?;
    let list = media::gemini_list(&v);
    if list.is_empty() {
        return Err("the API listed no models".into());
    }
    Ok(list)
}

const GEMINI_BASE: &str = "https://generativelanguage.googleapis.com/v1beta/openai";

/// The seven built-in providers.
fn builtins() -> Vec<(String, Factory)> {
    vec![
        builtin(responses::NAME, "OpenAI", |c| Ok(Box::new(responses::Responses::new(c))), Some(list_responses),
                Some(responses::DEFAULT_BASE), Some("OPENAI_API_KEY"), "key", "gpt-6-astra", OPENAI_MODELS,
                "OpenAI's Responses API."),
        builtin(chat::NAME, "OpenAI-compatible (Chat Completions)", |c| Ok(Box::new(chat::Chat::new(c))), Some(list_chat),
                Some(chat::DEFAULT_BASE), Some("OPENAI_API_KEY"), "optional-key", "gpt-6-astra", OPENAI_MODELS,
                "Any API that speaks Chat Completions; set its address in API base URL."),
        builtin(anthropic::NAME, "Anthropic (Claude API)", |c| Ok(Box::new(anthropic::Anthropic::new(c))), Some(models::list_anthropic),
                Some(anthropic::DEFAULT_BASE), Some("ANTHROPIC_API_KEY"), "key", "claude-opus-5-5", CLAUDE_MODELS,
                "Anthropic's Messages API."),
        builtin(bedrock::NAME, "Amazon Bedrock", |c| Ok(Box::new(bedrock::Bedrock::new(c))), Some(models::list_bedrock),
                None, Some("AWS_BEARER_TOKEN_BEDROCK"), "cloud", bedrock::DEFAULT_MODEL, &[],
                "Signs in with your AWS credentials; the list is for the configured region."),
        builtin(vertex::NAME, "Google Cloud Vertex AI", |c| Ok(Box::new(vertex::Vertex::new(c))), None, None, None, "cloud",
                vertex::DEFAULT_MODEL, &["claude-fable-5-2", "claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5", "gemini-4-carbon", "gemini-2.5-pro", "gemini-2.5-flash"],
                "Signs in with your Google Cloud credentials. Vertex doesn't list models here: type any model it serves."),
        builtin(chatgpt::NAME, "ChatGPT plan", |c| Ok(Box::new(chatgpt::ChatGpt::new(c))), None, None, None, "account",
                chatgpt::DEFAULT_MODEL, &["gpt-6.2-sol", "gpt-6.2-astra"], "Uses your ChatGPT plan after `leeway login`."),
        builtin(azure::NAME, "Azure OpenAI", |c| Ok(Box::new(azure::Azure::new(c))), None, None, Some("AZURE_OPENAI_API_KEY"),
                "cloud", azure::DEFAULT_MODEL, &[],
                "The model is the name of your deployment; Azure doesn't list deployments here, so add them under providers in config.json."),
    ]
}

/// Well-known Chat Completions services, each with its own address and key variable.
/// (name, label, base URL, key variable, auth, default model, featured models)
type Preset =
    (&'static str, &'static str, &'static str, &'static str, &'static str, &'static str, &'static [&'static str]);
const PRESETS: &[Preset] = &[
    ("openrouter", "OpenRouter", "https://openrouter.ai/api/v1", "OPENROUTER_API_KEY", "key", "", &[]),
    (
        "gemini",
        "Google Gemini API",
        GEMINI_BASE,
        "GEMINI_API_KEY",
        "key",
        "gemini-4-carbon",
        &["gemini-4-carbon", "gemini-2.5-pro", "gemini-2.5-flash"],
    ),
    (
        "deepseek",
        "DeepSeek",
        "https://api.deepseek.com/v1",
        "DEEPSEEK_API_KEY",
        "key",
        "deepseek-chat",
        &["deepseek-chat", "deepseek-reasoner"],
    ),
    ("xai", "xAI", "https://api.x.ai/v1", "XAI_API_KEY", "key", "grok-4", &["grok-4"]),
    ("mistral", "Mistral", "https://api.mistral.ai/v1", "MISTRAL_API_KEY", "key", "", &[]),
    ("groq", "Groq", "https://api.groq.com/openai/v1", "GROQ_API_KEY", "key", "", &[]),
    ("together", "Together AI", "https://api.together.xyz/v1", "TOGETHER_API_KEY", "key", "", &[]),
    ("fireworks", "Fireworks AI", "https://api.fireworks.ai/inference/v1", "FIREWORKS_API_KEY", "key", "", &[]),
    ("ollama", "Ollama (this computer)", "http://localhost:11434/v1", "OLLAMA_API_KEY", "optional-key", "", &[]),
    ("lmstudio", "LM Studio (this computer)", "http://localhost:1234/v1", "LMSTUDIO_API_KEY", "optional-key", "", &[]),
];

/// A provider that speaks `base`'s API with its own address, key variable and models.
#[allow(clippy::too_many_arguments)]
fn alias(
    name: &str,
    base: &Factory,
    label: &str,
    api_base: Option<String>,
    key_env: Option<String>,
    auth: Option<&str>,
    default_model: Option<String>,
    featured: Vec<String>,
    custom: bool,
) -> Factory {
    let meta = ProviderMeta {
        name: name.into(),
        label: label.into(),
        kind: base.meta.kind.clone(),
        api_base: api_base.clone().or_else(|| base.meta.api_base.clone()),
        key_env: key_env.clone().or_else(|| base.meta.key_env.clone()),
        auth: auth.map(str::to_string).unwrap_or_else(|| base.meta.auth.clone()),
        default_model,
        lists_models: base.list.is_some(),
        featured,
        note: None,
        custom,
        media_only: base.meta.media_only,
        known: if custom { vec![] } else { media::notes(name) },
    };
    Factory {
        make: base.make,
        list: base.list,
        api_base,
        key_env,
        models_url: None,
        headers: base.headers.clone(),
        commands: base.commands.clone(),
        meta,
    }
}

/// A service that makes media only (ElevenLabs, fal...): a provider with its address and key, and no chat.
fn media_service(k: &media::Known) -> (String, Factory) {
    let kinds: Vec<String> = k.kinds().iter().map(|kind| kind.label().to_lowercase()).collect();
    let meta = ProviderMeta {
        name: k.id.into(),
        label: k.name.into(),
        kind: k.protocol.id().into(),
        api_base: Some(k.base.unwrap_or(k.protocol.base()).into()),
        key_env: Some(k.key_env.into()),
        auth: "key".into(),
        default_model: None,
        lists_models: true,
        featured: vec![],
        note: Some(format!("Makes media: {}.", kinds.join(", "))),
        custom: false,
        media_only: true,
        known: media::notes(k.id),
    };
    let make: Make = |c| anyhow::bail!("{} makes media, not chat; pick its models in Settings > Studio", c.provider);
    (
        k.id.to_string(),
        Factory {
            make,
            list: Some(media::list),
            api_base: None,
            key_env: None,
            models_url: None,
            headers: Default::default(),
            commands: Commands::default(),
            meta,
        },
    )
}

/// Every provider this plugin registers for `config`: the built-ins, the presets, the media services, then those
/// under `providers` in config.json (which may replace a preset of the same name).
pub(crate) fn all(config: &Config) -> Vec<(String, Factory)> {
    let mut out = builtins();
    let chat = out.iter().find(|(n, _)| n == chat::NAME).map(|(_, f)| f.clone()).expect("openai-chat is built in");
    for (name, label, base, env, auth, default, featured) in PRESETS {
        let mut f = alias(
            name,
            &chat,
            label,
            Some(base.to_string()),
            Some(env.to_string()),
            Some(auth),
            (!default.is_empty()).then(|| default.to_string()),
            strings(featured),
            false,
        );
        f.meta.note = Some(format!("Chat Completions at {base}, with the key in {env}."));
        if *name == "gemini" {
            f.list = Some(list_gemini);
        }
        out.push((name.to_string(), f));
    }
    out.extend(media::services().map(media_service));
    for e in catalog::provider_entries(config) {
        let Some(kind) = e.kind.as_deref() else {
            // An entry without a type adjusts the provider of that name in place.
            if let Some((_, f)) = out.iter_mut().find(|(n, _)| n == &e.name) {
                if let Some(l) = &e.label {
                    f.meta.label = l.clone();
                }
                if let Some(b) = &e.api_base {
                    f.api_base = Some(b.clone());
                    f.meta.api_base = Some(b.clone());
                }
                if let Some(k) = &e.api_key_env {
                    f.key_env = Some(k.clone());
                    f.meta.key_env = Some(k.clone());
                }
                if !e.headers.is_empty() {
                    f.headers = e.headers.clone();
                }
                if e.models_url.is_some() {
                    f.models_url = e.models_url.clone();
                }
                if e.api_key_command.is_some() || e.headers_command.is_some() {
                    f.commands = commands_of(&e);
                }
                if let Some(d) = &e.default_model {
                    f.meta.default_model = Some(d.clone());
                }
            }
            continue;
        };
        let Some(base) = out.iter().find(|(n, _)| n == kind).map(|(_, f)| f.clone()) else { continue };
        let featured: Vec<String> = e.models.iter().filter(|m| m.is_chat()).map(|m| m.id.clone()).collect();
        let default = e
            .default_model
            .clone()
            .or_else(|| featured.first().cloned())
            .or_else(|| base.meta.default_model.clone().filter(|_| e.api_base.is_none()));
        let mut f = alias(
            &e.name,
            &base,
            e.label.as_deref().unwrap_or(&e.name),
            e.api_base.clone().or(base.api_base.clone()),
            e.api_key_env.clone().or(base.key_env.clone()),
            None,
            default,
            featured,
            true,
        );
        f.meta.note = Some(format!("Defined in config.json; speaks {}.", base.meta.kind));
        if f.meta.media_only {
            f.meta.default_model = None;
        }
        f.headers = e.headers.clone();
        f.models_url = e.models_url.clone();
        f.commands = commands_of(&e);
        out.retain(|(n, _)| n != &e.name);
        out.push((e.name.clone(), f));
    }
    out
}

/// The names of every provider registered for `config`.
pub fn names(config: &Config) -> Vec<String> {
    all(config).into_iter().map(|(n, _)| n).collect()
}

/// How provider `name` is reached, as its calls reach it: `config` with the provider's own address, key variable,
/// headers and key and headers commands filled in, and the API it speaks (a built-in provider name such as
/// `openai-chat` or `azure-openai`). An Azure OpenAI address is its v1 API's. None for a provider there isn't.
pub fn reach(config: &Config, name: &str) -> Option<(Config, String)> {
    let (_, f) = all(config).into_iter().find(|(n, _)| n == name)?;
    let mut c = config.clone();
    c.provider = name.to_string();
    c.api_base = None;
    c.api_key_env = None;
    c.models_url = None;
    c.headers = Default::default();
    let mut c = f.config(&c);
    if f.meta.kind == "azure-openai" {
        let endpoint =
            c.api_base.clone().or_else(|| cloud::setting(&c, "azure", "endpoint", &["AZURE_OPENAI_ENDPOINT"]));
        c.api_base = endpoint.map(|e| azure::v1_base(&e));
    }
    Some((c, f.meta.kind.clone()))
}

fn commands_of(e: &catalog::ProviderEntry) -> Commands {
    Commands { key: e.api_key_command.clone(), headers: e.headers_command.clone(), ttl_s: e.key_command_ttl_s }
}

/// Registers the built-in providers, the presets for well-known services, and the providers config.json defines.
pub struct BuiltinProviders;

impl Plugin for BuiltinProviders {
    fn name(&self) -> &str {
        "builtin-providers"
    }

    fn description(&self) -> &str {
        "OpenAI Responses, OpenAI-compatible Chat Completions (with presets for OpenRouter, Gemini, DeepSeek, xAI, \
         Mistral, Groq, Together, Fireworks, Ollama and LM Studio), Anthropic Messages, Amazon Bedrock, Google Vertex \
         AI, Azure OpenAI and ChatGPT sign-in"
    }

    fn register(&self, r: &mut Registry, config: &Config) -> anyhow::Result<()> {
        for (name, f) in all(config) {
            r.add_provider(name, Arc::new(f));
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn registry(config: &Config) -> Registry {
        let mut r = Registry::new();
        r.install(&BuiltinProviders, config).unwrap();
        r
    }

    #[test]
    fn presets_and_config_providers_are_registered() {
        let config = Config::layered(&[json!({"providers": {
            "work": {"type": "openai-chat", "label": "Work gateway", "api_base": "https://llm.work/v1", "api_key_env": "WORK_KEY",
                     "models": {"big": {"context_window": 200000}}},
            "groq": {"type": "openrouter", "api_key_env": "MY_GROQ"},
            "anthropic": {"models": ["claude-extra"]}
        }})])
        .unwrap();
        let r = registry(&config);
        let names = r.provider_names();
        for n in ["openai-responses", "anthropic", "openrouter", "ollama", "gemini", "work", "groq"] {
            assert!(names.contains(&n.to_string()), "{n} in {names:?}");
        }
        let or = r.provider_meta("openrouter").unwrap();
        assert_eq!(
            (or.kind.as_str(), or.api_base.as_deref(), or.key_env.as_deref()),
            ("openai-chat", Some("https://openrouter.ai/api/v1"), Some("OPENROUTER_API_KEY"))
        );
        assert!(or.lists_models && !or.custom);
        let work = r.provider_meta("work").unwrap();
        assert_eq!(
            (work.label.as_str(), work.default_model.as_deref(), work.custom),
            ("Work gateway", Some("big"), true)
        );
        // A config entry can take a preset's place and keep its address.
        let groq = r.provider_meta("groq").unwrap();
        assert_eq!(
            (groq.api_base.as_deref(), groq.key_env.as_deref()),
            (Some("https://openrouter.ai/api/v1"), Some("MY_GROQ"))
        );
        // The provider is built: a model call isn't made here.
        let mut c = config.clone();
        c.provider = "work".into();
        assert!(r.provider(&c).is_ok());
        // An entry without a type only adds models (the catalog merges them).
        let list = catalog::models(&r, &config, "anthropic", catalog::Fetch::Never).unwrap();
        assert!(list.models.iter().any(|m| m.id == "claude-extra"));
        assert!(list.models.iter().any(|m| m.id == "claude-opus-5-5" && m.pricing.is_some()));
    }

    #[test]
    fn media_services_are_providers_with_media_models_only() {
        let config = Config::layered(&[json!({"providers": {
            "work": {"type": "openai-chat", "api_base": "https://llm.work/v1", "api_key_env": "WORK_KEY",
                     "models": {"big": {}, "work-video": {"input": ["text", "image"], "output": "video"}}},
            "my-fal": {"type": "fal", "label": "My fal", "api_base": "https://fal.work", "api_key_env": "MY_FAL_KEY"}
        }})])
        .unwrap();
        let r = registry(&config);
        let eleven = r.provider_meta("elevenlabs").unwrap();
        assert!(
            eleven.media_only
                && eleven.default_model.is_none()
                && eleven.key_env.as_deref() == Some("ELEVENLABS_API_KEY")
        );
        let mut c = config.clone();
        c.provider = "elevenlabs".into();
        assert!(r.provider(&c).err().unwrap().to_string().contains("makes media, not chat"));
        // A provider of the person's own that speaks a media service's API makes media only too.
        assert!(r.provider_meta("my-fal").unwrap().media_only);
        assert!(!r.provider_meta("work").unwrap().media_only);
        // A media model in config.json is in the provider's one list, as a model that makes video, not a chat model.
        let work = r.provider_meta("work").unwrap();
        assert_eq!(work.default_model.as_deref(), Some("big"));
        let list = catalog::models(&r, &config, "work", catalog::Fetch::Never).unwrap();
        let video = list.models.iter().find(|m| m.id == "work-video").unwrap();
        assert!(!video.is_chat() && video.output.as_deref() == Some("video"));
        assert!(list.models.iter().any(|m| m.id == "big" && m.is_chat()));
        let media = media::models(&config, "work", false);
        assert_eq!(media.len(), 1);
        assert_eq!(
            (media[0].input.clone().unwrap(), media[0].output.as_deref()),
            (vec!["text".to_string(), "image".to_string()], Some("video"))
        );
        // Which providers make media, and what.
        let makers: Vec<String> = media::providers(&config).into_iter().map(|(n, _)| n).collect();
        for n in ["openai-responses", "gemini", "groq", "elevenlabs", "deepgram", "fal", "work"] {
            assert!(makers.contains(&n.to_string()), "{n} in {makers:?}");
        }
        assert!(!makers.contains(&"anthropic".to_string()) && !makers.contains(&"openrouter".to_string()));
        assert_eq!(media::kinds_of(&config, "groq"), vec![media::Kind::SpeechToText]);
        assert_eq!(
            media::models_for(&config, "openai-responses", media::Kind::ImageToImage, false),
            vec!["gpt-image-1", "gpt-image-1-mini"]
        );
        // Reached as its other calls are: Gemini's media goes to Google's API itself, not its OpenAI-compatible address.
        http::set_api_key("GEMINI_API_KEY", Some("g".into()));
        let g = media::endpoint(&config, "gemini").unwrap();
        assert_eq!(
            (g.protocol, g.base.as_str(), g.key.as_str()),
            (media::Protocol::Gemini, "https://generativelanguage.googleapis.com/v1beta", "g")
        );
        http::set_api_key("GEMINI_API_KEY", None);
        http::set_api_key("MY_FAL_KEY", None);
        if std::env::var("MY_FAL_KEY").is_err() {
            assert_eq!(
                media::endpoint(&config, "my-fal").unwrap_err(),
                "There's no My fal API key yet. Add one in Settings > Providers."
            );
        }
        http::set_api_key("MY_FAL_KEY", Some("f".into()));
        let f = media::endpoint(&config, "my-fal").unwrap();
        assert_eq!((f.protocol, f.base.as_str()), (media::Protocol::Fal, "https://fal.work"));
        http::set_api_key("MY_FAL_KEY", None);
        assert!(media::endpoint(&config, "anthropic").unwrap_err().contains("makes no media"));
    }

    #[test]
    fn providers_that_cant_list_say_so() {
        let r = registry(&Config::default());
        let vertex = r.provider_meta("vertex").unwrap();
        assert!(!vertex.lists_models && !vertex.featured.is_empty());
        let e = r.provider_factory("vertex").unwrap().list_models(&Config::default()).unwrap_err();
        assert!(e.contains("doesn't list"));
    }

    #[test]
    fn a_providers_own_settings_are_found() {
        let config = Config::layered(&[json!({"providers": {
            "corp": {"type": "openai-responses", "api_base": "https://llm.corp.example/openai/v1", "api_key_command": "corp-token",
                     "headers": {"OpenAI-Project": "proj-1"}},
            "az": {"type": "azure-openai", "api_base": "https://res.openai.azure.com"}
        }})])
        .unwrap();
        let (c, kind) = reach(&config, "corp").unwrap();
        assert_eq!(kind, "openai-responses");
        assert_eq!(c.api_base.as_deref(), Some("https://llm.corp.example/openai/v1"));
        assert_eq!(c.api_key_command.as_deref(), Some("corp-token"));
        assert_eq!(c.headers.get("OpenAI-Project").map(String::as_str), Some("proj-1"));
        let (c, kind) = reach(&config, "az").unwrap();
        assert_eq!(
            (kind.as_str(), c.api_base.as_deref()),
            ("azure-openai", Some("https://res.openai.azure.com/openai/v1"))
        );
        let (c, _) = reach(&config, "gemini").unwrap();
        assert_eq!(c.api_key_env.as_deref(), Some("GEMINI_API_KEY"));
        assert!(reach(&config, "nowhere").is_none());
    }
}
