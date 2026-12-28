//! What each provider offers: its address, how it signs in, and its models with their details (context window,
//! output limit, price, whether they reason, call tools or read images).
//!
//! A model list comes from three places, merged in this order (a later one fills in or overrides a field):
//!
//! 1. Leeway's own notes on well-known models ([`known`]) and each provider's featured models, so a provider shows
//!    something before its list is fetched, and for APIs that don't list models at all.
//! 2. The provider's list-models API, where it has one ([`crate::provider::ProviderFactory::list_models`]). The
//!    answer is cached in `~/.leeway/cache/models/PROVIDER.json` for a day.
//! 3. The person's own entries under `providers.NAME.models` in config.json, which win over both.
//!
//! What the provider's API and Leeway's notes leave out (most APIs, OpenAI's among them, give no prices) is filled
//! from models.dev's public catalog ([`models_dev_info`]), cached in `~/.leeway/cache/models.dev.json` for a day.

use crate::config::Config;
use crate::meter::{self, Pricing};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// How long a fetched model list is used before it is fetched again.
pub const CACHE_MAX_AGE_S: f64 = 24.0 * 3600.0;

/// What the person sees about a provider.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderMeta {
    /// The name it is registered under (`--provider`, `"provider"`).
    pub name: String,
    /// A display name: `OpenAI`, `OpenRouter`.
    pub label: String,
    /// The API it speaks, as a built-in provider name (`openai-chat`...). Equal to `name` for the built-ins.
    pub kind: String,
    /// The address requests go to unless `api_base` says otherwise; None where it is worked out from cloud settings.
    pub api_base: Option<String>,
    /// The environment variable the API key is read from, where it takes one.
    pub key_env: Option<String>,
    /// How it signs in: `key` (an API key), `optional-key` (a local server that may not need one), `account`
    /// (`leeway login`) or `cloud` (the cloud's own sign-in).
    pub auth: String,
    /// The model used when the person picks the provider without naming one.
    pub default_model: Option<String>,
    /// Whether the provider's API can list its models.
    pub lists_models: bool,
    /// Models shown before a list is fetched, or the whole list for a provider that can't list them.
    pub featured: Vec<String>,
    /// One line about the provider, for displays.
    pub note: Option<String>,
    /// Set for providers defined under `providers` in config.json.
    pub custom: bool,
    /// Makes media only (pictures, speech, video, sound): it has no chat models, so the model picker and new
    /// sessions leave it out.
    pub media_only: bool,
    /// Leeway's notes on its models that make media (each with what it takes in and makes), shown before its list
    /// is fetched and for models its list leaves out.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub known: Vec<ModelInfo>,
}

/// One model and what is known about it. Unknown fields are left out.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelInfo {
    /// The name sent to the API.
    pub id: String,
    /// A display name, where the provider gives one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Input tokens the model takes (its context window).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    /// Most tokens one reply can have.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    /// Whether it reasons (thinks) before answering.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<bool>,
    /// The reasoning effort levels it takes, weakest first (from [`EFFORT_LEVELS`]); empty when it takes none.
    /// None = not known (see [`effort_levels`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<String>>,
    /// The level it uses when none is sent, where known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    /// Whether it can call tools. A model that can't is no use as an agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<bool>,
    /// Whether it reads images.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vision: Option<bool>,
    /// USD per token.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pricing: Option<Pricing>,
    /// When the provider released it (Unix seconds), where it says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<i64>,
    /// What it takes in, for a model that makes media: `text`, `image`, `audio`, `video`. None for a chat model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<Vec<String>>,
    /// What it makes: `image`, `video`, `speech`, `sound`, `music`, or `text` from sound or video. None for a chat
    /// model, which makes text from text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// What one use of a model that makes media costs, in its own unit (per image, per second of video...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<UnitPrice>,
    /// Where the details came from: `api`, `built-in`, `config`, in the order they were merged.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

/// A price in US dollars for each `per`: `image`, `second`, `minute`, `1K characters`, `run`, or the unit a
/// provider's list names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnitPrice {
    pub usd: f64,
    pub per: String,
}

impl UnitPrice {
    /// `{"usd": 0.04, "per": "image"}`, as config.json and providers' lists give it.
    pub fn from_value(v: &Value) -> Option<UnitPrice> {
        let usd = v.get("usd").and_then(num).filter(|n| *n >= 0.0)?;
        let per = v.get("per").and_then(Value::as_str).map(str::trim).filter(|p| !p.is_empty())?;
        Some(UnitPrice { usd, per: per.to_string() })
    }
}

impl ModelInfo {
    pub fn new(id: impl Into<String>) -> ModelInfo {
        ModelInfo { id: id.into(), ..ModelInfo::default() }
    }

    /// Whether it is a chat model: it says nothing about making media, or makes text from what it is told (and
    /// perhaps from pictures or video too, as Gemini's models do).
    pub fn is_chat(&self) -> bool {
        match (&self.output, &self.input) {
            (None, _) => true,
            (Some(o), input) => o == "text" && input.as_ref().is_none_or(|i| i.iter().any(|x| x == "text")),
        }
    }

    /// Fill in from `other` what `other` knows (its set fields win), and note its source.
    pub fn merge(&mut self, other: &ModelInfo, source: &str) {
        macro_rules! take {
            ($f:ident) => {
                if other.$f.is_some() {
                    self.$f = other.$f.clone();
                }
            };
        }
        take!(name);
        take!(description);
        take!(context_window);
        take!(max_output_tokens);
        take!(reasoning);
        take!(efforts);
        take!(default_effort);
        take!(tools);
        take!(vision);
        take!(pricing);
        take!(created);
        take!(input);
        take!(output);
        take!(price);
        if !self.sources.iter().any(|s| s == source) {
            self.sources.push(source.to_string());
        }
    }

    /// Fill in only the fields that are still unknown.
    pub fn fill(&mut self, other: &ModelInfo, source: &str) {
        let before = self.clone();
        macro_rules! fill {
            ($f:ident) => {
                if self.$f.is_none() {
                    self.$f = other.$f.clone();
                }
            };
        }
        fill!(name);
        fill!(description);
        fill!(context_window);
        fill!(max_output_tokens);
        fill!(reasoning);
        fill!(efforts);
        fill!(default_effort);
        fill!(tools);
        fill!(vision);
        fill!(pricing);
        fill!(created);
        fill!(input);
        fill!(output);
        fill!(price);
        if *self != before && !self.sources.iter().any(|s| s == source) {
            self.sources.push(source.to_string());
        }
    }
}

/// Leeway's notes on a well-known model, by its own name (see [`meter::base_model`]). Only what can be stood behind
/// is filled in; the provider's list and config.json fill in the rest.
struct Known {
    model: &'static str,
    context: Option<u64>,
    output: Option<u64>,
    reasoning: Option<bool>,
    tools: Option<bool>,
    vision: Option<bool>,
}

const fn k(
    model: &'static str,
    context: Option<u64>,
    output: Option<u64>,
    reasoning: bool,
    vision: Option<bool>,
) -> Known {
    Known { model, context, output, reasoning: Some(reasoning), tools: Some(true), vision }
}

const KNOWN: &[Known] = &[
    k("gpt-6.2-astra", None, None, true, None),
    k("gpt-6.2-sol", None, None, true, None),
    k("gpt-6-astra", None, None, true, None),
    k("gpt-6-sol", None, None, true, None),
    k("gpt-6-luna", None, None, true, None),
    k("claude-fable-5-2", Some(1_000_000), Some(128_000), true, Some(true)),
    k("claude-opus-5-5", Some(1_000_000), Some(128_000), true, Some(true)),
    k("claude-opus-5", Some(1_000_000), Some(128_000), true, Some(true)),
    k("claude-sonnet-5-5", Some(1_000_000), Some(128_000), true, Some(true)),
    k("claude-sonnet-4-6", Some(1_000_000), Some(128_000), true, Some(true)),
    k("claude-haiku-5-5", Some(1_000_000), Some(128_000), true, Some(true)),
    k("claude-haiku-4-5", Some(200_000), Some(64_000), true, Some(true)),
    k("gemini-4-carbon", None, None, true, Some(true)),
    k("gemini-2.5-pro", Some(1_048_576), Some(65_536), true, Some(true)),
    k("gemini-2.5-flash", Some(1_048_576), Some(65_536), true, Some(true)),
    k("deepseek-v4-pro", None, None, true, None),
    k("deepseek-chat", Some(128_000), Some(8_000), false, Some(false)),
    k("deepseek-reasoner", Some(128_000), Some(64_000), true, Some(false)),
    k("kimi-k3", None, None, true, None),
    k("glm-5", None, None, true, None),
    k("grok-4", Some(256_000), None, true, Some(true)),
];

/// What Leeway knows about `model` without asking anyone: its notes and the built-in price.
pub fn known(model: &str) -> ModelInfo {
    let base = meter::base_model(model);
    let mut m = ModelInfo::new(model);
    if let Some(n) = KNOWN.iter().find(|n| n.model == base) {
        m.context_window = n.context;
        m.max_output_tokens = n.output;
        m.reasoning = n.reasoning;
        m.tools = n.tools;
        m.vision = n.vision;
    }
    if let Some(f) = effort_family(&base) {
        m.efforts = Some(f.levels.iter().map(|l| l.to_string()).collect());
        m.default_effort = f.default.map(str::to_string);
    }
    m.pricing = meter::builtin_pricing(model);
    if m != ModelInfo::new(model) {
        m.sources.push("built-in".into());
    }
    m
}

// ---- reasoning effort --------------------------------------------------------------------------------------------

/// Every effort level an API takes, weakest first. Each model takes some of them.
pub const EFFORT_LEVELS: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];

/// The levels offered for a model that reasons when its own levels aren't known.
pub const COMMON_EFFORTS: &[&str] = &["low", "medium", "high"];

/// The effort levels a family of models takes, by the start of its name (after [`meter::base_model`]).
struct EffortFamily {
    prefix: &'static str,
    levels: &'static [&'static str],
    default: Option<&'static str>,
}

const fn fam(prefix: &'static str, levels: &'static [&'static str], default: Option<&'static str>) -> EffortFamily {
    EffortFamily { prefix, levels, default }
}

const LOW_TO_MAX: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const LOW_TO_XHIGH: &[&str] = &["low", "medium", "high", "xhigh"];
const NONE_TO_MAX: &[&str] = &["none", "low", "medium", "high", "xhigh", "max"];
const NONE_TO_XHIGH: &[&str] = &["none", "low", "medium", "high", "xhigh"];
const NONE_TO_HIGH: &[&str] = &["none", "low", "medium", "high"];
const MINIMAL_TO_HIGH: &[&str] = &["minimal", "low", "medium", "high"];
const LOW_TO_HIGH: &[&str] = &["low", "medium", "high"];
const NO_EFFORT: &[&str] = &[];

/// The first family whose prefix the name starts with wins, so longer prefixes come first. Claude's 4.6 and later
/// models take `output_config.effort`; the earlier ones that think take a thinking budget, which Leeway sets from the
/// level (see [`claude_budget_thinking`]).
const EFFORT_FAMILIES: &[EffortFamily] = &[
    fam("gpt-6.3", LOW_TO_MAX, None),
    fam("gpt-6.2", LOW_TO_MAX, None),
    fam("gpt-6.1", LOW_TO_XHIGH, Some("medium")),
    fam("gpt-6-", LOW_TO_XHIGH, Some("medium")),
    fam("gpt-5.5", NONE_TO_MAX, Some("medium")),
    fam("gpt-5.4", NONE_TO_XHIGH, None),
    fam("gpt-5.3", NONE_TO_XHIGH, None),
    fam("gpt-5.2", NONE_TO_XHIGH, None),
    fam("gpt-5.1", NONE_TO_HIGH, None),
    fam("gpt-5-chat", NO_EFFORT, None),
    fam("gpt-5", MINIMAL_TO_HIGH, Some("medium")),
    fam("gpt-oss", LOW_TO_HIGH, Some("medium")),
    fam("o1", LOW_TO_HIGH, Some("medium")),
    fam("o3", LOW_TO_HIGH, Some("medium")),
    fam("o4", LOW_TO_HIGH, Some("medium")),
    fam("claude-fable-5", LOW_TO_MAX, Some("high")),
    fam("claude-mythos-5", LOW_TO_MAX, Some("high")),
    fam("claude-opus-5-5", LOW_TO_MAX, Some("medium")),
    fam("claude-opus-5", LOW_TO_MAX, Some("high")),
    fam("claude-opus-4-8", LOW_TO_MAX, Some("high")),
    fam("claude-opus-4-7", LOW_TO_MAX, Some("high")),
    fam("claude-opus-4-6", &["low", "medium", "high", "max"], Some("high")),
    fam("claude-sonnet-5-5", LOW_TO_MAX, Some("high")),
    fam("claude-sonnet-5", LOW_TO_MAX, Some("high")),
    fam("claude-sonnet-4-6", &["low", "medium", "high", "max"], Some("high")),
    fam("claude-haiku-5", LOW_TO_MAX, Some("medium")),
    fam("claude-opus-4", LOW_TO_HIGH, None),
    fam("claude-sonnet-4", LOW_TO_HIGH, None),
    fam("claude-haiku-4", LOW_TO_HIGH, None),
    fam("claude-3-7-sonnet", LOW_TO_HIGH, None),
    fam("claude-", NO_EFFORT, None),
    fam("gemini-2.5", LOW_TO_HIGH, None),
    fam("gemini-", LOW_TO_HIGH, None),
    fam("grok-3-mini", &["low", "high"], Some("low")),
    fam("grok-", NO_EFFORT, None),
    fam("deepseek-", NO_EFFORT, None),
    fam("kimi-", NO_EFFORT, None),
    fam("glm-", NO_EFFORT, None),
];

/// Claude names are compared with hyphens (OpenRouter writes `claude-opus-4.6`).
fn effort_name(base: &str) -> String {
    if base.starts_with("claude-") {
        base.replace('.', "-")
    } else {
        base.to_string()
    }
}

fn effort_family(base: &str) -> Option<&'static EffortFamily> {
    let name = effort_name(base);
    EFFORT_FAMILIES.iter().find(|f| name.starts_with(f.prefix))
}

/// Whether a Claude model thinks with a token budget (`thinking.budget_tokens`) rather than adaptive thinking and
/// `output_config.effort`: the models before 4.6.
pub fn claude_budget_thinking(model: &str) -> bool {
    let name = effort_name(&meter::base_model(model));
    ["claude-opus-4-5", "claude-opus-4-1", "claude-sonnet-4-5", "claude-haiku-4-5", "claude-3-7-sonnet"]
        .iter()
        .any(|p| name.starts_with(p))
        || name == "claude-opus-4"
        || name.starts_with("claude-opus-4-2")
        || name == "claude-sonnet-4"
        || name.starts_with("claude-sonnet-4-2")
}

/// The effort levels to offer for `m`: its own; the common three for a model said to reason whose levels aren't
/// known; none otherwise.
pub fn effort_levels(m: &ModelInfo) -> Vec<String> {
    match &m.efforts {
        Some(levels) => levels.clone(),
        None if m.reasoning == Some(true) => COMMON_EFFORTS.iter().map(|l| l.to_string()).collect(),
        None => vec![],
    }
}

fn effort_rank(level: &str) -> Option<usize> {
    EFFORT_LEVELS.iter().position(|l| *l == level)
}

/// The level to send when `wanted` is picked for `m`: `wanted` where the model takes it, else the nearest level it
/// does take (the higher one on a tie), else its default. None when it takes no effort at all, so a level picked for
/// one model never breaks a request to another.
pub fn fit_effort(m: &ModelInfo, wanted: Option<&str>) -> Option<String> {
    let wanted = wanted.map(str::trim).filter(|w| !w.is_empty())?;
    let levels = effort_levels(m);
    if levels.iter().any(|l| l == wanted) {
        return Some(wanted.to_string());
    }
    let Some(want) = effort_rank(wanted) else { return m.default_effort.clone().filter(|d| levels.contains(d)) };
    levels
        .iter()
        .filter_map(|l| effort_rank(l).map(|r| (r.abs_diff(want), std::cmp::Reverse(r), l)))
        .min()
        .map(|(_, _, l)| l.clone())
}

// ---- models.dev ------------------------------------------------------------------------------------------------

/// Where models.dev's catalog is cached, as Leeway reads it: `{"fetched_at": .., "providers": {ID: [ModelInfo]}}`.
pub fn models_dev_path() -> PathBuf {
    crate::config::home().join("cache").join("models.dev.json")
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct ModelsDev {
    fetched_at: f64,
    providers: std::collections::BTreeMap<String, Vec<ModelInfo>>,
}

/// Read models.dev's `api.json` (`{PROVIDER: {"models": {ID: {"name", "cost": {"input", "output", "cache_read",
/// "cache_write"}, "limit": {"context", "output"}, "reasoning", "tool_call", "attachment", "modalities"}}}}`, prices
/// in USD per million tokens) into each provider's models.
pub fn parse_models_dev(v: &Value) -> std::collections::BTreeMap<String, Vec<ModelInfo>> {
    let mut out = std::collections::BTreeMap::new();
    let Some(providers) = v.as_object() else { return out };
    for (pid, p) in providers {
        let Some(models) = p.get("models").and_then(Value::as_object) else { continue };
        let mut list = vec![];
        for (key, m) in models {
            let id = m.get("id").and_then(Value::as_str).unwrap_or(key);
            let mut info = ModelInfo::new(id);
            info.name = str_of(m, "name").filter(|n| n != id);
            if let Some(l) = m.get("limit") {
                info.context_window = l.get("context").and_then(Value::as_u64).filter(|n| *n > 0);
                info.max_output_tokens = l.get("output").and_then(Value::as_u64).filter(|n| *n > 0);
            }
            info.reasoning = m.get("reasoning").and_then(Value::as_bool);
            info.tools = m.get("tool_call").and_then(Value::as_bool);
            let images =
                m.pointer("/modalities/input").and_then(Value::as_array).map(|a| a.iter().any(|x| x == "image"));
            info.vision = images.or_else(|| m.get("attachment").and_then(Value::as_bool));
            // A model that makes no text makes media: what it takes in and makes, as Leeway names them.
            let outs: Vec<&str> = m
                .pointer("/modalities/output")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if !outs.is_empty() && !outs.contains(&"text") {
                let name = |x: &str| if x == "audio" { "speech".to_string() } else { x.to_string() };
                let ins: Vec<String> = m
                    .pointer("/modalities/input")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).filter(|x| *x != "pdf").map(str::to_string).collect())
                    .unwrap_or_default();
                info.output = Some(name(outs[0]));
                info.input = (!ins.is_empty()).then_some(ins);
            }
            if let Some(c) = m.get("cost") {
                let mut prices = json!({});
                for (from, to) in [
                    ("input", "input"),
                    ("output", "output"),
                    ("cache_read", "cached_input"),
                    ("cache_write", "cache_write"),
                ] {
                    if let Some(n) = c.get(from).and_then(num) {
                        prices[to] = json!(n);
                    }
                }
                info.pricing = per_million(&prices);
            }
            list.push(info);
        }
        out.insert(pid.clone(), list);
    }
    out
}

/// Keep models.dev's catalog (its parsed `api.json`), fetched at `fetched_at`.
pub fn write_models_dev(raw: &Value, fetched_at: f64) -> anyhow::Result<()> {
    let providers = parse_models_dev(raw);
    anyhow::ensure!(!providers.is_empty(), "models.dev's answer had no providers");
    let path = models_dev_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, serde_json::to_string(&ModelsDev { fetched_at, providers })?)?;
    *MODELS_DEV.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(())
}

/// When the cached catalog was fetched, if there is one.
pub fn models_dev_fetched_at() -> Option<f64> {
    with_models_dev(|c| c.fetched_at)
}

// The cached catalog, read once per change of the file.
type Loaded = Option<(Option<std::time::SystemTime>, PathBuf, std::sync::Arc<ModelsDev>)>;
static MODELS_DEV: std::sync::Mutex<Loaded> = std::sync::Mutex::new(None);

fn with_models_dev<T>(f: impl FnOnce(&ModelsDev) -> T) -> Option<T> {
    let path = models_dev_path();
    let modified = std::fs::metadata(&path).ok()?.modified().ok();
    let mut slot = MODELS_DEV.lock().unwrap_or_else(|e| e.into_inner());
    let stale = !matches!(&*slot, Some((m, p, _)) if *m == modified && *p == path);
    if stale {
        let c: ModelsDev = serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
        *slot = Some((modified, path, std::sync::Arc::new(c)));
    }
    slot.as_ref().map(|(_, _, c)| f(c))
}

/// models.dev's names for Leeway's built-in providers and presets.
fn models_dev_ids(provider: &str) -> &'static [&'static str] {
    match provider {
        "openai-responses" | "openai-chat" | "chatgpt" => &["openai"],
        "anthropic" => &["anthropic"],
        "bedrock" => &["amazon-bedrock"],
        "vertex" => &["google-vertex", "google-vertex-anthropic"],
        "azure-openai" => &["azure"],
        "gemini" => &["google"],
        "deepseek" => &["deepseek"],
        "xai" => &["xai"],
        "mistral" => &["mistral"],
        "groq" => &["groq"],
        "together" => &["togetherai"],
        "fireworks" => &["fireworks-ai"],
        "openrouter" => &["openrouter"],
        _ => &[],
    }
}

/// models.dev's whole list for `provider`, from the cached catalog: what a gateway serves when its own API can't be
/// asked (OpenRouter's list needs a key). None when nothing is cached for it.
pub fn models_dev_list(provider: &str) -> Option<Vec<ModelInfo>> {
    with_models_dev(|c| {
        let mut out: Vec<ModelInfo> = vec![];
        for pid in models_dev_ids(provider) {
            for m in c.providers.get(*pid).into_iter().flatten() {
                if !out.iter().any(|x| x.id == m.id) {
                    out.push(m.clone());
                }
            }
        }
        out
    })
    .filter(|l| !l.is_empty())
}

/// The model makers' own lists, searched for a model a gateway or a custom endpoint serves under its usual name.
const MAKERS: &[&str] =
    &["openai", "anthropic", "google", "deepseek", "xai", "mistral", "moonshotai", "zai", "alibaba"];

/// What models.dev's cached catalog says of `model` as `provider` serves it: its own list first, then the model
/// makers' lists under the model's usual name (for a gateway or a custom endpoint). None for Ollama and LM Studio,
/// whose models run on this computer, or when nothing matches or nothing is cached.
pub fn models_dev_info(provider: &str, model: &str) -> Option<ModelInfo> {
    if matches!(provider, "ollama" | "lmstudio") {
        return None;
    }
    with_models_dev(|c| {
        let find = |pid: &str, id: &str| c.providers.get(pid)?.iter().find(|m| m.id.eq_ignore_ascii_case(id)).cloned();
        for pid in models_dev_ids(provider) {
            if let Some(m) = find(pid, model) {
                return Some(m);
            }
        }
        let slug = model.rsplit('/').next().unwrap_or(model);
        let base = meter::base_model(model);
        MAKERS.iter().find_map(|pid| find(pid, model).or_else(|| find(pid, slug)).or_else(|| find(pid, &base)))
    })
    .flatten()
    .map(|mut m| {
        m.id = model.to_string();
        m
    })
}

/// A model list as a display gets it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelList {
    pub provider: String,
    pub models: Vec<ModelInfo>,
    /// When the list was fetched from the provider (Unix seconds); None when it wasn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<f64>,
    /// Why the last fetch failed, if it did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The cached list of `provider`'s models.
pub fn cache_path(provider: &str) -> PathBuf {
    let safe: String =
        provider.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    crate::config::home().join("cache").join("models").join(format!("{safe}.json"))
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Cached {
    fetched_at: f64,
    models: Vec<ModelInfo>,
}

/// What a provider's models make, as Settings > Providers filters them, in a fixed order.
pub const TAGS: [&str; 9] =
    ["Chat", "Speech to text", "Video to text", "Speech", "Images", "Video", "Sound", "Local", "Hosted"];

/// A provider's tags: what `models` make (a chat provider makes chat even before its list is read), and `Local`
/// when it answers at an address on this computer or its network (`api_base`), else `Hosted`.
pub fn tags(media_only: bool, models: &[ModelInfo], api_base: Option<&str>, auth: &str) -> Vec<String> {
    let mut has: Vec<&str> = Vec::new();
    if !media_only {
        has.push("Chat");
    }
    for m in models {
        let input = m.input.as_deref().unwrap_or_default();
        let takes = |x: &str| input.iter().any(|i| i == x);
        let tag = match m.output.as_deref() {
            _ if m.is_chat() => "Chat",
            Some("text") if takes("audio") => "Speech to text",
            Some("text") if takes("video") => "Video to text",
            Some("speech") => "Speech",
            Some("audio") if takes("text") => "Speech",
            Some("image") => "Images",
            Some("video") => "Video",
            Some("sound" | "music") => "Sound",
            _ => continue,
        };
        has.push(tag);
    }
    has.push(if is_local(api_base) || auth == "optional-key" { "Local" } else { "Hosted" });
    TAGS.iter().filter(|t| has.contains(t)).map(|t| (*t).to_string()).collect()
}

/// Whether `api_base` is on this computer or its own network: localhost, a loopback or private address, or a
/// `.local` name.
fn is_local(api_base: Option<&str>) -> bool {
    let Some(base) = api_base else { return false };
    let rest = base.split_once("://").map_or(base, |(_, r)| r);
    let host = rest.split(['/', '?']).next().unwrap_or("");
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host
            .rsplit_once(':')
            .map_or(host, |(h, port)| if port.chars().all(|c| c.is_ascii_digit()) { h } else { host }),
    };
    let host = host.to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => {
            ip.is_loopback() || ip.is_private() || ip.is_unspecified() || ip.is_link_local()
        }
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Err(_) => false,
    }
}

/// The cached list and when it was fetched.
pub fn read_cache(provider: &str) -> Option<(Vec<ModelInfo>, f64)> {
    read_cache_at(&cache_path(provider))
}

fn read_cache_at(path: &Path) -> Option<(Vec<ModelInfo>, f64)> {
    let c: Cached = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    Some((c.models, c.fetched_at))
}

pub fn write_cache(provider: &str, models: &[ModelInfo], fetched_at: f64) -> anyhow::Result<()> {
    let path = cache_path(provider);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let c = Cached { fetched_at, models: models.to_vec() };
    std::fs::write(path, serde_json::to_string_pretty(&c)?)?;
    Ok(())
}

/// Forget the cached list, after the provider's address, key or headers changed.
pub fn clear_cache(provider: &str) {
    let _ = std::fs::remove_file(cache_path(provider));
}

/// A provider the person defines, or adjusts, under `providers.NAME` in config.json:
///
/// ```json
/// {"providers": {"my-gateway": {"type": "openai-chat", "label": "My gateway",
///                               "api_base": "https://llm.example.com/v1", "api_key_env": "MY_GATEWAY_KEY",
///                               "default_model": "big", "list_models": true,
///                               "headers": {"X-Team": "search", "X-Gateway-Key": "$MY_GATEWAY_TOKEN"},
///                               "picker": ["big"],
///                               "models": {"big": {"context_window": 200000, "reasoning": true,
///                                                  "pricing_per_million": {"input": 3, "output": 15}}}}}}
/// ```
///
/// Without `type`, the entry adjusts the provider with that name: its models, and any of its label, address, key
/// variable, headers, key and header commands and default model.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProviderEntry {
    pub name: String,
    /// The built-in provider whose API it speaks; None for an entry that only adds models.
    pub kind: Option<String>,
    pub label: Option<String>,
    pub api_base: Option<String>,
    pub api_key_env: Option<String>,
    /// Where its model list is asked for, when that isn't `api_base` + `/models`.
    pub models_url: Option<String>,
    pub default_model: Option<String>,
    /// Whether to ask the API for its models (default: yes, where the API can list them).
    pub list_models: Option<bool>,
    pub models: Vec<ModelInfo>,
    /// Extra HTTP headers sent with every request to it; a value `$NAME` is read from the saved key or the
    /// environment variable NAME.
    pub headers: std::collections::BTreeMap<String, String>,
    /// The models offered in the model picker; None leaves the picker as it was (the default model only).
    pub picker: Option<Vec<String>>,
    /// A command that prints its API key, run when a call needs the key.
    pub api_key_command: Option<String>,
    /// A command that prints extra headers, as a JSON object or `Name: value` lines.
    pub headers_command: Option<String>,
    /// Seconds a command's output is reused before it runs again.
    pub key_command_ttl_s: Option<u64>,
    /// The media API it speaks, when its own API doesn't say (`gemini` for Google's own API behind a gateway).
    pub media_api: Option<String>,
}

fn str_of(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// Read a model's details as config.json or a cache writes them.
pub fn model_from_config(id: &str, v: &Value) -> ModelInfo {
    let mut m = ModelInfo::new(id);
    m.name = str_of(v, "name");
    m.description = str_of(v, "description");
    m.context_window = v.get("context_window").and_then(Value::as_u64);
    m.max_output_tokens = v.get("max_output_tokens").and_then(Value::as_u64);
    m.reasoning = v.get("reasoning").and_then(Value::as_bool);
    m.efforts = v
        .get("efforts")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect());
    m.default_effort = str_of(v, "default_effort");
    m.tools = v.get("tools").and_then(Value::as_bool);
    m.vision = v.get("vision").and_then(Value::as_bool);
    if let Some(p) = v.get("pricing_per_million") {
        m.pricing = per_million(p);
    } else if let Some(p) = v.get("pricing_per_token") {
        m.pricing = serde_json::from_value(p.clone()).ok();
    }
    m.input = match v.get("input") {
        Some(Value::String(s)) => Some(vec![s.trim().to_ascii_lowercase()]),
        Some(Value::Array(a)) => Some(
            a.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect(),
        ),
        _ => None,
    };
    m.output = str_of(v, "output").map(|s| s.to_ascii_lowercase());
    m.price = v.get("price").and_then(UnitPrice::from_value);
    m
}

/// `{"input": 3, "output": 15, "cached_input": 0.3, "cache_write": 3.75}` in USD per million tokens.
pub fn per_million(v: &Value) -> Option<Pricing> {
    let get = |k: &str| v.get(k).and_then(num);
    let input = get("input")?;
    let output = get("output")?;
    Some(Pricing {
        input: input / 1e6,
        cached_input: get("cached_input").unwrap_or(input) / 1e6,
        cache_write: get("cache_write").map(|w| w / 1e6),
        output: output / 1e6,
        long: None,
        long_above: None,
    })
}

/// A number, or a string holding one (some APIs send prices as strings).
pub fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|f: &f64| f.is_finite() && *f >= 0.0)
}

/// The entries under `providers` in config.json, in name order.
pub fn provider_entries(config: &Config) -> Vec<ProviderEntry> {
    config
        .providers
        .iter()
        .filter_map(|(name, v)| {
            let v = v.as_object()?;
            let v = Value::Object(v.clone());
            let models = match v.get("models") {
                Some(Value::Object(m)) => m.iter().map(|(id, d)| model_from_config(id, d)).collect(),
                Some(Value::Array(a)) => a
                    .iter()
                    .filter_map(|d| match d {
                        Value::String(id) => Some(ModelInfo::new(id.trim())),
                        Value::Object(_) => str_of(d, "id").map(|id| model_from_config(&id, d)),
                        _ => None,
                    })
                    .collect(),
                _ => vec![],
            };
            Some(ProviderEntry {
                name: name.clone(),
                kind: str_of(&v, "type"),
                label: str_of(&v, "label"),
                api_base: str_of(&v, "api_base"),
                api_key_env: str_of(&v, "api_key_env"),
                models_url: str_of(&v, "models_url"),
                default_model: str_of(&v, "default_model"),
                list_models: v.get("list_models").and_then(Value::as_bool),
                models,
                headers: v
                    .get("headers")
                    .and_then(Value::as_object)
                    .map(|h| {
                        h.iter()
                            .filter_map(|(k, v)| Some((k.trim().to_string(), v.as_str()?.trim().to_string())))
                            .filter(|(k, _)| !k.is_empty())
                            .collect()
                    })
                    .unwrap_or_default(),
                api_key_command: str_of(&v, "api_key_command"),
                headers_command: str_of(&v, "headers_command"),
                key_command_ttl_s: v.get("key_command_ttl_s").and_then(Value::as_u64),
                media_api: str_of(&v, "media_api"),
                picker: v.get("picker").and_then(Value::as_array).map(|a| {
                    let mut ids: Vec<String> = vec![];
                    for id in a.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                        if !ids.iter().any(|x| x == id) {
                            ids.push(id.to_string());
                        }
                    }
                    ids
                }),
            })
        })
        .collect()
}

/// `provider`'s entry in config.json, if it has one.
pub fn provider_entry(config: &Config, provider: &str) -> Option<ProviderEntry> {
    provider_entries(config).into_iter().find(|e| e.name == provider)
}

/// Put a provider's models together: the featured and known models, then a fetched list (if any), then the
/// person's own entries. The order is the fetched list's (newest first where it says when), then the rest.
pub fn assemble(meta: &ProviderMeta, fetched: Option<&[ModelInfo]>, entry: Option<&ProviderEntry>) -> Vec<ModelInfo> {
    assemble_from(meta, fetched, "api", entry)
}

fn assemble_from(
    meta: &ProviderMeta,
    fetched: Option<&[ModelInfo]>,
    source: &str,
    entry: Option<&ProviderEntry>,
) -> Vec<ModelInfo> {
    let mut out: Vec<ModelInfo> = vec![];
    let push = |m: ModelInfo, out: &mut Vec<ModelInfo>, source: &str| match out.iter_mut().find(|x| x.id == m.id) {
        Some(x) => x.merge(&m, source),
        None => {
            let mut fresh = ModelInfo::new(m.id.clone());
            fresh.merge(&m, source);
            out.push(fresh)
        }
    };
    if let Some(list) = fetched {
        let mut list = list.to_vec();
        if list.iter().any(|m| m.created.is_some()) {
            list.sort_by(|a, b| b.created.unwrap_or(0).cmp(&a.created.unwrap_or(0)).then(a.id.cmp(&b.id)));
        }
        for m in list {
            push(m, &mut out, source);
        }
    }
    let mut featured: Vec<String> = meta.featured.clone();
    if let Some(d) = &meta.default_model {
        if !featured.contains(d) {
            featured.insert(0, d.clone());
        }
    }
    for id in featured {
        if !out.iter().any(|m| m.id == id) {
            out.push(ModelInfo::new(id));
        }
    }
    // What Leeway knows its media models do, for those its list leaves out or says nothing about.
    for k in &meta.known {
        match out.iter_mut().find(|x| x.id == k.id) {
            Some(x) => {
                x.fill(k, "built-in");
                // A chat model that also watches video takes video as well.
                if let (Some(have), Some(more)) = (x.input.as_mut(), k.input.as_ref()) {
                    for i in more {
                        if !have.contains(i) {
                            have.push(i.clone());
                        }
                    }
                }
            }
            None => out.push(k.clone()),
        }
    }
    // Leeway's notes, then models.dev's catalog, fill only what the provider didn't say.
    for m in out.iter_mut() {
        let k = known(&m.id);
        if !k.sources.is_empty() {
            m.fill(&k, "built-in");
        }
        if let Some(d) = models_dev_info(&meta.name, &m.id) {
            m.fill(&d, "models.dev");
        }
    }
    if let Some(e) = entry {
        for m in &e.models {
            push(m.clone(), &mut out, "config");
        }
    }
    out.sort_by_key(|m| m.sources.first().map(|s| s != source).unwrap_or(true) as u8);
    out
}

/// Find `model` in `provider`'s cached list or Leeway's notes, merged with the person's own entry. Used to price a
/// session and to show its context window when config.json doesn't say.
pub fn lookup(config: &Config, provider: &str, model: &str) -> ModelInfo {
    let mut m = known(model);
    let entry = provider_entry(config, provider);
    if let Some(d) = models_dev_info(provider, model) {
        m.fill(&d, "models.dev");
    }
    if let Some((list, _)) = read_cache(provider) {
        if let Some(found) = list.iter().find(|x| x.id == model) {
            m.merge(found, "api");
        }
    }
    if let Some(e) = entry {
        if let Some(found) = e.models.iter().find(|x| x.id == model) {
            m.merge(found, "config");
        }
    }
    m
}

/// Whether a cached list fetched at `fetched_at` is still fresh at `now`.
pub fn fresh(fetched_at: f64, now: f64) -> bool {
    now - fetched_at < CACHE_MAX_AGE_S && fetched_at <= now + 60.0
}

/// The model a helper (a subagent or a thread) runs on, with the reasoning effort to send.
#[derive(Clone, Debug, PartialEq)]
pub struct HelperModel {
    pub provider: String,
    pub model: String,
    pub reasoning_effort: Option<String>,
}

/// Split `"provider/model"` where the part before the first slash is a provider in `providers`; anything else is a
/// model on `default_provider` (model names such as `anthropic/claude-x` on OpenRouter have slashes too).
pub fn split_model(value: &str, default_provider: &str, providers: &[String]) -> (String, String) {
    let value = value.trim();
    if let Some((p, m)) = value.split_once('/') {
        if providers.iter().any(|x| x == p) && !m.trim().is_empty() {
            return (p.to_string(), m.trim().to_string());
        }
    }
    (default_provider.to_string(), value.to_string())
}

/// The settings a subagent on `choice` gets: the session's own, with the provider, model and effort swapped. Settings that
/// belong to the session's provider (its address, key variable, request fields, price, window) are dropped when the
/// provider changes; the model's price and window are looked up again.
pub fn subagent_config(parent: &Config, choice: &HelperModel) -> Config {
    let mut c = parent.clone();
    c.select_provider(&choice.provider);
    if choice.provider != parent.provider || choice.model != parent.model {
        c.pricing_per_token = None;
        c.context_window = None;
    }
    c.model = choice.model.clone();
    // The helper's own effort, or none (its model's default): the session's may not suit another model.
    c.reasoning_effort = choice.reasoning_effort.clone();
    c.subagents = false;
    c.threads = false;
    c.plan = false;
    c.artifacts = false;
    c.artifacts_auto = false;
    c.canvas = false;
    c.compaction = parent.compaction.clone();
    c
}

/// A model list as JSON for displays, with prices per million tokens as well.
pub fn to_display(m: &ModelInfo) -> Value {
    let mut v = serde_json::to_value(m).unwrap_or(Value::Null);
    if let Some(o) = v.as_object_mut() {
        o.insert("efforts".into(), json!(effort_levels(m)));
    }
    if let (Some(p), Some(o)) = (&m.pricing, v.as_object_mut()) {
        let r = |x: f64| (x * 1e6 * 10_000.0).round() / 10_000.0;
        let mut per = Map::new();
        per.insert("input".into(), json!(r(p.input)));
        per.insert("cached_input".into(), json!(r(p.cached_input)));
        if let Some(w) = p.cache_write {
            per.insert("cache_write".into(), json!(r(w)));
        }
        per.insert("output".into(), json!(r(p.output)));
        if let (Some(l), Some(above)) = (&p.long, p.long_above) {
            per.insert("long".into(), json!({"above_tokens": above, "input": r(l.input), "output": r(l.output)}));
        }
        o.insert("price_per_million".into(), Value::Object(per));
    }
    v
}

/// When to ask a provider for its models.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fetch {
    /// Use the cached list only.
    Never,
    /// Ask when there is no cached list or it is older than a day.
    IfStale,
    /// Ask now.
    Always,
}

/// Every registered provider, with the ones defined in config.json marked.
pub fn providers(registry: &crate::plugin::Registry) -> Vec<ProviderMeta> {
    registry.provider_names().iter().filter_map(|n| registry.provider_meta(n)).collect()
}

/// The settings to list or check `provider`'s models with: the session's own, without overrides for another provider.
pub fn config_for(config: &Config, provider: &str) -> Config {
    let mut c = config.clone();
    c.select_provider(provider);
    c
}

/// Send `model` on `provider` one tiny request (a short question, a small output limit, no tools, no retries), to
/// learn whether it answers before it joins the model picker. `config` is the session's settings; the provider's
/// own address and key are used. Err says, in a line, why it didn't answer.
pub fn check_model(
    registry: &crate::plugin::Registry,
    config: &Config,
    provider: &str,
    model: &str,
) -> Result<(), String> {
    let model = model.trim();
    if model.is_empty() {
        return Err("No model named.".into());
    }
    if registry.provider_factory(provider).is_none() {
        return Err(format!("Unknown provider {provider:?}."));
    }
    let mut c = config_for(config, provider);
    c.model = model.to_string();
    // A reasoning model may spend the whole limit thinking; a cut-off answer still shows the model works.
    c.max_output_tokens = Some(256);
    c.reasoning_effort = None;
    c.stream = false;
    c.request_max_retries = 0;
    c.request_timeout_s = c.request_timeout_s.clamp(1, 60);
    let p = registry.provider(&c).map_err(|e| e.to_string())?;
    let items = [crate::item::Item::user_text("Reply with the word OK.")];
    let req = crate::provider::Request {
        system: "Answer in one word.",
        items: &items,
        tools: &[],
        config: &c,
        session_id: "leeway-model-check",
    };
    p.complete(&req).map(|_| ()).map_err(|e| check_error(&e))
}

/// One line on why a model check failed: the API's own message where it gives one.
fn check_error(e: &crate::provider::ProviderError) -> String {
    use crate::provider::ProviderError as E;
    let said = |body: &str| -> String {
        let v: Option<Value> = serde_json::from_str(body).ok();
        let msg = v.as_ref().and_then(|v| {
            [v.pointer("/error/message"), v.pointer("/message"), v.pointer("/error"), v.pointer("/detail")]
                .into_iter()
                .flatten()
                .find_map(|m| m.as_str().map(str::to_string))
        });
        let text = msg.unwrap_or_else(|| body.trim().to_string());
        let line = text.lines().next().unwrap_or("").trim().to_string();
        if line.chars().count() > 200 {
            format!("{}…", line.chars().take(200).collect::<String>())
        } else {
            line
        }
    };
    match e {
        E::Http { status, body, .. } => {
            let why = said(body);
            let lead = match status {
                401 | 403 => "The provider refused the key",
                404 => "The provider doesn't know this model",
                429 => "The provider is limiting requests",
                s if *s >= 500 => "The provider had an error",
                _ => "The provider refused the request",
            };
            if why.is_empty() {
                format!("{lead} (HTTP {status}).")
            } else {
                format!("{lead} (HTTP {status}): {why}")
            }
        }
        E::Network(s) => format!("No answer from the provider: {}", said(s)),
        E::Other(s) => said(s),
        E::Cancelled => "Stopped.".into(),
    }
}

/// `provider`'s models, fetched from its API as `fetch` says, merged with Leeway's notes and the person's entries.
/// A failed fetch keeps the cached list and says why in `error`.
pub fn models(
    registry: &crate::plugin::Registry,
    config: &Config,
    provider: &str,
    fetch: Fetch,
) -> anyhow::Result<ModelList> {
    let factory =
        registry.provider_factory(provider).ok_or_else(|| anyhow::anyhow!("unknown provider {provider:?}"))?;
    Ok(models_of(factory.as_ref(), config, provider, fetch))
}

/// [`models`] for a provider whose factory is at hand.
pub fn models_of(
    factory: &dyn crate::provider::ProviderFactory,
    config: &Config,
    provider: &str,
    fetch: Fetch,
) -> ModelList {
    let meta = factory.meta(provider);
    let entry = provider_entry(config, provider);
    let can_list = meta.lists_models && entry.as_ref().and_then(|e| e.list_models) != Some(false);
    let mut cached = read_cache(provider);
    let now = crate::util::now();
    let ask = can_list
        && match fetch {
            Fetch::Never => false,
            Fetch::IfStale => cached.as_ref().is_none_or(|(_, at)| !fresh(*at, now)),
            Fetch::Always => true,
        };
    let mut error = None;
    if ask {
        match factory.list_models(&config_for(config, provider)) {
            Ok(list) => {
                let _ = write_cache(provider, &list, now);
                cached = Some((list, now));
            }
            Err(e) => error = Some(e),
        }
    }
    let fetched = cached.as_ref().filter(|_| can_list).map(|(l, _)| l.as_slice());
    // Never listed (no key yet, say): a gateway's models as models.dev knows them, rather than an empty list.
    let known_list = if can_list && fetched.is_none() && matches!(provider, "openrouter") {
        models_dev_list(provider)
    } else {
        None
    };
    let models = match &known_list {
        Some(list) => assemble_from(&meta, Some(list), "models.dev", entry.as_ref()),
        None => assemble(&meta, fetched, entry.as_ref()),
    };
    ModelList {
        provider: provider.to_string(),
        models,
        fetched_at: cached.filter(|_| can_list).map(|(_, at)| at),
        error,
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_provider_is_tagged_by_what_it_makes_and_where_it_runs() {
        let m = |input: &[&str], output: &str| ModelInfo {
            id: "m".into(),
            input: Some(input.iter().map(|s| s.to_string()).collect()),
            output: Some(output.into()),
            ..ModelInfo::default()
        };
        let media = [m(&["audio"], "text"), m(&["text"], "image"), m(&["image"], "video"), m(&["text"], "speech")];
        assert_eq!(
            tags(true, &media, Some("https://api.example.com/v1"), "key"),
            ["Speech to text", "Speech", "Images", "Video", "Hosted"]
        );
        assert_eq!(tags(false, &[], Some("http://localhost:11434/v1"), "key"), ["Chat", "Local"]);
        assert_eq!(tags(false, &[], Some("http://192.168.1.20:8000"), "key"), ["Chat", "Local"]);
        assert_eq!(tags(false, &[], Some("http://[::1]:8080/v1"), "key"), ["Chat", "Local"]);
        assert_eq!(tags(false, &[], None, "optional-key"), ["Chat", "Local"]);
        assert_eq!(tags(false, &[], None, "cloud"), ["Chat", "Hosted"]);
    }

    use super::*;

    fn meta() -> ProviderMeta {
        ProviderMeta {
            name: "anthropic".into(),
            default_model: Some("claude-opus-5-5".into()),
            featured: vec!["claude-haiku-4-5".into()],
            ..Default::default()
        }
    }

    #[test]
    fn chat_and_media_models_share_one_list() {
        let io = |id: &str, input: &[&str], output: &str| ModelInfo {
            input: Some(input.iter().map(|s| s.to_string()).collect()),
            output: Some(output.into()),
            ..ModelInfo::new(id)
        };
        let meta = ProviderMeta {
            name: "gemini".into(),
            featured: vec!["gemini-2.5-flash".into()],
            known: vec![io("gemini-2.5-flash", &["video", "text"], "text"), io("veo-3", &["text"], "video")],
            ..Default::default()
        };
        let config = Config::layered(&[json!({"providers": {"gemini": {"models": {
            "my-voice": {"input": "text", "output": "speech", "price": {"usd": 0.03, "per": "1K characters"}}}}}})])
        .unwrap();
        let entry = provider_entry(&config, "gemini");
        let list = assemble(&meta, Some(&[ModelInfo::new("gemini-2.5-flash")]), entry.as_ref());
        let flash = list.iter().find(|m| m.id == "gemini-2.5-flash").unwrap();
        // A chat model that watches video is still a chat model.
        assert!(flash.is_chat() && flash.input.as_ref().unwrap().contains(&"video".to_string()));
        assert!(!list.iter().find(|m| m.id == "veo-3").unwrap().is_chat());
        let voice = list.iter().find(|m| m.id == "my-voice").unwrap();
        assert!(!voice.is_chat());
        assert_eq!(voice.price, Some(UnitPrice { usd: 0.03, per: "1K characters".into() }));
        // A model that only hears speech isn't one to chat with.
        assert!(!io("whisper", &["audio"], "text").is_chat());
    }

    #[test]
    fn known_models_have_notes_and_prices() {
        let m = known("global.anthropic.claude-haiku-4-5");
        assert_eq!(m.context_window, Some(200_000));
        assert_eq!(m.reasoning, Some(true));
        assert!(m.pricing.is_some());
        assert_eq!(m.sources, vec!["built-in"]);
        assert!(known("my-local-model").sources.is_empty());
    }

    #[test]
    fn the_api_wins_over_notes_and_config_wins_over_both() {
        let mut api = ModelInfo::new("claude-haiku-4-5");
        api.context_window = Some(300_000);
        api.name = Some("Claude Haiku 4.5".into());
        api.created = Some(10);
        let mut newer = ModelInfo::new("claude-new");
        newer.created = Some(20);
        let entry = ProviderEntry {
            name: "anthropic".into(),
            models: vec![
                model_from_config("claude-haiku-4-5", &json!({"max_output_tokens": 1000})),
                model_from_config("mine", &json!({"pricing_per_million": {"input": 1, "output": "2"}})),
            ],
            ..Default::default()
        };
        let list = assemble(&meta(), Some(&[api, newer]), Some(&entry));
        let ids: Vec<&str> = list.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["claude-new", "claude-haiku-4-5", "claude-opus-5-5", "mine"]);
        let haiku = &list[1];
        assert_eq!(haiku.context_window, Some(300_000));
        assert_eq!(haiku.max_output_tokens, Some(1000));
        assert_eq!(haiku.reasoning, Some(true));
        assert_eq!(haiku.sources, vec!["api", "built-in", "config"]);
        let mine = &list[3];
        assert!((mine.pricing.as_ref().unwrap().output - 2e-6).abs() < 1e-15);
        assert_eq!(to_display(mine)["price_per_million"]["output"], 2.0);
    }

    #[test]
    fn without_a_fetched_list_the_featured_models_show() {
        let list = assemble(&meta(), None, None);
        let ids: Vec<&str> = list.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["claude-opus-5-5", "claude-haiku-4-5"]);
    }

    #[test]
    fn config_entries_parse() {
        let c = Config::layered(&[json!({"providers": {
            "gw": {"type": "openai-chat", "api_base": "https://x/v1", "models": ["a", {"id": "b", "reasoning": true}]},
            "anthropic": {"models": {"c": {"context_window": 5}}},
            "bad": 3
        }})])
        .unwrap();
        let e = provider_entries(&c);
        assert_eq!(e.len(), 2);
        let gw = e.iter().find(|x| x.name == "gw").unwrap();
        assert_eq!(gw.kind.as_deref(), Some("openai-chat"));
        assert_eq!(gw.models.len(), 2);
        assert_eq!(gw.models[1].reasoning, Some(true));
        assert_eq!(provider_entry(&c, "anthropic").unwrap().models[0].context_window, Some(5));
    }

    #[test]
    fn a_helper_gets_the_session_settings_with_its_model() {
        let c = Config::layered(&[
            json!({"provider": "anthropic", "model": "claude-opus-5-5", "api_base": "https://proxy/v1",
                "headers": {"X-Fake-Sentinel": "old"}, "request_extra": {"old": true}}),
        ])
        .unwrap();
        let other = HelperModel { provider: "openrouter".into(), model: "some/small".into(), reasoning_effort: None };
        let sub = subagent_config(&c, &other);
        assert_eq!((sub.provider.as_str(), sub.model.as_str()), ("openrouter", "some/small"));
        assert!(sub.api_base.is_none() && sub.headers.is_empty() && sub.request_extra.is_none());
        let probe = config_for(&c, "openrouter");
        assert!(probe.api_base.is_none() && probe.headers.is_empty() && probe.request_extra.is_none());
        assert_eq!(config_for(&c, "anthropic").headers["X-Fake-Sentinel"], "old");
        assert!(!sub.subagents);
        let same = HelperModel {
            provider: "anthropic".into(),
            model: "claude-fable-5-2".into(),
            reasoning_effort: Some("high".into()),
        };
        let sub = subagent_config(&c, &same);
        assert_eq!(sub.api_base.as_deref(), Some("https://proxy/v1"));
        assert_eq!(sub.headers["X-Fake-Sentinel"], "old");
        assert_eq!(sub.request_extra, Some(json!({"old": true})));
        assert_eq!(sub.reasoning_effort.as_deref(), Some("high"));
        // A model name with a slash on the session's provider stays whole.
        assert_eq!(split_model("anthropic/claude-x", "openrouter", &["openrouter".into()]).1, "anthropic/claude-x");
    }

    #[test]
    fn cache_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.json");
        let c = Cached { fetched_at: 5.0, models: vec![ModelInfo::new("m")] };
        std::fs::write(&path, serde_json::to_string(&c).unwrap()).unwrap();
        let (m, at) = read_cache_at(&path).unwrap();
        assert_eq!((m[0].id.as_str(), at), ("m", 5.0));
        assert!(fresh(5.0, 100.0));
        assert!(!fresh(5.0, 5.0 + CACHE_MAX_AGE_S + 1.0));
    }

    #[test]
    fn effort_levels_follow_the_model() {
        let levels = |m: &str| effort_levels(&known(m));
        assert_eq!(levels("claude-opus-5-5"), ["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(known("claude-opus-5-5").default_effort.as_deref(), Some("medium"));
        assert_eq!(levels("claude-opus-4-6"), ["low", "medium", "high", "max"]);
        // OpenRouter's dotted names and Bedrock's prefixed ones land on the same family.
        assert_eq!(levels("anthropic/claude-opus-4.6"), ["low", "medium", "high", "max"]);
        assert_eq!(levels("us.anthropic.claude-sonnet-4-5-20250929-v1:0"), ["low", "medium", "high"]);
        assert_eq!(levels("gpt-5"), ["minimal", "low", "medium", "high"]);
        assert_eq!(levels("gpt-5.1"), ["none", "low", "medium", "high"]);
        assert!(levels("gpt-5-chat-latest").is_empty());
        assert!(levels("claude-3-5-haiku").is_empty());
        assert!(levels("deepseek-chat").is_empty());
        // A model said to reason whose levels aren't known gets the common three.
        let mut m = known("some-new-model");
        assert!(effort_levels(&m).is_empty());
        m.reasoning = Some(true);
        assert_eq!(effort_levels(&m), COMMON_EFFORTS);
    }

    #[test]
    fn a_picked_effort_fits_the_model() {
        let fit = |m: &str, w: &str| fit_effort(&known(m), Some(w));
        assert_eq!(fit("claude-opus-5-5", "xhigh").as_deref(), Some("xhigh"));
        // Nearest level, the higher one on a tie.
        assert_eq!(fit("claude-opus-4-6", "xhigh").as_deref(), Some("max"));
        assert_eq!(fit("gpt-5", "none").as_deref(), Some("minimal"));
        assert_eq!(fit("gpt-5", "max").as_deref(), Some("high"));
        assert_eq!(fit("grok-3-mini", "medium").as_deref(), Some("high"));
        // An unknown word falls back to the model's default.
        assert_eq!(fit("claude-opus-5-5", "turbo").as_deref(), Some("medium"));
        // A model with no levels gets none, and nothing picked sends nothing.
        assert_eq!(fit("deepseek-chat", "high"), None);
        assert_eq!(fit_effort(&known("claude-opus-5-5"), None), None);
        assert_eq!(fit_effort(&known("claude-opus-5-5"), Some(" ")), None);
    }

    #[test]
    fn budget_thinking_is_only_for_older_claude_models() {
        for m in [
            "claude-haiku-4-5",
            "claude-sonnet-4-5-20250929",
            "claude-opus-4-1",
            "claude-sonnet-4-20250514",
            "claude-3-7-sonnet-latest",
            "anthropic.claude-opus-4-20250514-v1:0",
            "claude-opus-4-5@20251101",
        ] {
            assert!(claude_budget_thinking(m), "{m}");
        }
        for m in
            ["claude-opus-4-6", "claude-sonnet-4-6", "claude-opus-5-5", "claude-fable-5-2", "anthropic/claude-opus-4.6"]
        {
            assert!(!claude_budget_thinking(m), "{m}");
        }
    }
}
