//! Spend limits: a cap on what one session may spend.
//!
//! A [`SpendBook`] is a folder (the app's is `~/.leeway/spend`) holding `limits.json`: the [`Limits`] the person set
//! (the app writes it from Settings › Session). It is read before every check, so a change applies at once to every
//! session, open ones and scheduled runs included.
//!
//! A session's spend is its meter's cost, subagents, suggestions, titles and checks included. The cost of a call is
//! the one its API reports where it reports one (OpenRouter, xAI), else its tokens × the model's prices,
//! prompt-cache reads and writes at their own rates (see [`crate::meter`]). A call with neither is not counted, so
//! a limit can't stop a model whose price is unknown; the report says when that happened.
//!
//! An agent gets a book with [`crate::Agent::set_spend_book`]; without one (tests, embedding) only the config's own
//! `max_cost_usd` applies.

use crate::meter::Meter;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The share of a limit at which the report warns, in percent.
pub const DEFAULT_WARN_PERCENT: u8 = 80;

/// What the person set in Settings › Session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// Off: no cap applies (the session bar still shows what the session has cost).
    pub enabled: bool,
    /// Most one session may spend, in USD, subagents and suggestions included.
    pub session_usd: Option<f64>,
    /// Warn when this share of a limit is spent.
    pub warn_percent: u8,
    /// The most context one session may grow to, in tokens (Settings › Session › Max context). Applies whether or
    /// not the spend limit is on; None: the model's window.
    pub context_tokens: Option<u64>,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { enabled: false, session_usd: None, warn_percent: DEFAULT_WARN_PERCENT, context_tokens: None }
    }
}

impl Limits {
    /// A cap that isn't a positive number is dropped, and the warning share kept between 1 and 99.
    pub fn normalized(mut self) -> Limits {
        if self.session_usd.is_some_and(|c| !c.is_finite() || c <= 0.0) {
            self.session_usd = None;
        }
        if !(1..=99).contains(&self.warn_percent) {
            self.warn_percent = DEFAULT_WARN_PERCENT;
        }
        if self.context_tokens == Some(0) {
            self.context_tokens = None;
        }
        self
    }
}

/// Limits held in memory in place of the person's own book (see [`hold_limits`]).
static HELD: std::sync::RwLock<Option<Limits>> = std::sync::RwLock::new(None);

/// Use `limits` in place of the person's `limits.json`, so every session here keeps to them: a relay on an SSH host
/// holds the limits of the app that connected to it. None goes back to the file.
pub fn hold_limits(limits: Option<Limits>) {
    if let Ok(mut h) = HELD.write() {
        *h = limits.map(Limits::normalized);
    }
}

fn held() -> Option<Limits> {
    HELD.read().ok().and_then(|h| h.clone())
}

/// The folder that holds the limits. Cloning is cheap.
#[derive(Clone, Debug)]
pub struct SpendBook {
    dir: PathBuf,
}

impl SpendBook {
    pub fn new(dir: impl Into<PathBuf>) -> SpendBook {
        SpendBook { dir: dir.into() }
    }

    /// The person's book: `spend` in Leeway's directory.
    pub fn default_book() -> SpendBook {
        SpendBook::new(crate::config::home().join("spend"))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn limits_path(&self) -> PathBuf {
        self.dir.join("limits.json")
    }

    /// Whether this is the person's own book, the one held limits stand in for.
    fn is_default(&self) -> bool {
        self.dir == crate::config::home().join("spend")
    }

    /// The limits in force (off when the file is missing or unreadable).
    pub fn limits(&self) -> Limits {
        if let Some(l) = held().filter(|_| self.is_default()) {
            return l;
        }
        std::fs::read(self.limits_path())
            .ok()
            .and_then(|b| serde_json::from_slice::<Limits>(&b).ok())
            .unwrap_or_default()
            .normalized()
    }

    /// Save the limits; while limits are held, the person's own book changes only in memory.
    pub fn save_limits(&self, limits: &Limits) -> anyhow::Result<()> {
        if self.is_default() && held().is_some() {
            hold_limits(Some(limits.clone()));
            return Ok(());
        }
        std::fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join("limits.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&limits.clone().normalized())?)?;
        std::fs::rename(tmp, self.limits_path())?;
        Ok(())
    }

    /// The report for a session that has spent what `meter` shows (see [`report`]).
    pub fn report(&self, meter: &Meter) -> SpendReport {
        report(&self.limits(), meter)
    }
}

/// Where a session stands against the limits: what displays show and what stops a turn.
#[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
pub struct SpendReport {
    /// The limits are on. When off, displays show nothing.
    pub enabled: bool,
    /// What the session has spent (known costs), subagents and suggestions included.
    pub session_usd: f64,
    pub session_cap: Option<f64>,
    pub warn_percent: u8,
    /// The session is past `warn_percent` of its limit, and hasn't reached it.
    pub warning: bool,
    /// The session has reached its limit.
    pub reached: bool,
    /// The part of `session_usd` the providers reported themselves; the rest is tokens × prices.
    pub reported_usd: f64,
    /// Calls whose cost the provider reported.
    pub reported_calls: u64,
    /// Calls whose cost is unknown (not counted).
    pub unpriced_calls: u64,
    /// `session_usd` by what it went on (see [`crate::meter::kind`]).
    pub parts: std::collections::BTreeMap<String, f64>,
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub cache_write_tokens: u64,
    pub output_tokens: u64,
    /// The tokens and cost by model, the one that ran the most first.
    #[serde(default)]
    pub models: Vec<ModelSpend>,
}

/// One model's share of a session's spending (see [`crate::meter::ModelUse`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
pub struct ModelSpend {
    pub model: String,
    #[serde(flatten)]
    pub usage: crate::meter::ModelUse,
}

impl SpendReport {
    /// Why the session stopped, in words for the person.
    pub fn stop_message(&self) -> Option<String> {
        self.reached.then(|| {
            format!(
                "This session reached its spend limit of {}. Raise or turn off the limit in Settings › Session to go on.",
                usd(self.session_cap.unwrap_or(0.0))
            )
        })
    }
}

/// Where a session that has spent what `meter` shows stands against `limits`.
pub fn report(limits: &Limits, meter: &Meter) -> SpendReport {
    let enabled = limits.enabled;
    let session_cap = limits.session_usd.filter(|_| enabled);
    let warn = f64::from(limits.warn_percent) / 100.0;
    let reached = session_cap.is_some_and(|c| meter.cost_usd >= c);
    let warning = !reached && session_cap.is_some_and(|c| meter.cost_usd >= c * warn);
    SpendReport {
        enabled,
        session_usd: meter.cost_usd,
        session_cap,
        warn_percent: limits.warn_percent,
        warning,
        reached,
        reported_usd: meter.reported_usd,
        reported_calls: meter.reported_calls,
        unpriced_calls: meter.unpriced_calls,
        parts: meter.parts.clone(),
        input_tokens: meter.input_tokens,
        cached_tokens: meter.cached_tokens,
        cache_write_tokens: meter.cache_write_tokens,
        output_tokens: meter.output_tokens,
        models: by_model(meter),
    }
}

/// The meter's models, the one with the most tokens first.
fn by_model(meter: &Meter) -> Vec<ModelSpend> {
    let mut v: Vec<ModelSpend> =
        meter.models.iter().map(|(m, u)| ModelSpend { model: m.clone(), usage: u.clone() }).collect();
    let size = |u: &crate::meter::ModelUse| u.input_tokens + u.output_tokens;
    v.sort_by(|a, b| size(&b.usage).cmp(&size(&a.usage)).then_with(|| a.model.cmp(&b.model)));
    v
}

/// `$0.42`, or `$0.0042` below a cent so small spends don't read as nothing.
pub fn usd(v: f64) -> String {
    if v > 0.0 && v < 0.01 {
        // Two significant digits without trailing zeros: $0.003, $0.0012.
        let digits = (1 - v.log10().floor() as i32).clamp(2, 8) as usize;
        let s = format!("{v:.digits$}");
        format!("${}", s.trim_end_matches('0'))
    } else {
        format!("${v:.2}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_amounts_read_plainly() {
        assert_eq!(usd(0.003), "$0.003");
        assert_eq!(usd(0.0012), "$0.0012");
        assert_eq!(usd(1.5), "$1.50");
        assert_eq!(usd(0.0), "$0.00");
    }

    #[test]
    fn limits_warn_and_stop() {
        let limits = Limits { enabled: true, session_usd: Some(5.0), ..Default::default() };
        let m = |c: f64| Meter { cost_usd: c, cost_known: true, ..Default::default() };
        let r = report(&limits, &m(1.0));
        assert!(!r.warning && !r.reached);
        assert!(report(&limits, &m(4.0)).warning);
        let r = report(&limits, &m(5.0));
        assert_eq!((r.reached, r.warning), (true, false));
        assert!(r.stop_message().unwrap().contains("$5.00"));
        // Off: nothing applies.
        let off = Limits { enabled: false, ..limits };
        let r = report(&off, &m(50.0));
        assert!(!r.enabled && !r.reached && r.session_cap.is_none() && r.stop_message().is_none());
    }

    #[test]
    fn the_book_keeps_the_limits() {
        let tmp = tempfile::tempdir().unwrap();
        let book = SpendBook::new(tmp.path().join("spend"));
        assert_eq!(book.limits(), Limits::default());
        book.save_limits(&Limits { enabled: true, session_usd: Some(-1.0), warn_percent: 0, context_tokens: Some(0) })
            .unwrap();
        assert_eq!(book.limits(), Limits { enabled: true, session_usd: None, warn_percent: 80, context_tokens: None });
        // The context cap stands apart from the spend limit's switch.
        book.save_limits(&Limits { context_tokens: Some(64_000), ..Default::default() }).unwrap();
        assert_eq!(book.limits().context_tokens, Some(64_000));
        // A daily limit saved by an earlier version is ignored.
        std::fs::write(book.limits_path(), r#"{"enabled": true, "session_usd": 2.0, "daily_usd": 1.0}"#).unwrap();
        let r = book.report(&Meter { cost_usd: 1.0, ..Default::default() });
        assert!(r.session_cap == Some(2.0) && !r.reached && !r.warning);
    }

    #[test]
    fn held_limits_stand_in_for_the_persons_book_only() {
        let tmp = tempfile::tempdir().unwrap();
        let elsewhere = SpendBook::new(tmp.path().join("spend"));
        let mine = SpendBook::new(crate::config::home().join("spend"));
        let held = Limits { enabled: true, session_usd: Some(3.0), ..Default::default() };
        hold_limits(Some(held.clone()));
        assert_eq!(mine.limits(), held);
        assert_eq!(elsewhere.limits(), Limits::default());
        // A save while held changes the held limits, not the file.
        let changed = Limits { session_usd: Some(4.0), ..held };
        mine.save_limits(&changed).unwrap();
        assert_eq!(mine.limits(), changed);
        assert!(!tmp.path().join("spend").exists());
        hold_limits(None);
        assert_eq!(elsewhere.limits(), Limits::default());
    }
}
