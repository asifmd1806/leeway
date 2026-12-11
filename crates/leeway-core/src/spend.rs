//! Spend limits: a cap on what one session may spend and on what all sessions together may spend in a day.
//!
//! A [`SpendBook`] is a folder (the app's is `~/.leeway/spend`) holding:
//!
//! - `limits.json`: the [`Limits`] the person set (the app writes it from Settings › Session). Read before every
//!   check, so a change applies at once to every session, open ones and scheduled runs included.
//! - `YYYY-MM-DD.jsonl`, one per local day: a line for every model call with a known cost
//!   (`{"t", "session", "kind", "usd", "reported"}`), from every session, subagent, suggestion and scheduled run.
//!   The day's total is the sum of its file.
//!
//! The cost of a call is the one its API reports where it reports one (OpenRouter, xAI), else its tokens × the
//! model's prices, prompt-cache reads and writes at their own rates (see [`crate::meter`]). A call with neither is
//! not counted, so a limit can't stop a model whose price is unknown; the report says when that happened.
//!
//! An agent gets a book with [`crate::Agent::set_spend_book`]; without one (tests, embedding) nothing is recorded
//! and only the config's own `max_cost_usd` applies.

use crate::meter::Meter;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The share of a limit at which the report warns, in percent.
pub const DEFAULT_WARN_PERCENT: u8 = 80;

/// What the person set in Settings › Session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// Off: no cap applies and displays show no cost.
    pub enabled: bool,
    /// Most one session may spend, in USD, subagents and suggestions included.
    pub session_usd: Option<f64>,
    /// Most all sessions together may spend in a local calendar day, in USD.
    pub daily_usd: Option<f64>,
    /// Warn when this share of a limit is spent.
    pub warn_percent: u8,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { enabled: false, session_usd: None, daily_usd: None, warn_percent: DEFAULT_WARN_PERCENT }
    }
}

impl Limits {
    /// Caps that aren't positive numbers are dropped, and the warning share kept between 1 and 99.
    pub fn normalized(mut self) -> Limits {
        for v in [&mut self.session_usd, &mut self.daily_usd] {
            if v.is_some_and(|c| !c.is_finite() || c <= 0.0) {
                *v = None;
            }
        }
        if !(1..=99).contains(&self.warn_percent) {
            self.warn_percent = DEFAULT_WARN_PERCENT;
        }
        self
    }
}

/// Where the money goes: limits and the daily ledger in one folder. Cloning is cheap.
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

    /// The limits in force (off when the file is missing or unreadable).
    pub fn limits(&self) -> Limits {
        std::fs::read(self.limits_path())
            .ok()
            .and_then(|b| serde_json::from_slice::<Limits>(&b).ok())
            .unwrap_or_default()
            .normalized()
    }

    pub fn save_limits(&self, limits: &Limits) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join("limits.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&limits.clone().normalized())?)?;
        std::fs::rename(tmp, self.limits_path())?;
        Ok(())
    }

    fn day_path(&self, day: &str) -> PathBuf {
        self.dir.join(format!("{day}.jsonl"))
    }

    /// Note one call's cost in today's ledger. Failures are ignored: the meter still counts it.
    pub fn record(&self, session: &str, kind: &str, usd: f64, reported: bool) {
        if !(usd.is_finite() && usd > 0.0) {
            return;
        }
        let line = json!({"t": crate::util::now(), "session": session, "kind": kind, "usd": usd, "reported": reported});
        let _ = std::fs::create_dir_all(&self.dir);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.day_path(&today())) {
            // One write per line, so lines from several processes don't interleave.
            let _ = f.write_all(format!("{line}\n").as_bytes());
        }
    }

    /// What all sessions spent on `day` (`YYYY-MM-DD`).
    pub fn spent_on(&self, day: &str) -> f64 {
        let Ok(text) = std::fs::read_to_string(self.day_path(day)) else { return 0.0 };
        text.lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter_map(|v| v["usd"].as_f64())
            .filter(|u| u.is_finite() && *u > 0.0)
            .sum()
    }

    /// What all sessions spent today (local time).
    pub fn spent_today(&self) -> f64 {
        self.spent_on(&today())
    }

    /// The report for a session that has spent what `meter` shows (see [`report`]).
    pub fn report(&self, meter: &Meter) -> SpendReport {
        let limits = self.limits();
        let today = if limits.enabled && limits.daily_usd.is_some() { self.spent_today() } else { 0.0 };
        report(&limits, meter, today)
    }
}

/// Today's date in local time, `YYYY-MM-DD`.
pub fn today() -> String {
    let d = jiff::Timestamp::now().to_zoned_datetime(jiff::tz::TimeZone::system()).date();
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}

/// Which limit a session has run into.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reached {
    Session,
    Daily,
}

/// Where a session stands against the limits: what displays show and what stops a turn.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SpendReport {
    /// The limits are on. When off, displays show nothing.
    pub enabled: bool,
    /// What the session has spent (known costs), subagents and suggestions included.
    pub session_usd: f64,
    pub session_cap: Option<f64>,
    /// What all sessions spent today, when a daily limit is set.
    pub today_usd: f64,
    pub daily_cap: Option<f64>,
    pub warn_percent: u8,
    /// The session is past `warn_percent` of a limit, and hasn't reached one.
    pub warning: bool,
    /// The limit that is reached (the session's first, when both are).
    pub reached: Option<Reached>,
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
}

impl SpendReport {
    /// Why the session stopped, in words for the person.
    pub fn stop_message(&self) -> Option<String> {
        Some(match self.reached? {
            Reached::Session => format!(
                "This session reached its spend limit of {}. Raise or turn off the limit in Settings › Session to go on.",
                usd(self.session_cap.unwrap_or(0.0))
            ),
            Reached::Daily => format!(
                "Today's spend limit of {} is reached ({} spent across all sessions). Raise or turn off the limit in \
                 Settings › Session to go on, or wait until tomorrow.",
                usd(self.daily_cap.unwrap_or(0.0)),
                usd(self.today_usd)
            ),
        })
    }
}

/// Where a session that has spent what `meter` shows stands against `limits`, with `today_usd` spent by all sessions
/// today.
pub fn report(limits: &Limits, meter: &Meter, today_usd: f64) -> SpendReport {
    let enabled = limits.enabled;
    let session_cap = limits.session_usd.filter(|_| enabled);
    let daily_cap = limits.daily_usd.filter(|_| enabled);
    let warn = f64::from(limits.warn_percent) / 100.0;
    let reached = if session_cap.is_some_and(|c| meter.cost_usd >= c) {
        Some(Reached::Session)
    } else if daily_cap.is_some_and(|c| today_usd >= c) {
        Some(Reached::Daily)
    } else {
        None
    };
    let warning = reached.is_none()
        && (session_cap.is_some_and(|c| meter.cost_usd >= c * warn) || daily_cap.is_some_and(|c| today_usd >= c * warn));
    SpendReport {
        enabled,
        session_usd: meter.cost_usd,
        session_cap,
        today_usd,
        daily_cap,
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
    }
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
        let limits = Limits { enabled: true, session_usd: Some(5.0), daily_usd: Some(20.0), ..Default::default() };
        let m = |c: f64| Meter { cost_usd: c, cost_known: true, ..Default::default() };
        let r = report(&limits, &m(1.0), 2.0);
        assert!(!r.warning && r.reached.is_none());
        assert!(report(&limits, &m(4.0), 2.0).warning);
        assert!(report(&limits, &m(1.0), 16.0).warning);
        let r = report(&limits, &m(5.0), 30.0);
        assert_eq!((r.reached, r.warning), (Some(Reached::Session), false));
        assert!(r.stop_message().unwrap().contains("$5.00"));
        assert_eq!(report(&limits, &m(1.0), 20.0).reached, Some(Reached::Daily));
        // Off: nothing applies.
        let off = Limits { enabled: false, ..limits };
        let r = report(&off, &m(50.0), 50.0);
        assert!(!r.enabled && r.reached.is_none() && r.session_cap.is_none());
    }

    #[test]
    fn the_book_keeps_limits_and_a_daily_ledger() {
        let tmp = tempfile::tempdir().unwrap();
        let book = SpendBook::new(tmp.path().join("spend"));
        assert_eq!(book.limits(), Limits::default());
        book.save_limits(&Limits { enabled: true, session_usd: Some(-1.0), daily_usd: Some(2.0), warn_percent: 0 }).unwrap();
        assert_eq!(book.limits(), Limits { enabled: true, session_usd: None, daily_usd: Some(2.0), warn_percent: 80 });
        book.record("s1", "turns", 1.25, false);
        book.record("s2", "suggestions", 0.5, true);
        book.record("s2", "turns", 0.0, false);
        assert!((book.spent_today() - 1.75).abs() < 1e-9);
        assert_eq!(book.spent_on("1999-01-01"), 0.0);
        let r = book.report(&Meter::default());
        assert!((r.today_usd - 1.75).abs() < 1e-9 && r.warning);
    }
}
