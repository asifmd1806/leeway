//! The meter the model sees after every turn: context size, tokens, cost and elapsed time.

use crate::provider::Usage;
use serde::{Deserialize, Serialize};

/// USD per token.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pricing {
    pub input: f64,
    pub cached_input: f64,
    #[serde(default)]
    pub cache_write: Option<f64>,
    pub output: f64,
    /// Rates for a request whose input exceeds `long_above` tokens (the whole request is billed at them).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long: Option<PricingRates>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_above: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PricingRates {
    pub input: f64,
    pub cached_input: f64,
    pub cache_write: f64,
    pub output: f64,
}

const fn pm(input: f64, cached: f64, write: f64, out: f64) -> PricingRates {
    PricingRates { input: input / 1e6, cached_input: cached / 1e6, cache_write: write / 1e6, output: out / 1e6 }
}

/// Built-in list prices (USD per million tokens: input, cached input, cache write, output), carried over from the
/// original project's table. Prices change: `pricing_per_token` in config.json overrides this.
/// (model, standard rates, optional (long-context rates, the input size above which they apply)).
type PriceRow = (&'static str, PricingRates, Option<(PricingRates, u64)>);

const TABLE: &[PriceRow] = &[
    ("gpt-6.2-astra", pm(8.0, 0.40, 10.0, 40.0), Some((pm(16.0, 0.80, 20.0, 60.0), 272_000))),
    ("gpt-6.2-sol", pm(2.0, 0.10, 2.50, 10.0), Some((pm(4.0, 0.20, 5.0, 15.0), 272_000))),
    ("gpt-6-astra", pm(10.0, 1.0, 12.50, 50.0), Some((pm(20.0, 2.0, 25.0, 75.0), 272_000))),
    ("gpt-6-sol", pm(2.0, 0.20, 2.50, 10.0), Some((pm(4.0, 0.40, 5.0, 15.0), 272_000))),
    ("gpt-6-luna", pm(0.10, 0.01, 0.125, 0.50), Some((pm(0.20, 0.02, 0.25, 0.75), 272_000))),
    ("claude-fable-5-2", pm(8.0, 0.20, 10.0, 40.0), None),
    ("claude-opus-5-5", pm(4.0, 0.20, 5.0, 20.0), None),
    ("claude-opus-5", pm(5.0, 0.50, 6.25, 25.0), None),
    ("claude-sonnet-5-5", pm(2.0, 0.20, 2.50, 10.0), None),
    ("claude-sonnet-4-6", pm(3.0, 0.30, 3.75, 15.0), None),
    ("claude-haiku-5-5", pm(0.10, 0.01, 0.125, 0.50), Some((pm(0.50, 0.05, 0.625, 2.50), 100_000))),
    ("claude-haiku-4-5", pm(1.0, 0.10, 1.25, 5.0), None),
    ("gemini-4-carbon", pm(2.0, 0.10, 2.0, 10.0), None),
    ("gemini-2.5-pro", pm(1.25, 0.125, 1.25, 10.0), Some((pm(2.50, 0.25, 2.50, 15.0), 200_000))),
    ("gemini-2.5-flash", pm(0.30, 0.03, 0.30, 2.50), None),
    ("deepseek-v4-pro", pm(0.66, 0.022, 0.66, 1.98), None),
    ("deepseek-chat", pm(0.28, 0.028, 0.28, 0.42), None),
    ("kimi-k3", pm(2.0, 0.20, 3.0, 10.0), None),
    ("glm-5", pm(1.0, 0.20, 1.0, 3.20), None),
    ("grok-4", pm(3.0, 0.75, 3.0, 15.0), None),
];

/// The model's own name without a gateway or provider prefix: `openrouter/anthropic/claude-opus-5-5` ->
/// `claude-opus-5-5`, `gw-gpt-6-astra` -> `gpt-6-astra`.
pub fn base_model(model: &str) -> String {
    let name = model.split('@').next().unwrap_or("");
    let slug = name.rsplit('/').next().unwrap_or("").split(':').next().unwrap_or("");
    let low = slug.to_lowercase();
    if TABLE.iter().any(|(k, _, _)| *k == low) {
        return low;
    }
    for fam in ["claude-", "gemini-", "deepseek-", "kimi-", "glm-", "grok-"] {
        if let Some(i) = low.find(fam) {
            return low[i..].to_string();
        }
    }
    TABLE
        .iter()
        .map(|(k, _, _)| *k)
        .filter(|k| low.ends_with(&format!("-{k}")))
        .max_by_key(|k| k.len())
        .map(str::to_string)
        .unwrap_or(slug.to_string())
}

/// Built-in pricing for `model`, if known.
pub fn builtin_pricing(model: &str) -> Option<Pricing> {
    let b = base_model(model);
    TABLE.iter().find(|(k, _, _)| *k == b).map(|(_, r, long)| Pricing {
        input: r.input,
        cached_input: r.cached_input,
        cache_write: Some(r.cache_write),
        output: r.output,
        long: long.map(|(l, _)| l),
        long_above: long.map(|(_, a)| a),
    })
}

/// Cost of one call in USD.
pub fn cost(p: &Pricing, u: &Usage) -> f64 {
    let (input, cached, write, output) = match (&p.long, p.long_above) {
        (Some(l), Some(above)) if u.input_tokens > above => (l.input, l.cached_input, l.cache_write, l.output),
        _ => (p.input, p.cached_input, p.cache_write.unwrap_or(p.input), p.output),
    };
    let fresh = u.input_tokens.saturating_sub(u.cached_tokens + u.cache_write_tokens);
    fresh as f64 * input
        + u.cached_tokens as f64 * cached
        + u.cache_write_tokens as f64 * write
        + u.output_tokens as f64 * output
}

/// What a session's money went on (the keys of [`Meter::parts`]).
pub mod kind {
    /// The model's own turns: the replies and tool calls of the conversation.
    pub const TURNS: &str = "turns";
    /// Subagents the session started, with all their calls.
    pub const SUBAGENTS: &str = "subagents";
    /// Threads the session started (or, for a thread, the session that started it and its other threads): their
    /// spending counts against the same limit.
    pub const THREADS: &str = "threads";
    /// Prompt suggestions (the next message guessed after each turn).
    pub const SUGGESTIONS: &str = "suggestions";
    /// Naming the session.
    pub const TITLES: &str = "titles";
    /// The Auto-approve mode's check of each tool call.
    pub const CHECKS: &str = "checks";
    /// Compaction summaries.
    pub const COMPACTION: &str = "compaction";
}

/// What one model was used for in a session: its tokens, and its known cost split by what it went on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelUse {
    pub calls: u64,
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub cache_write_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub parts: std::collections::BTreeMap<String, f64>,
}

impl ModelUse {
    fn add_tokens(&mut self, input: u64, cached: u64, write: u64, output: u64) {
        self.input_tokens += input;
        self.cached_tokens += cached;
        self.cache_write_tokens += write;
        self.output_tokens += output;
    }
}

/// Running totals for a session.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Meter {
    pub turn: u64,
    pub input_tokens: u64,
    /// Input tokens read from the provider's prompt cache (billed at the cached rate).
    pub cached_tokens: u64,
    /// Input tokens written to the prompt cache (billed at the cache-write rate where the provider charges one).
    pub cache_write_tokens: u64,
    pub output_tokens: u64,
    pub last_context_tokens: u64,
    /// Everything spent that is known: the provider's own figure where it reports one, else tokens × prices.
    pub cost_usd: f64,
    /// Every call's cost is known (none ran on a model without a price that reported no cost).
    pub cost_known: bool,
    /// The part of `cost_usd` the providers reported themselves; the rest was worked out from prices.
    pub reported_usd: f64,
    /// Calls whose cost the provider reported (a ChatGPT plan's report $0).
    pub reported_calls: u64,
    /// Calls whose cost is unknown: no reported cost and no price for the model. They are not in `cost_usd`.
    pub unpriced_calls: u64,
    /// `cost_usd` split by what it went on (see [`kind`]).
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub parts: std::collections::BTreeMap<String, f64>,
    /// The same figures by the model that ran each call (see [`Meter::charge_on`]); subagents' and threads' models
    /// are added when their meters are.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub models: std::collections::BTreeMap<String, ModelUse>,
    /// The known cost by the day it was spent (the computer's own date, `YYYY-MM-DD`), then by model (empty for calls
    /// counted under no model). Sessions from before it was kept have none.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub days: std::collections::BTreeMap<String, std::collections::BTreeMap<String, f64>>,
    pub tool_calls: u64,
    pub elapsed_s: f64,
}

impl Meter {
    /// Count one model call of the conversation. Returns its cost, when known.
    pub fn account(&mut self, u: &Usage, pricing: Option<&Pricing>) -> Option<f64> {
        self.charge(kind::TURNS, u, pricing)
    }

    /// Count one model call made for `what` (see [`kind`]). The cost is the one the API reported, else tokens ×
    /// `pricing`, else unknown (counted in `unpriced_calls`). Returns it, when known.
    pub fn charge(&mut self, what: &str, u: &Usage, pricing: Option<&Pricing>) -> Option<f64> {
        self.charge_on(what, "", u, pricing)
    }

    /// [`Meter::charge`], also counted under `model` (the model that ran the call) in [`Meter::models`]. An empty
    /// `model` is counted under no model.
    pub fn charge_on(&mut self, what: &str, model: &str, u: &Usage, pricing: Option<&Pricing>) -> Option<f64> {
        self.input_tokens += u.input_tokens;
        self.cached_tokens += u.cached_tokens;
        self.cache_write_tokens += u.cache_write_tokens;
        self.output_tokens += u.output_tokens;
        if what == kind::TURNS || what == kind::COMPACTION {
            self.last_context_tokens = u.input_tokens + u.output_tokens;
        }
        let usd = match (u.cost_usd.filter(|c| c.is_finite() && *c >= 0.0), pricing) {
            (Some(c), _) => {
                self.reported_usd += c;
                self.reported_calls += 1;
                Some(c)
            }
            (None, Some(p)) => Some(cost(p, u)),
            (None, None) => None,
        };
        if !model.is_empty() {
            let m = self.models.entry(model.to_string()).or_default();
            m.calls += 1;
            m.add_tokens(u.input_tokens, u.cached_tokens, u.cache_write_tokens, u.output_tokens);
            if let Some(c) = usd {
                m.cost_usd += c;
                *m.parts.entry(what.to_string()).or_default() += c;
            }
        }
        match usd {
            Some(c) => {
                *self.days.entry(today()).or_default().entry(model.to_string()).or_default() += c;
                self.cost_usd += c;
                *self.parts.entry(what.to_string()).or_default() += c;
            }
            None => {
                self.cost_known = false;
                self.unpriced_calls += 1;
            }
        }
        usd
    }

    /// Add what a subagent spent (its whole meter) to this session's, under [`kind::SUBAGENTS`].
    pub fn add_subagent(&mut self, child: &Meter) {
        self.add_child(kind::SUBAGENTS, child);
    }

    /// Add what another session spent (its whole meter) to this one's, under `part`.
    pub fn add_child(&mut self, part: &str, child: &Meter) {
        self.input_tokens += child.input_tokens;
        self.cached_tokens += child.cached_tokens;
        self.cache_write_tokens += child.cache_write_tokens;
        self.output_tokens += child.output_tokens;
        self.cost_usd += child.cost_usd;
        self.reported_usd += child.reported_usd;
        self.reported_calls += child.reported_calls;
        self.unpriced_calls += child.unpriced_calls;
        if !child.cost_known {
            self.cost_known = false;
        }
        if child.cost_usd > 0.0 {
            *self.parts.entry(part.to_string()).or_default() += child.cost_usd;
        }
        for (day, models) in &child.days {
            let d = self.days.entry(day.clone()).or_default();
            for (name, c) in models {
                *d.entry(name.clone()).or_default() += c;
            }
        }
        // The child's models, with all it spent on each counted under `part`.
        for (name, c) in &child.models {
            let m = self.models.entry(name.clone()).or_default();
            m.calls += c.calls;
            m.add_tokens(c.input_tokens, c.cached_tokens, c.cache_write_tokens, c.output_tokens);
            m.cost_usd += c.cost_usd;
            if c.cost_usd > 0.0 {
                *m.parts.entry(part.to_string()).or_default() += c.cost_usd;
            }
        }
    }

    /// The line appended to the transcript after every turn.
    pub fn status_line(&self, context_window: Option<u64>, elapsed_s: f64) -> String {
        let cost = if self.cost_known {
            Some(format!("{:.2}", self.cost_usd))
        } else if self.cost_usd > 0.0 {
            // Some calls had no known price: what is known, as a floor.
            Some(format!("{:.2}+", self.cost_usd))
        } else {
            None
        };
        leeway_prompts::render(
            "session/turn-status.md.jinja",
            leeway_prompts::context! {
                turn => self.turn,
                context => group(self.last_context_tokens),
                window => context_window.map(group),
                input => group(self.input_tokens),
                cached => group(self.cached_tokens),
                output => group(self.output_tokens),
                cost,
                minutes => format!("{:.1}", elapsed_s / 60.0),
            },
        )
    }
}

/// Today's date on this computer, `YYYY-MM-DD`: the key of [`Meter::days`].
pub fn today() -> String {
    jiff::ZonedDateTime::now().date().to_string()
}

/// 1234567 -> "1,234,567".
pub fn group(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        let left = s.len() - i;
        if i > 0 && left.is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_prices() {
        assert_eq!(base_model("openrouter/anthropic/claude-opus-5-5"), "claude-opus-5-5");
        assert_eq!(base_model("gw-gpt-6-astra"), "gpt-6-astra");
        let p = builtin_pricing("claude-opus-5-5").unwrap();
        let u = Usage { input_tokens: 1_000_000, output_tokens: 1_000_000, ..Default::default() };
        assert!((cost(&p, &u) - 24.0).abs() < 1e-9);
        let long = builtin_pricing("gpt-6-astra").unwrap();
        let u = Usage { input_tokens: 300_000, ..Default::default() };
        assert!((cost(&long, &u) - 6.0).abs() < 1e-9);
        assert!(builtin_pricing("my-local-model").is_none());
    }

    #[test]
    fn reported_cost_wins_and_caching_is_priced() {
        let p = builtin_pricing("claude-opus-5-5").unwrap();
        let mut m = Meter { cost_known: true, ..Default::default() };
        // 1M input of which 800k read from the cache and 100k written to it: 100k fresh × $4 + 800k × $0.20 +
        // 100k × $5 = $0.40 + $0.16 + $0.50.
        let u = Usage {
            input_tokens: 1_000_000,
            cached_tokens: 800_000,
            cache_write_tokens: 100_000,
            ..Default::default()
        };
        assert!((m.account(&u, Some(&p)).unwrap() - 1.06).abs() < 1e-9);
        // The API's own figure is used over the price.
        let u = Usage { input_tokens: 1_000_000, cost_usd: Some(0.25), ..Default::default() };
        assert_eq!(m.charge(kind::SUGGESTIONS, &u, Some(&p)), Some(0.25));
        // No figure and no price: unknown, and not added.
        assert_eq!(m.charge(kind::TITLES, &Usage::default(), None), None);
        assert!((m.cost_usd - 1.31).abs() < 1e-9);
        assert!((m.reported_usd - 0.25).abs() < 1e-9);
        assert_eq!((m.cost_known, m.unpriced_calls, m.cache_write_tokens), (false, 1, 100_000));
        assert!((m.parts[kind::TURNS] - 1.06).abs() < 1e-9);
        let child = Meter { cost_usd: 0.5, cost_known: true, input_tokens: 10, ..Default::default() };
        m.add_subagent(&child);
        assert!((m.cost_usd - 1.81).abs() < 1e-9);
        assert!((m.parts[kind::SUBAGENTS] - 0.5).abs() < 1e-9);
    }

    #[test]
    fn spending_is_kept_by_model() {
        let p = builtin_pricing("claude-opus-5-5").unwrap();
        let mut m = Meter { cost_known: true, ..Default::default() };
        let u = Usage {
            input_tokens: 100,
            cached_tokens: 40,
            cache_write_tokens: 10,
            output_tokens: 7,
            cost_usd: Some(0.5),
        };
        m.charge_on(kind::TURNS, "big", &u, Some(&p));
        m.charge_on(kind::TITLES, "big", &Usage { output_tokens: 3, cost_usd: Some(0.1), ..Default::default() }, None);
        m.charge_on(
            kind::SUGGESTIONS,
            "fast",
            &Usage { input_tokens: 5, cost_usd: Some(0.2), ..Default::default() },
            None,
        );
        let big = &m.models["big"];
        assert_eq!(
            (big.calls, big.input_tokens, big.cached_tokens, big.cache_write_tokens, big.output_tokens),
            (2, 100, 40, 10, 10)
        );
        assert!((big.cost_usd - 0.6).abs() < 1e-9 && (big.parts[kind::TITLES] - 0.1).abs() < 1e-9);
        assert_eq!(m.models["fast"].input_tokens, 5);
        // And by day, then model.
        let day = &m.days[&today()];
        assert!((day["big"] - 0.6).abs() < 1e-9 && (day["fast"] - 0.2).abs() < 1e-9);
        // A subagent's models come in under "subagents".
        let mut child = Meter { cost_known: true, ..Default::default() };
        child.charge_on(
            kind::TURNS,
            "fast",
            &Usage { output_tokens: 2, cost_usd: Some(0.3), ..Default::default() },
            None,
        );
        m.add_subagent(&child);
        let fast = &m.models["fast"];
        assert_eq!((fast.calls, fast.output_tokens), (2, 2));
        assert!((fast.parts[kind::SUBAGENTS] - 0.3).abs() < 1e-9 && (fast.cost_usd - 0.5).abs() < 1e-9);
        assert!((m.days[&today()]["fast"] - 0.5).abs() < 1e-9);
        // Calls with no model are counted in the totals only.
        m.charge(kind::TURNS, &Usage { input_tokens: 1, ..Default::default() }, None);
        assert_eq!(m.models.len(), 2);
    }

    #[test]
    fn status_line_reads_well() {
        let m = Meter {
            turn: 3,
            input_tokens: 12345,
            cached_tokens: 1000,
            output_tokens: 99,
            last_context_tokens: 4321,
            cost_usd: 0.5,
            cost_known: true,
            ..Default::default()
        };
        assert_eq!(
            m.status_line(Some(200_000), 90.0),
            "[harness] turn 3 | context 4,321 / 200,000 tokens | total in 12,345 (cached 1,000) out 99 | $0.50 | 1.5 min elapsed"
        );
    }
}
