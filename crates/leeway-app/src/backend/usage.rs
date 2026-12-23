//! A project's or bot's Usage tab: what its sessions spent, over the last few days or ever, split into its chats and
//! each schedule's runs, with the spending by day (by month for all of it) and by model.

use leeway_core::session::Meta;
use serde::Serialize;
use std::collections::BTreeMap;

/// What a share of the spending came from: its sessions and their known cost.
#[derive(Debug, Default, Serialize)]
pub struct Part {
    pub sessions: usize,
    pub usd: f64,
}

#[derive(Debug, Serialize)]
pub struct SchedulePart {
    pub id: String,
    pub name: String,
    pub sessions: usize,
    pub usd: f64,
}

/// One bar: a day (`YYYY-MM-DD`) or, for all the spending, a month (`YYYY-MM`).
#[derive(Debug, Serialize)]
pub struct Bar {
    pub when: String,
    pub usd: f64,
}

#[derive(Debug, Serialize)]
pub struct ModelPart {
    pub name: String,
    pub usd: f64,
}

#[derive(Debug, Default, Serialize)]
pub struct Usage {
    pub total: f64,
    pub chats: Part,
    pub schedules: Vec<SchedulePart>,
    pub bars: Vec<Bar>,
    pub models: Vec<ModelPart>,
    /// Some calls in these sessions had no known price, so the figures are at least what is shown.
    pub unpriced: bool,
}

/// The date `secs` (seconds since 1970) falls on, on this computer.
fn date_of(secs: f64) -> String {
    jiff::Timestamp::from_second(secs as i64)
        .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::system()).date().to_string())
        .unwrap_or_default()
}

/// A session's known cost by day and model. One from before days were kept counts all of it on the day it was last
/// used.
fn days_of(m: &Meta) -> BTreeMap<String, BTreeMap<String, f64>> {
    if !m.meter.days.is_empty() || m.meter.cost_usd <= 0.0 {
        return m.meter.days.clone();
    }
    let mut models: BTreeMap<String, f64> =
        m.meter.models.iter().filter(|(_, u)| u.cost_usd > 0.0).map(|(k, u)| (k.clone(), u.cost_usd)).collect();
    let rest = m.meter.cost_usd - models.values().sum::<f64>();
    if rest > 1e-9 {
        models.insert(String::new(), rest);
    }
    BTreeMap::from([(date_of(m.updated), models)])
}

/// The `n` days up to and including `today` (`YYYY-MM-DD`), oldest first.
pub fn last_days(today: &str, n: u32) -> Vec<String> {
    let Ok(mut d) = today.parse::<jiff::civil::Date>() else { return vec![] };
    let mut out = vec![];
    for _ in 0..n.max(1) {
        out.push(d.to_string());
        match d.yesterday() {
            Ok(y) => d = y,
            Err(_) => break,
        }
    }
    out.reverse();
    out
}

/// What `sessions` spent over the last `days` days up to `today`, or ever when `days` is `None`. `names` gives each
/// schedule's name by id. A session counts when it spent something in that time.
pub fn usage(sessions: &[Meta], days: Option<u32>, today: &str, names: &BTreeMap<String, String>) -> Usage {
    let window = days.map(|n| last_days(today, n));
    let from = window.as_ref().and_then(|w| w.first().cloned());
    let mut u = Usage::default();
    let mut bars: BTreeMap<String, f64> = BTreeMap::new();
    if let Some(w) = &window {
        bars.extend(w.iter().map(|d| (d.clone(), 0.0)));
    }
    let mut models: BTreeMap<String, f64> = BTreeMap::new();
    let mut schedules: BTreeMap<String, Part> = BTreeMap::new();
    for m in sessions {
        let mut spent = 0.0;
        for (day, by_model) in days_of(m) {
            if from.as_ref().is_some_and(|f| &day < f) || day.as_str() > today {
                continue;
            }
            let usd: f64 = by_model.values().sum();
            spent += usd;
            let key = if window.is_some() { day.clone() } else { day.chars().take(7).collect() };
            *bars.entry(key).or_default() += usd;
            for (name, c) in by_model {
                *models.entry(name).or_default() += c;
            }
        }
        if spent <= 0.0 {
            continue;
        }
        u.unpriced |= !m.meter.cost_known;
        u.total += spent;
        let part = match &m.schedule {
            Some(id) => schedules.entry(id.clone()).or_default(),
            None => &mut u.chats,
        };
        part.sessions += 1;
        part.usd += spent;
    }
    u.bars = bars.into_iter().map(|(when, usd)| Bar { when, usd }).collect();
    u.models = models
        .into_iter()
        .filter(|(_, c)| *c > 0.0)
        .map(|(name, usd)| ModelPart { name: if name.is_empty() { "Other".into() } else { name }, usd })
        .collect();
    u.models.sort_by(|a, b| b.usd.total_cmp(&a.usd));
    u.schedules = schedules
        .into_iter()
        .map(|(id, p)| SchedulePart {
            name: names.get(&id).cloned().unwrap_or_else(|| "Removed schedule".into()),
            id,
            sessions: p.sessions,
            usd: p.usd,
        })
        .collect();
    u.schedules.sort_by(|a, b| b.usd.total_cmp(&a.usd));
    u
}

#[cfg(test)]
mod tests {
    use super::*;
    use leeway_core::meter::Meter;

    fn meta(schedule: Option<&str>, days: &[(&str, &str, f64)]) -> Meta {
        let mut meter = Meter { cost_known: true, ..Meter::default() };
        for (day, model, usd) in days {
            *meter.days.entry(day.to_string()).or_default().entry(model.to_string()).or_default() += usd;
            meter.cost_usd += usd;
        }
        Meta { schedule: schedule.map(str::to_string), meter, ..Meta::default() }
    }

    #[test]
    fn splits_chats_schedules_days_and_models() {
        let names = BTreeMap::from([("s1".to_string(), "Nightly".to_string())]);
        let all = [
            meta(None, &[("2026-12-20", "big", 1.0), ("2026-12-22", "fast", 0.5)]),
            meta(Some("s1"), &[("2026-12-21", "fast", 0.25)]),
            meta(Some("s2"), &[("2026-11-01", "big", 4.0)]),
        ];
        let week = usage(&all, Some(7), "2026-12-22", &names);
        assert!((week.total - 1.75).abs() < 1e-9);
        assert_eq!((week.chats.sessions, week.schedules.len()), (1, 1));
        assert_eq!((week.schedules[0].name.as_str(), week.schedules[0].sessions), ("Nightly", 1));
        assert_eq!(week.bars.len(), 7);
        assert_eq!(week.bars.first().map(|b| b.when.as_str()), Some("2026-12-16"));
        assert!((week.bars[6].usd - 0.5).abs() < 1e-9);
        assert_eq!(week.models[0].name, "big");
        let ever = usage(&all, None, "2026-12-22", &names);
        assert!((ever.total - 5.75).abs() < 1e-9);
        assert_eq!(ever.bars.iter().map(|b| b.when.as_str()).collect::<Vec<_>>(), ["2026-11", "2026-12"]);
        assert_eq!(ever.schedules[0].name, "Removed schedule");
    }

    #[test]
    fn old_sessions_count_on_their_last_day() {
        let mut m = meta(None, &[]);
        m.meter.cost_usd = 2.0;
        m.updated = 1_766_400_000.0;
        let day = date_of(m.updated);
        let u = usage(&[m], None, "2099-01-01", &BTreeMap::new());
        assert!((u.total - 2.0).abs() < 1e-9);
        assert_eq!(u.bars[0].when, day[..7]);
        assert_eq!(u.models[0].name, "Other");
    }
}
