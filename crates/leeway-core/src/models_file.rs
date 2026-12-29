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

use crate::catalog::{self, HelperModel, ProviderMeta};
use crate::config::Config;
use crate::meter::Pricing;
use serde_json::{json, Map, Value};
use std::path::PathBuf;

/// The rule at the top of the file.
pub fn rule() -> String {
    leeway_prompts::render("session/models-rule.md.jinja", ())
}

/// At most this many models are listed (the cheapest, plus the default), so the tool descriptions stay short.
pub const MAX_LISTED: usize = 20;

/// Calls with fewer output tokens than this say little about speed and aren't recorded.
const MIN_SPEED_TOKENS: u64 = 50;
/// Speed samples kept per model; the median of these is its speed.
const SPEED_SAMPLES: usize = 20;

/// One listed model.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub provider: String,
    pub model: String,
    /// The reasoning effort levels it takes, weakest first; empty when it takes none.
    pub efforts: Vec<String>,
    /// The level it uses when none is sent, where known.
    pub default_effort: Option<String>,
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

    /// The model and its details, from config.json and the model catalogs.
    pub fn look_up(config: &Config, provider: &str, model: &str, local: bool, speeds: &Map<String, Value>) -> Entry {
        let info = catalog::lookup(config, provider, model);
        Entry {
            provider: provider.to_string(),
            model: model.to_string(),
            efforts: catalog::effort_levels(&info),
            default_effort: info.default_effort.clone(),
            context_window: info.context_window,
            pricing: info.pricing.clone().or_else(|| crate::meter::builtin_pricing(model)),
            local,
            speed: speed_of(speeds, &format!("{provider}/{model}")),
        }
    }

    fn efforts_text(&self) -> String {
        if self.efforts.is_empty() {
            "none".into()
        } else {
            self.efforts.join(", ")
        }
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

/// The models the person has selected: each added provider's ticked models (a model joins the picker only once it
/// answers a check), or its default model until any are ticked. Models known not to call tools are left out: they
/// can't work as helpers.
pub fn selected(config: &Config, metas: &[ProviderMeta]) -> Vec<Entry> {
    let speeds = read_speeds();
    let mut out = vec![];
    for e in catalog::provider_entries(config) {
        let meta = metas.iter().find(|m| m.name == e.name || Some(&m.name) == e.kind.as_ref());
        if meta.is_none() {
            continue;
        }
        let ids = match &e.picker {
            Some(p) => p.clone(),
            None => {
                e.default_model.clone().or_else(|| meta.and_then(|m| m.default_model.clone())).into_iter().collect()
            }
        };
        let local = meta.is_some_and(|m| m.auth == "optional-key");
        for id in ids {
            if catalog::lookup(config, &e.name, &id).tools == Some(false) {
                continue;
            }
            out.push(Entry::look_up(config, &e.name, &id, local, &speeds));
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
    list.sort_by(|a, b| cheapest_first(a, b));
    if list.len() > MAX_LISTED {
        let default_id = default.map(|d| d.0);
        let keep_default = list.iter().position(|e| Some(e.id().as_str()) == default_id).filter(|&i| i >= MAX_LISTED);
        let extra = keep_default.map(|i| list[i]);
        list.truncate(if extra.is_some() { MAX_LISTED - 1 } else { MAX_LISTED });
        list.extend(extra);
    }
    let models: Vec<leeway_prompts::Value> = list
        .into_iter()
        .map(|e| {
            leeway_prompts::context! {
                id => e.id(),
                efforts => e.efforts_text(),
                context => context_text(e.context_window),
                cost => cost_band(e.blended_price()),
                speed => speed_band(e.speed),
            }
        })
        .collect();
    leeway_prompts::render(
        "session/models-list.md.jinja",
        leeway_prompts::context! {
            rule => rule(),
            default => default.map(|(id, _)| id),
            effort => default.and_then(|(_, e)| e),
            models,
        },
    )
}

/// Cheapest first; models without a price after those with one; then by name.
fn cheapest_first(a: &Entry, b: &Entry) -> std::cmp::Ordering {
    let key = |e: &Entry| e.blended_price().unwrap_or(f64::INFINITY);
    key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.id().cmp(&b.id()))
}

/// Where the file is written.
pub fn path() -> PathBuf {
    crate::config::home().join("models.md")
}

/// Write the file (or remove it when there's nothing to list). Only rewritten when the text changed.
pub fn write(text: &str) -> std::io::Result<()> {
    write_at(&path(), text)
}

fn write_at(p: &std::path::Path, text: &str) -> std::io::Result<()> {
    if text.is_empty() {
        return match std::fs::remove_file(p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if std::fs::read_to_string(p).is_ok_and(|old| old == text) {
        return Ok(());
    }
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = p.with_extension("md.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, p)
}

// ---- the helper tools --------------------------------------------------------------------------------------------

/// What the helper tools (`subagent`, `start_thread`) offer: the listed models, the default, and the text they show.
#[derive(Clone, Debug, Default)]
pub struct Helpers {
    pub entries: Vec<Entry>,
    /// The session's own model: what a helper runs on when no model is named.
    pub default: Option<HelperModel>,
    /// The models file's text; empty when there is nothing to choose between.
    pub text: String,
}

impl Helpers {
    /// The selected models for a session with `config`, with the session's own model as the default (listed too,
    /// so it can always be named). Also rewrites `~/.leeway/models.md`.
    pub fn new(config: &Config, registry: &crate::plugin::Registry) -> Helpers {
        let metas = catalog::providers(registry);
        let mut entries = selected(config, &metas);
        let default_entry = match entries.iter().find(|e| e.provider == config.provider && e.model == config.model) {
            Some(e) => Some(e.clone()),
            None if !config.model.trim().is_empty() => {
                let local = metas.iter().any(|m| m.name == config.provider && m.auth == "optional-key");
                let e = Entry::look_up(config, &config.provider, &config.model, local, &read_speeds());
                if !entries.is_empty() {
                    entries.push(e.clone());
                }
                Some(e)
            }
            None => None,
        };
        entries.sort_by(cheapest_first);
        let default = default_entry.as_ref().map(|e| HelperModel {
            provider: e.provider.clone(),
            model: e.model.clone(),
            reasoning_effort: fit(&e.efforts, config.reasoning_effort.as_deref()).or_else(|| e.default_effort.clone()),
        });
        let text = if entries.len() > 1 {
            render(
                &entries,
                default
                    .as_ref()
                    .map(|d| (format!("{}/{}", d.provider, d.model), d.reasoning_effort.clone()))
                    .as_ref()
                    .map(|(id, e)| (id.as_str(), e.as_deref())),
            )
        } else {
            String::new()
        };
        let _ = write(&text);
        Helpers { entries, default, text }
    }

    /// Whether the agent has more than one model to choose between.
    pub fn choosing(&self) -> bool {
        !self.text.is_empty()
    }

    /// The part of a helper tool's description that lists the models.
    pub fn description(&self) -> String {
        if !self.choosing() {
            return String::new();
        }
        let file = path().display().to_string();
        format!(
            " {}",
            leeway_prompts::render(
                "session/models.md.jinja",
                leeway_prompts::context! { file, list => self.text.trim_end() }
            )
        )
    }

    /// The `model` and `effort` parameters to add to a helper tool's schema.
    pub fn add_parameters(&self, parameters: &mut Value) {
        if !self.choosing() {
            return;
        }
        let ids: Vec<String> = self.entries.iter().map(Entry::id).collect();
        let mut levels: Vec<&str> = catalog::EFFORT_LEVELS
            .iter()
            .copied()
            .filter(|l| self.entries.iter().any(|e| e.efforts.iter().any(|x| x == l)))
            .collect();
        levels.dedup();
        parameters["properties"]["model"] =
            json!({"type": "string", "enum": ids, "description": "Which model runs it (left out: the default)."});
        if !levels.is_empty() {
            parameters["properties"]["effort"] = json!({"type": "string", "enum": levels, "description": "How much the model reasons, one of its own levels (left out: its default)."});
        }
    }

    /// The model a helper runs on for the `model` and `effort` asked for. Err names what can be asked for. The
    /// second value is a note for the result when the effort asked for was changed to fit the model.
    pub fn choose(&self, model: Option<&str>, effort: Option<&str>) -> Result<(HelperModel, Option<String>), String> {
        let model = model.map(str::trim).filter(|m| !m.is_empty());
        let effort = effort.map(str::trim).filter(|e| !e.is_empty());
        let Some(default) = &self.default else { return Err("no model is set for this session".into()) };
        let entry = match model {
            None => self.entries.iter().find(|e| e.provider == default.provider && e.model == default.model),
            Some(m) => {
                let found: Vec<&Entry> = self.entries.iter().filter(|e| e.id() == m).collect();
                let found =
                    if found.is_empty() { self.entries.iter().filter(|e| e.model == m).collect() } else { found };
                match found.as_slice() {
                    [one] => Some(*one),
                    _ => {
                        let ids: Vec<String> = self.entries.iter().map(Entry::id).collect();
                        return Err(format!(
                            "no model {m:?} in the list; pick one of: {}",
                            if ids.is_empty() { "none".into() } else { ids.join(", ") }
                        ));
                    }
                }
            }
        };
        let Some(entry) = entry else { return Ok((default.clone(), None)) };
        let wanted =
            effort
                .map(str::to_string)
                .or_else(|| if model.is_none() { default.reasoning_effort.clone() } else { None });
        let got = match &wanted {
            Some(w) => fit(&entry.efforts, Some(w))
                .or_else(|| entry.default_effort.clone().filter(|d| entry.efforts.contains(d))),
            None => None,
        };
        let note = match (effort, &got) {
            (Some(w), Some(g)) if g != w => Some(format!("{} doesn't take effort {w:?}, so it got {g:?}", entry.id())),
            (Some(w), None) => Some(format!("{} takes no effort setting, so {w:?} was left out", entry.id())),
            _ => None,
        };
        Ok((HelperModel { provider: entry.provider.clone(), model: entry.model.clone(), reasoning_effort: got }, note))
    }
}

/// `wanted` where `levels` has it, else the nearest level there (the higher on a tie); None when there are none.
fn fit(levels: &[String], wanted: Option<&str>) -> Option<String> {
    let mut m = catalog::ModelInfo::new("");
    m.efforts = Some(levels.to_vec());
    catalog::fit_effort(&m, wanted)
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
    let mut v: Vec<f64> =
        speeds.get(id)?.as_array()?.iter().filter_map(Value::as_f64).filter(|x| x.is_finite() && *x > 0.0).collect();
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
    if output_tokens < MIN_SPEED_TOKENS || seconds.is_nan() || seconds <= 0.0 {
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
        let _ = std::fs::rename(&tmp, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(provider: &str, model: &str, input: f64, output: f64) -> Entry {
        Entry {
            provider: provider.into(),
            model: model.into(),
            efforts: vec!["low".into(), "medium".into(), "high".into()],
            default_effort: Some("medium".into()),
            context_window: Some(200_000),
            pricing: Some(Pricing {
                input: input / 1e6,
                cached_input: 0.0,
                cache_write: None,
                output: output / 1e6,
                long: None,
                long_above: None,
            }),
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
        small.efforts = vec![];
        small.speed = Some(180.0);
        let big = entry("anthropic", "claude-opus-5-5", 4.0, 20.0);
        let mut local = entry("ollama", "qwen", 0.0, 0.0);
        local.local = true;
        local.efforts = vec![];
        local.context_window = None;
        let text = render(&[big, small, local], Some(("anthropic/claude-opus-5-5", Some("medium"))));
        let want = format!(
            "{rule}\ndefault: anthropic/claude-opus-5-5, effort medium\nmodel | effort | context | cost | speed\n\
             ollama/qwen | none | ? | free | ?\n\
             anthropic/claude-haiku-5-5 | none | 200k | $ | fast\n\
             anthropic/claude-opus-5-5 | low, medium, high | 200k | $$$ | ?\n",
            rule = rule()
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
    fn the_file_is_written_and_removed_when_empty() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("models.md");
        write_at(&p, "a\n").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "a\n");
        write_at(&p, "").unwrap();
        assert!(!p.exists());
        write_at(&p, "").unwrap();
    }

    #[test]
    fn helpers_choose_a_listed_model_and_fit_its_effort() {
        let mut small = entry("anthropic", "claude-haiku-5-5", 0.10, 0.50);
        small.efforts = vec![];
        let big = entry("anthropic", "claude-opus-5-5", 4.0, 20.0);
        let h = Helpers {
            entries: vec![small, big],
            default: Some(HelperModel {
                provider: "anthropic".into(),
                model: "claude-opus-5-5".into(),
                reasoning_effort: Some("high".into()),
            }),
            text: "x".into(),
        };
        // Nothing named: the default, with its effort.
        let (m, note) = h.choose(None, None).unwrap();
        assert_eq!((m.model.as_str(), m.reasoning_effort.as_deref(), note), ("claude-opus-5-5", Some("high"), None));
        // A model by its full name or its own; no effort named: the model's own default (nothing sent).
        let (m, _) = h.choose(Some("anthropic/claude-haiku-5-5"), None).unwrap();
        assert_eq!((m.model.as_str(), m.reasoning_effort), ("claude-haiku-5-5", None));
        assert_eq!(h.choose(Some("claude-haiku-5-5"), None).unwrap().0.model, "claude-haiku-5-5");
        // An effort the model doesn't take is fitted, and the result says so.
        let (m, note) = h.choose(Some("claude-opus-5-5"), Some("max")).unwrap();
        assert_eq!(m.reasoning_effort.as_deref(), Some("high"));
        assert!(note.unwrap().contains("doesn't take effort"));
        let (m, note) = h.choose(Some("claude-haiku-5-5"), Some("low")).unwrap();
        assert_eq!(m.reasoning_effort, None);
        assert!(note.unwrap().contains("takes no effort"));
        // A model not in the list is refused with the list.
        let e = h.choose(Some("gpt-9"), None).unwrap_err();
        assert!(e.contains("anthropic/claude-haiku-5-5"), "{e}");
        // The schema offers the listed models and the levels any of them take.
        let mut p = json!({"type": "object", "properties": {}});
        h.add_parameters(&mut p);
        assert_eq!(
            p["properties"]["model"]["enum"],
            json!(["anthropic/claude-haiku-5-5", "anthropic/claude-opus-5-5"])
        );
        assert_eq!(p["properties"]["effort"]["enum"], json!(["low", "medium", "high"]));
        // With one model there's nothing to choose.
        let one = Helpers { text: String::new(), ..h };
        let mut p = json!({"type": "object", "properties": {}});
        one.add_parameters(&mut p);
        assert!(p["properties"].get("model").is_none());
        assert_eq!(one.description(), "");
    }
}
