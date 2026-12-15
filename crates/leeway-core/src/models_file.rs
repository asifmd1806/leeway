//! The models file: a short list of the person's selected models (the ones ticked for the model picker) with what
//! the agent needs to choose between them when it hands work to a helper: the reasoning levels each takes, its
//! context size, a cost band and a speed band. It opens with one rule: pick the cheapest, fastest model that can
//! handle the task, and use the default if unsure.
//!
//! The same text goes into the helper tools' descriptions (so the agent always has it in front of it) and into
//! `~/.leeway/models.md` (so the person can read what the agent sees). It is a view of config.json and the model
//! catalogs, rebuilt whenever they change, so nothing is lost if the file is deleted.
//!
//! Cost bands come from the model's prices (the provider's list, models.dev, or Leeway's own table): a blend of three
//! parts input to one part output, per million tokens. Speed is what Leeway measured itself: output tokens per second
//! over the model's recent calls ([`record_speed`]), kept in `~/.leeway/cache/model-speed.json`.

use crate::catalog::{self, ModelInfo, ProviderMeta};
use crate::config::Config;
use crate::meter::Pricing;
use serde_json::{Map, Value};
use std::path::PathBuf;

/// The rule at the top of the file.
pub const RULE: &str = "Pick the cheapest, fastest model that can handle the task; use the default if unsure.";

/// At most this many models are listed (the cheapest, plus the default), so the tool descriptions stay short.
pub const MAX_LISTED: usize = 20;

/// Calls with fewer output tokens than this say little about speed and aren't recorded.
const MIN_SPEED_TOKENS: u64 = 50;
/// Speed samples kept per model; the median of these is its speed.
const SPEED_SAMPLES: usize = 20;

/// The reasoning levels a model takes.
#[derive(Clone, Debug, PartialEq)]
pub enum Efforts {
    /// Not known: only the model's own default can be asked for.
    Unknown,
    /// The model doesn't reason.
    None,
    /// These levels, lowest first.
    Levels(Vec<String>),
}

impl Efforts {
    /// What a model's details say about its levels.
    pub fn of(m: &ModelInfo) -> Efforts {
        match m.reasoning {
            Some(false) => Efforts::None,
            _ => Efforts::Unknown,
        }
    }

    fn text(&self) -> String {
        match self {
            Efforts::Unknown => "default".into(),
            Efforts::None => "none".into(),
            Efforts::Levels(l) if l.is_empty() => "none".into(),
            Efforts::Levels(l) => l.join(", "),
        }
    }

    /// Whether `level` can be asked of this model.
    pub fn offers(&self, level: &str) -> bool {
        match self {
            Efforts::Levels(l) => l.iter().any(|x| x.eq_ignore_ascii_case(level)),
            _ => false,
        }
    }
}

/// One listed model.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub provider: String,
    pub model: String,
    pub efforts: Efforts,
    pub context_window: Option<u64>,
    pub pricing: Option<Pricing>,
    /// Runs on the person's own machine or server (a provider that needs no key), so it costs nothing per token.
    pub local: bool,
    /// Output tokens per second Leeway measured; None until it has.
    pub speed: Option<f64>,
}

impl Entry {
    pub fn id(&self) -> String {
        format!("{}/{}", self.provider, self.model)
    }

    /// USD per million tokens, three parts input to one part output. None when the price isn't known.
    pub fn blended_price(&self) -> Option<f64> {
        if self.local {
            return Some(0.0);
        }
        self.pricing.as_ref().map(|p| (3.0 * p.input + p.output) / 4.0 * 1e6)
    }
}

/// The cost band of a blended price per million tokens: `free`, `$` (under 1), `$$` (under 5), `$$$` (under 15),
/// `$$$$`; `?` when unknown.
pub fn cost_band(blended: Option<f64>) -> &'static str {
    match blended {
        None => "?",
        Some(p) if p <= 0.0 => "free",
        Some(p) if p < 1.0 => "$",
        Some(p) if p < 5.0 => "$$",
        Some(p) if p < 15.0 => "$$$",
        Some(_) => "$$$$",
    }
}

/// The speed band of output tokens per second: `fast` (over 100), `medium` (40 to 100), `slow`; `?` when unmeasured.
pub fn speed_band(tokens_per_s: Option<f64>) -> &'static str {
    match tokens_per_s {
        None => "?",
        Some(s) if s > 100.0 => "fast",
        Some(s) if s >= 40.0 => "medium",
        Some(_) => "slow",
    }
}

/// A context size the short way: `200k`, `1M`, `?`.
pub fn context_text(n: Option<u64>) -> String {
    match n {
        None => "?".into(),
        Some(n) if n >= 1_000_000 && n % 1_000_000 == 0 => format!("{}M", n / 1_000_000),
        Some(n) if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6),
        Some(n) if n >= 1000 => format!("{}k", n / 1000),
        Some(n) => n.to_string(),
    }
}

/// The models the person has selected: each added provider's ticked models, or its default model until any are
/// ticked. Models known not to call tools are left out: they can't work as helpers.
pub fn selected(config: &Config, metas: &[ProviderMeta]) -> Vec<Entry> {
    let speeds = read_speeds();
    let mut out = vec![];
    for e in catalog::provider_entries(config) {
        let meta = metas.iter().find(|m| m.name == e.name || Some(&m.name) == e.kind.as_ref());
        let ids = match &e.picker {
            Some(p) => p.clone(),
            None => e.default_model.clone().or_else(|| meta.and_then(|m| m.default_model.clone())).into_iter().collect(),
        };
        let local = meta.is_some_and(|m| m.auth == "optional-key");
        for id in ids {
            let info = catalog::lookup(config, &e.name, &id);
            if info.tools == Some(false) {
                continue;
            }
            let pricing = info.pricing.clone().or_else(|| crate::meter::builtin_pricing(&id));
            let speed = speed_of(&speeds, &format!("{}/{id}", e.name));
            out.push(Entry {
                provider: e.name.clone(),
                model: id,
                efforts: Efforts::of(&info),
                context_window: info.context_window,
                pricing,
                local,
                speed,
            });
        }
    }
    out
}

/// The file's text for `entries`, with `default` (`provider/model` and its effort) named on its own line. Cheapest
/// first; models without a price after those with one. Empty when there's nothing to choose between.
pub fn render(entries: &[Entry], default: Option<(&str, Option<&str>)>) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let mut list: Vec<&Entry> = entries.iter().collect();
    list.sort_by(|a, b| {
        let key = |e: &Entry| e.blended_price().unwrap_or(f64::INFINITY);
        key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.id().cmp(&b.id()))
    });
    if list.len() > MAX_LISTED {
        let default_id = default.map(|d| d.0);
        let keep_default = list.iter().position(|e| Some(e.id().as_str()) == default_id).filter(|&i| i >= MAX_LISTED);
        let extra = keep_default.map(|i| list[i]);
        list.truncate(if extra.is_some() { MAX_LISTED - 1 } else { MAX_LISTED });
        list.extend(extra);
    }
    let mut s = format!("{RULE}\n");
    if let Some((id, effort)) = default {
        match effort {
            Some(e) if !e.is_empty() => s.push_str(&format!("default: {id}, effort {e}\n")),
            _ => s.push_str(&format!("default: {id}\n")),
        }
    }
    s.push_str("model | effort | context | cost | speed\n");
    for e in list {
        s.push_str(&format!(
            "{} | {} | {} | {} | {}\n",
            e.id(),
            e.efforts.text(),
            context_text(e.context_window),
            cost_band(e.blended_price()),
            speed_band(e.speed)
        ));
    }
    s
}

/// Where the file is written.
pub fn path() -> PathBuf {
    crate::config::home().join("models.md")
}

/// Write the file (or remove it when there's nothing to list). Only rewritten when the text changed.
pub fn write(text: &str) -> std::io::Result<()> {
    let p = path();
    if text.is_empty() {
        return match std::fs::remove_file(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if std::fs::read_to_string(&p).is_ok_and(|old| old == text) {
        return Ok(());
    }
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = p.with_extension("md.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &p)
}

// ---- speed --------------------------------------------------------------------------------------------------------

/// Where measured speeds are kept: `{"provider/model": [tokens per second, ...]}`, newest last.
pub fn speed_path() -> PathBuf {
    crate::config::home().join("cache").join("model-speed.json")
}

fn read_speeds() -> Map<String, Value> {
    read_speeds_at(&speed_path())
}

fn read_speeds_at(path: &std::path::Path) -> Map<String, Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn speed_of(speeds: &Map<String, Value>, id: &str) -> Option<f64> {
    let mut v: Vec<f64> = speeds.get(id)?.as_array()?.iter().filter_map(Value::as_f64).filter(|x| x.is_finite() && *x > 0.0).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    Some(if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 })
}

/// The measured speed of `provider/model`, output tokens per second (median of its recent calls).
pub fn speed(provider: &str, model: &str) -> Option<f64> {
    speed_of(&read_speeds(), &format!("{provider}/{model}"))
}

/// Note one model call's speed: `output_tokens` in `seconds`. Short calls are skipped; a failure to save is ignored
/// (speed is a hint, never needed).
pub fn record_speed(provider: &str, model: &str, output_tokens: u64, seconds: f64) {
    record_speed_at(&speed_path(), provider, model, output_tokens, seconds)
}

fn record_speed_at(p: &std::path::Path, provider: &str, model: &str, output_tokens: u64, seconds: f64) {
    if output_tokens < MIN_SPEED_TOKENS || !(seconds > 0.0) {
        return;
    }
    let tps = output_tokens as f64 / seconds;
    let mut all = read_speeds_at(p);
    let key = format!("{provider}/{model}");
    let mut list: Vec<Value> = all.get(&key).and_then(Value::as_array).cloned().unwrap_or_default();
    list.push(Value::from((tps * 10.0).round() / 10.0));
    if list.len() > SPEED_SAMPLES {
        list.drain(..list.len() - SPEED_SAMPLES);
    }
    all.insert(key, Value::Array(list));
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = p.with_extension(format!("json.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, Value::Object(all).to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(provider: &str, model: &str, input: f64, output: f64) -> Entry {
        Entry {
            provider: provider.into(),
            model: model.into(),
            efforts: Efforts::Levels(vec!["low".into(), "medium".into(), "high".into()]),
            context_window: Some(200_000),
            pricing: Some(Pricing { input: input / 1e6, cached_input: 0.0, cache_write: None, output: output / 1e6, long: None, long_above: None }),
            local: false,
            speed: None,
        }
    }

    #[test]
    fn bands() {
        assert_eq!(cost_band(None), "?");
        assert_eq!(cost_band(Some(0.0)), "free");
        assert_eq!(cost_band(Some(0.5)), "$");
        assert_eq!(cost_band(Some(3.0)), "$$");
        assert_eq!(cost_band(Some(10.0)), "$$$");
        assert_eq!(cost_band(Some(40.0)), "$$$$");
        assert_eq!(speed_band(None), "?");
        assert_eq!(speed_band(Some(150.0)), "fast");
        assert_eq!(speed_band(Some(60.0)), "medium");
        assert_eq!(speed_band(Some(20.0)), "slow");
        assert_eq!(context_text(Some(200_000)), "200k");
        assert_eq!(context_text(Some(1_000_000)), "1M");
        assert_eq!(context_text(Some(1_048_576)), "1.0M");
        assert_eq!(context_text(None), "?");
    }

    #[test]
    fn renders_cheapest_first_with_the_rule_and_default() {
        let mut small = entry("anthropic", "claude-haiku-5-5", 0.10, 0.50);
        small.efforts = Efforts::None;
        small.speed = Some(180.0);
        let big = entry("anthropic", "claude-opus-5-5", 4.0, 20.0);
        let mut local = entry("ollama", "qwen", 0.0, 0.0);
        local.local = true;
        local.efforts = Efforts::Unknown;
        local.context_window = None;
        let text = render(&[big, small, local], Some(("anthropic/claude-opus-5-5", Some("medium"))));
        let want = format!(
            "{RULE}\ndefault: anthropic/claude-opus-5-5, effort medium\nmodel | effort | context | cost | speed\n\
             ollama/qwen | default | ? | free | ?\n\
             anthropic/claude-haiku-5-5 | none | 200k | $ | fast\n\
             anthropic/claude-opus-5-5 | low, medium, high | 200k | $$$ | ?\n"
        );
        assert_eq!(text, want);
        assert_eq!(render(&[], None), "");
    }

    #[test]
    fn a_long_list_keeps_the_default() {
        let mut list: Vec<Entry> = (0..30).map(|i| entry("p", &format!("m{i:02}"), i as f64, i as f64)).collect();
        list[29].model = "big".into();
        let text = render(&list, Some(("p/big", None)));
        let rows = text.lines().filter(|l| l.starts_with("p/")).count();
        assert_eq!(rows, MAX_LISTED);
        assert!(text.contains("p/big |"));
        assert!(text.contains("p/m00 |"));
        assert!(!text.contains("p/m19 |"));
    }

    #[test]
    fn speed_is_the_median_of_recent_calls() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("cache").join("model-speed.json");
        let got = || speed_of(&read_speeds_at(&p), "p/m");
        record_speed_at(&p, "p", "m", 10, 1.0); // too short: skipped
        assert_eq!(got(), None);
        for (tokens, secs) in [(100, 1.0), (300, 1.0), (200, 1.0)] {
            record_speed_at(&p, "p", "m", tokens, secs);
        }
        assert_eq!(got(), Some(200.0));
        for _ in 0..SPEED_SAMPLES {
            record_speed_at(&p, "p", "m", 60, 1.0);
        }
        assert_eq!(got(), Some(60.0));
    }

    #[test]
    fn efforts_offered() {
        let e = Efforts::Levels(vec!["low".into(), "high".into()]);
        assert!(e.offers("High"));
        assert!(!e.offers("medium"));
        assert!(!Efforts::Unknown.offers("low"));
    }
}
