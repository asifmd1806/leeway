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

/// Running totals for a session.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Meter {
    pub turn: u64,
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub output_tokens: u64,
    pub last_context_tokens: u64,
    pub cost_usd: f64,
    pub cost_known: bool,
    pub tool_calls: u64,
    pub elapsed_s: f64,
}

impl Meter {
    pub fn account(&mut self, u: &Usage, pricing: Option<&Pricing>) {
        self.input_tokens += u.input_tokens;
        self.cached_tokens += u.cached_tokens;
        self.output_tokens += u.output_tokens;
        self.last_context_tokens = u.input_tokens + u.output_tokens;
        match pricing {
            Some(p) => self.cost_usd += cost(p, u),
            None => self.cost_known = false,
        }
    }

    /// The line appended to the transcript after every turn.
    pub fn status_line(&self, context_window: Option<u64>, elapsed_s: f64) -> String {
        let cost = if self.cost_known { format!(" | ${:.2}", self.cost_usd) } else { String::new() };
        let window = context_window.map(|w| format!(" / {}", group(w))).unwrap_or_default();
        format!(
            "[harness] turn {} | context {}{} tokens | total in {} (cached {}) out {}{} | {:.1} min elapsed",
            self.turn,
            group(self.last_context_tokens),
            window,
            group(self.input_tokens),
            group(self.cached_tokens),
            group(self.output_tokens),
            cost,
            elapsed_s / 60.0
        )
    }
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
        let u = Usage { input_tokens: 1_000_000, cached_tokens: 0, cache_write_tokens: 0, output_tokens: 1_000_000 };
        assert!((cost(&p, &u) - 24.0).abs() < 1e-9);
        let long = builtin_pricing("gpt-6-astra").unwrap();
        let u = Usage { input_tokens: 300_000, cached_tokens: 0, cache_write_tokens: 0, output_tokens: 0 };
        assert!((cost(&long, &u) - 6.0).abs() < 1e-9);
        assert!(builtin_pricing("my-local-model").is_none());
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
