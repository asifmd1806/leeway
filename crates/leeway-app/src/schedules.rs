//! Scheduled sessions: a task that starts a new session on a schedule, with the same instructions each time.
//!
//! A schedule has a name, a description, the instructions each run starts with, where it runs (a project, or the
//! person's home folder), when it runs (a [`Recurrence`] in the computer's own time zone), and its [`Permissions`]:
//! Auto-approve or Approve all (see [`leeway_core::permission`]). Each
//! run is an ordinary session, marked with the schedule's id, so it can be opened, continued, forked or deleted like
//! any other.
//!
//! Schedules are kept in `~/.leeway/schedules.json`:
//!
//! ```json
//! {"schedules": [{
//!     "id": "sch-20261210-090000-1a2b3c",
//!     "name": "Morning triage",
//!     "description": "Sort new issues",
//!     "instructions": "Read the issues opened since yesterday and ...",
//!     "project": "p-20261209-062211-3fa2c1",
//!     "when": {"every": "weekly", "days": ["mon", "wed", "fri"], "times": ["09:00"]},
//!     "permissions": {"mode": "auto"},
//!     "paused": false,
//!     "ends_at": 1767205800.0,
//!     "next_run": 1765337400.0,
//!     "runs": [{"session": "20261210-090000-4d5e6f", "status": "done", "...": "..."}]
//! }]}
//! ```
//!
//! `ends_at` (Unix seconds, optional) is when it stops: no run is due after it, and once it passes the schedule has
//! ended. It stays in the list with its runs until it is deleted, and setting a later end (or none) starts it again.
//!
//! A **routine** is a schedule that belongs to a bot (`"bot": ID`, the bot's project id): it runs in the bot's project,
//! each run is a thread of the bot's chat that reports there, and it pauses after [`PAUSE_AFTER_FAILURES`] failed runs
//! in a row (see [`crate::scheduler`]).
//!
//! Every process that runs schedules (the desktop app, `leeway serve`, `leeway scheduler run`) reads and writes the
//! file under a lock file beside it, and claims a run by moving `next_run` on before starting it, so two of them
//! never start the same run (see [`crate::scheduler`]). Schedules run only while one of them is running: times
//! that pass while none is are skipped, and the schedule shows how many were missed.

use jiff::civil::{Date, Time, Weekday};
use jiff::tz::TimeZone;
use jiff::Timestamp;
use leeway_core::permission::Mode;
use leeway_core::util::now;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How many runs a schedule remembers (the sessions themselves stay until deleted).
pub const KEEP_RUNS: usize = 100;

/// The runner older versions gave a run copied from a host that ran a bot's routines by itself: `host:KEY`.
const HOST_RUNNER: &str = "host:";

/// The shortest interval between runs.
pub const MIN_INTERVAL_MINUTES: u32 = 5;
/// A routine pauses after this many failed runs in a row.
pub const PAUSE_AFTER_FAILURES: usize = 3;
/// A run that starts this late (the computer was asleep, or nothing was running) still counts as on time.
pub const GRACE_S: f64 = 10.0 * 60.0;

/// When a schedule runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "every", rename_all = "snake_case")]
pub enum Recurrence {
    /// Every `minutes` minutes, counted from `from` (Unix seconds): the same instants whatever the time zone does.
    Interval { minutes: u32, from: f64 },
    /// Every hour at `minute` past the hour (0-59), on the schedule's clock.
    Hourly { minute: u8 },
    /// Every day at each of `times` (`HH:MM`, local time in the schedule's time zone).
    Daily { times: Vec<String> },
    /// On each of `days` (`mon` .. `sun`) at each of `times`.
    Weekly { days: Vec<String>, times: Vec<String> },
    /// On each of `days` of the month (1-31; a month with fewer days runs on its last day) at each of `times`.
    /// Older files that hold one `day` read as a list of one.
    Monthly {
        #[serde(alias = "day", deserialize_with = "one_or_many")]
        days: Vec<u8>,
        times: Vec<String>,
    },
}

/// A day of the month as a number, or a list of them.
fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(u8),
        Many(Vec<u8>),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::One(n) => vec![n],
        OneOrMany::Many(v) => v,
    })
}

fn ordinal(n: u8) -> String {
    let nth = match n {
        1 | 21 | 31 => "st",
        2 | 22 => "nd",
        3 | 23 => "rd",
        _ => "th",
    };
    format!("{n}{nth}")
}

const DAYS: [(&str, Weekday, &str); 7] = [
    ("mon", Weekday::Monday, "Monday"),
    ("tue", Weekday::Tuesday, "Tuesday"),
    ("wed", Weekday::Wednesday, "Wednesday"),
    ("thu", Weekday::Thursday, "Thursday"),
    ("fri", Weekday::Friday, "Friday"),
    ("sat", Weekday::Saturday, "Saturday"),
    ("sun", Weekday::Sunday, "Sunday"),
];

fn weekday(name: &str) -> Option<Weekday> {
    let n = name.trim().to_ascii_lowercase();
    DAYS.iter().find(|(short, _, long)| n == *short || n == long.to_ascii_lowercase()).map(|(_, d, _)| *d)
}

/// `HH:MM` (24-hour) as a time of day.
pub fn parse_time(text: &str) -> anyhow::Result<Time> {
    let t = text.trim();
    let (h, m) =
        t.split_once(':').ok_or_else(|| anyhow::anyhow!("{t:?} is not a time; write it as HH:MM, like 09:30"))?;
    let h: i8 = h.trim().parse().map_err(|_| anyhow::anyhow!("{t:?} is not a time; write it as HH:MM"))?;
    let m: i8 = m.trim().parse().map_err(|_| anyhow::anyhow!("{t:?} is not a time; write it as HH:MM"))?;
    if !(0..24).contains(&h) || !(0..60).contains(&m) {
        anyhow::bail!("{t:?} is not a time of day (00:00 to 23:59)");
    }
    Ok(Time::new(h, m, 0, 0)?)
}

fn times_of(times: &[String]) -> anyhow::Result<Vec<Time>> {
    if times.is_empty() {
        anyhow::bail!("give at least one time of day");
    }
    let mut out = times.iter().map(|t| parse_time(t)).collect::<anyhow::Result<Vec<_>>>()?;
    out.sort();
    out.dedup();
    Ok(out)
}

impl Recurrence {
    /// Tidy the recurrence (times as `HH:MM`, sorted; days as `mon`.., in week order) or say what is wrong with it.
    pub fn normalized(self) -> anyhow::Result<Recurrence> {
        let fmt = |ts: Vec<Time>| ts.iter().map(|t| format!("{:02}:{:02}", t.hour(), t.minute())).collect::<Vec<_>>();
        Ok(match self {
            Recurrence::Interval { minutes, from } => {
                if minutes < MIN_INTERVAL_MINUTES {
                    anyhow::bail!("the shortest interval is {MIN_INTERVAL_MINUTES} minutes");
                }
                if minutes > 31 * 24 * 60 {
                    anyhow::bail!("the longest interval is 31 days; use a monthly schedule for longer");
                }
                Recurrence::Interval {
                    minutes,
                    from: if from > 0.0 { from.floor() } else { (now() / 60.0).ceil() * 60.0 },
                }
            }
            Recurrence::Hourly { minute } => {
                if minute > 59 {
                    anyhow::bail!("the minute past the hour is 0 to 59");
                }
                Recurrence::Hourly { minute }
            }
            Recurrence::Daily { times } => Recurrence::Daily { times: fmt(times_of(&times)?) },
            Recurrence::Weekly { days, times } => {
                if days.is_empty() {
                    anyhow::bail!("pick at least one day of the week");
                }
                for d in &days {
                    weekday(d).ok_or_else(|| {
                        anyhow::anyhow!("{d:?} is not a day of the week (mon, tue, wed, thu, fri, sat, sun)")
                    })?;
                }
                let days = DAYS
                    .iter()
                    .filter(|(_, w, _)| days.iter().any(|d| weekday(d) == Some(*w)))
                    .map(|(s, _, _)| s.to_string())
                    .collect();
                Recurrence::Weekly { days, times: fmt(times_of(&times)?) }
            }
            Recurrence::Monthly { mut days, times } => {
                if days.is_empty() {
                    anyhow::bail!("pick at least one day of the month");
                }
                if days.iter().any(|d| !(1..=31).contains(d)) {
                    anyhow::bail!("a day of the month is 1 to 31");
                }
                days.sort();
                days.dedup();
                Recurrence::Monthly { days, times: fmt(times_of(&times)?) }
            }
        })
    }

    /// The first run strictly after `after` (Unix seconds), in `tz`. A time that a clock change skips runs at the
    /// first moment after the gap; a time the clocks pass twice runs the first time.
    pub fn next_after(&self, tz: &TimeZone, after: f64) -> Option<f64> {
        match self {
            Recurrence::Interval { minutes, from } => {
                let step = *minutes as f64 * 60.0;
                if step <= 0.0 {
                    return None;
                }
                if after < *from {
                    return Some(*from);
                }
                let k = ((after - from) / step).floor() + 1.0;
                Some(from + k * step)
            }
            Recurrence::Hourly { minute } => {
                // This hour's :MM on the schedule's clock, or the next hour's if that has passed.
                let z = Timestamp::from_second(after.floor() as i64).ok()?.to_zoned_datetime(tz.clone());
                let mut at = z.with().minute(*minute as i8).second(0).subsec_nanosecond(0).build().ok()?;
                for _ in 0..3 {
                    let s = at.timestamp().as_second() as f64;
                    if s > after {
                        return Some(s);
                    }
                    at = at.checked_add(jiff::Span::new().hours(1)).ok()?;
                }
                None
            }
            Recurrence::Daily { times } | Recurrence::Weekly { times, .. } | Recurrence::Monthly { times, .. } => {
                let times = times_of(times).ok()?;
                let start = Timestamp::from_second(after.floor() as i64).ok()?.to_zoned_datetime(tz.clone()).date();
                let mut date = start.yesterday().ok()?;
                // Over a year of days covers every monthly and weekly schedule.
                for _ in 0..400 {
                    if self.runs_on(date) {
                        for t in &times {
                            let Ok(z) = date.to_datetime(*t).to_zoned_datetime(tz.clone()) else { continue };
                            let s = z.timestamp().as_second() as f64;
                            if s > after {
                                return Some(s);
                            }
                        }
                    }
                    date = date.tomorrow().ok()?;
                }
                None
            }
        }
    }

    fn runs_on(&self, date: Date) -> bool {
        match self {
            Recurrence::Interval { .. } | Recurrence::Hourly { .. } | Recurrence::Daily { .. } => true,
            Recurrence::Weekly { days, .. } => days.iter().any(|d| weekday(d) == Some(date.weekday())),
            Recurrence::Monthly { days, .. } => days.iter().any(|d| date.day() == (*d as i8).min(date.days_in_month())),
        }
    }

    /// In words: "every day at 09:00", "Mon, Wed and Fri at 09:00 and 17:00", "every 2 hours".
    pub fn describe(&self) -> String {
        let list = |items: &[String]| match items {
            [] => String::new(),
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        };
        match self {
            Recurrence::Interval { minutes, .. } => match minutes {
                m if m % (24 * 60) == 0 && *m == 24 * 60 => "every day".into(),
                m if m % (24 * 60) == 0 => format!("every {} days", m / (24 * 60)),
                60 => "every hour".into(),
                m if m % 60 == 0 => format!("every {} hours", m / 60),
                m => format!("every {m} minutes"),
            },
            Recurrence::Hourly { minute: 0 } => "every hour, on the hour".into(),
            Recurrence::Hourly { minute } => format!("every hour at {minute:02} past"),
            Recurrence::Daily { times } => format!("every day at {}", list(times)),
            Recurrence::Weekly { days, times } => {
                let names: Vec<String> = days
                    .iter()
                    .filter_map(|d| DAYS.iter().find(|(s, _, _)| s == d).map(|(_, _, l)| l[..3].to_string()))
                    .collect();
                let on = match names.join(",").as_str() {
                    "Mon,Tue,Wed,Thu,Fri" => "weekdays".to_string(),
                    "Sat,Sun" => "weekends".to_string(),
                    "Mon,Tue,Wed,Thu,Fri,Sat,Sun" => "every day".to_string(),
                    _ => format!("every {}", list(&names)),
                };
                format!("{on} at {}", list(times))
            }
            Recurrence::Monthly { days, times } => {
                let names: Vec<String> = days.iter().map(|d| ordinal(*d)).collect();
                let last = if days.iter().any(|d| *d >= 29) { " (or the month's last day)" } else { "" };
                format!("monthly on the {}{last} at {}", list(&names), list(times))
            }
        }
    }
}

/// What a scheduled run may do: `auto` (Auto-approve: a destructive tool call waits for the person to allow or
/// decline it; the rest run) or `bypass` (Approve all: every tool call runs). A session can also
/// ask before every call, but nobody watches a scheduled run as it goes, so schedules have only these two.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Permissions {
    /// `auto` or `bypass`.
    pub mode: String,
}

impl Default for Permissions {
    fn default() -> Permissions {
        Permissions { mode: "auto".into() }
    }
}

impl Permissions {
    pub fn normalized(mut self) -> anyhow::Result<Permissions> {
        let mode = match Mode::parse(&self.mode) {
            Some(m @ (Mode::Auto | Mode::Bypass)) => m,
            _ => anyhow::bail!("unknown permission mode {:?} for a schedule; use auto or bypass", self.mode),
        };
        self.mode = mode.as_str().into();
        Ok(self)
    }

    /// The run's mode: Bypass only when it says so (an older file's other modes are Auto).
    pub fn mode(&self) -> Mode {
        match Mode::parse(&self.mode) {
            Some(Mode::Bypass) => Mode::Bypass,
            _ => Mode::Auto,
        }
    }

    /// In words, for lists.
    pub fn describe(&self) -> String {
        match self.mode() {
            Mode::Bypass => "Approve all",
            _ => "Auto-approve",
        }
        .into()
    }
}

/// A tool call a run is waiting on the person to allow or decline.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Waiting {
    pub tool: String,
    /// The call in a few words: its description or command.
    pub what: String,
    /// Why the Auto-approve check asks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub since: f64,
}

/// One run of a schedule.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    /// The run's own id (`run-...`), set when it is claimed.
    pub id: String,
    /// The run's session, once it has one (a missed run has none).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The time it was due (Unix seconds); for a run started by hand, when it was asked for.
    pub due: f64,
    pub started: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished: Option<f64>,
    /// `running`, `done`, `failed`, `stopped` (asked to stop, or the program running it ended), `missed` (times that
    /// passed while nothing was running schedules) or `skipped` (the previous run was still going).
    pub status: String,
    /// While running: the tool call it is waiting on the person for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting: Option<Waiting>,
    /// The person's answer to `waiting`: `allow` or `decline`, until the run reads it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// `schedule` or `manual` (Run now).
    pub trigger: String,
    /// The run's last reply or why it ended, shortened.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
    /// How many due times this entry stands for (a missed entry).
    #[serde(skip_serializing_if = "is_one")]
    pub count: u32,
    /// The program running it (see [`Runner`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runner: Option<String>,
    /// Asked to stop: the runner interrupts the run when it sees this.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stop: bool,
}

fn is_one(n: &u32) -> bool {
    *n <= 1
}

/// A scheduled session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The message each run starts with.
    pub instructions: String,
    /// The project its runs belong to and start in (its working folder, source folders and workbenches). Without
    /// one, runs start in the person's home folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Explicit Space owner (never a legacy Project).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// A routine: the bot it belongs to (the bot's project id, which is also its `project`). Set when it is made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot: Option<String>,
    /// `provider/model` for its runs; unset uses the model new sessions use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub when: Recurrence,
    /// The IANA time zone its times are in. Empty, as the app and CLI leave it, follows the computer's own zone.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub timezone: String,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub paused: bool,
    /// When it stops running (Unix seconds): a time due after it doesn't run. None runs until it is deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<f64>,
    pub created: f64,
    pub updated: f64,
    /// When it runs next (Unix seconds); None while paused.
    #[serde(default)]
    pub next_run: Option<f64>,
    /// Its latest runs, oldest first.
    #[serde(default)]
    pub runs: Vec<Run>,
    /// Keys written by a newer Leeway, kept as they are.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Schedule {
    pub fn tz(&self) -> TimeZone {
        if self.timezone.is_empty() {
            return TimeZone::system();
        }
        TimeZone::get(&self.timezone).unwrap_or_else(|_| TimeZone::system())
    }

    /// The run after `after`, unless paused or it would be after the end.
    pub fn next_after(&self, after: f64) -> Option<f64> {
        if self.paused {
            return None;
        }
        self.when.next_after(&self.tz(), after).filter(|n| self.ends_at.is_none_or(|e| *n <= e))
    }

    /// Whether it has ended at `at`: its end has passed, or no time of its cadence comes before it.
    pub fn ended(&self, at: f64) -> bool {
        self.ends_at.is_some_and(|e| at > e || self.when.next_after(&self.tz(), at).is_none_or(|n| n > e))
    }

    /// The run under way, if one is.
    pub fn running(&self) -> Option<&Run> {
        self.runs.iter().rev().find(|r| r.status == "running")
    }

    pub fn push_run(&mut self, run: Run) {
        self.runs.push(run);
        if self.runs.len() > KEEP_RUNS {
            let cut = self.runs.len() - KEEP_RUNS;
            self.runs.drain(..cut);
        }
    }

    /// How many of its latest runs failed in a row (runs that were missed, skipped or are under way don't count).
    pub fn failed_in_a_row(&self) -> usize {
        self.runs
            .iter()
            .rev()
            .filter(|r| matches!(r.status.as_str(), "done" | "failed" | "stopped"))
            .take_while(|r| r.status == "failed")
            .count()
    }

    /// A run by its id or its session's id.
    pub fn run_mut(&mut self, id: &str) -> Option<&mut Run> {
        self.runs.iter_mut().rev().find(|r| r.id == id || r.session.as_deref() == Some(id))
    }
}

/// What a new schedule, or a change to one, gives. Fields left out of a change stay as they are.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub name: Option<String>,
    pub description: Option<String>,
    pub instructions: Option<String>,
    /// A project id; an empty string takes the schedule out of its project. A routine's project is its bot.
    pub project: Option<String>,
    /// A Space id; an empty string removes this owner.
    pub space: Option<String>,
    /// Makes it a routine of this bot (its id or name). Only when it is made.
    pub bot: Option<String>,
    /// `provider/model`; an empty string goes back to the model new sessions use.
    pub model: Option<String>,
    pub when: Option<Recurrence>,
    pub permissions: Option<Permissions>,
    pub paused: Option<bool>,
    /// When it stops: `YYYY-MM-DDTHH:MM` on its clock (a date alone is the end of that day), or a time with an
    /// offset. An empty string takes the end away, so it runs until it is deleted.
    pub ends: Option<String>,
}

/// The computer's time zone, by its IANA name (UTC when the system doesn't say).
pub fn system_timezone() -> String {
    TimeZone::system().iana_name().unwrap_or("UTC").to_string()
}

/// `~/.leeway/schedules.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Schedules {
    #[serde(default)]
    pub schedules: Vec<Schedule>,
    /// The programs running schedules, and when each last said it was alive (see [`Runner`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runners: Vec<Runner>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Calendar projection limits. A week is always seven civil dates in the display zone, not 7 * 24 hours.
pub const MAX_CALENDAR_WEEKS: u32 = 52;
const MAX_CALENDAR_DAY_RUNS: usize = 100;

/// A projected due instant, not an actual run or an estimate of its duration.
#[derive(Debug, Serialize)]
pub struct UpcomingOccurrence {
    pub schedule: String,
    pub due: f64,
}

#[derive(Debug, Serialize)]
pub struct UpcomingDay {
    /// Calendar date on the scheduler computer's clock (YYYY-MM-DD).
    pub date: String,
    pub occurrences: Vec<UpcomingOccurrence>,
    /// More due instants exist than can be shown in the bounded calendar column.
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct UpcomingWeek {
    pub offset: u32,
    pub today: String,
    pub timezone: String,
    pub days: Vec<UpcomingDay>,
}

/// Project the next seven civil dates, using the scheduler's persisted next-run cursor and its existing recurrence
/// calculation. No store mutation, claims or run creation; this predicts due instants, not guaranteed executions.
/// Past due times aren't backfilled, and paused/ended/missing-cursor schedules have no calendar occurrences.
pub fn upcoming_week(
    schedules: &[Schedule],
    paused_bots: &std::collections::HashSet<String>,
    at: f64,
    tz: &TimeZone,
    offset: u32,
) -> anyhow::Result<UpcomingWeek> {
    if offset > MAX_CALENDAR_WEEKS {
        anyhow::bail!("calendar week offset must be between 0 and {MAX_CALENDAR_WEEKS}");
    }
    let today = Timestamp::from_second(at.floor() as i64)?.to_zoned_datetime(tz.clone()).date();
    let mut date = today;
    for _ in 0..today.weekday().to_monday_zero_offset() {
        date = date.yesterday()?;
    }
    for _ in 0..offset * 7 {
        date = date.tomorrow()?;
    }
    let boundary = |d: Date| -> anyhow::Result<f64> {
        Ok(d.to_datetime(Time::MIN).to_zoned_datetime(tz.clone())?.timestamp().as_second() as f64)
    };
    let active: Vec<_> = schedules
        .iter()
        .filter(|s| {
            !s.paused && s.next_run.is_some() && !s.ended(at) && s.bot.as_ref().is_none_or(|b| !paused_bots.contains(b))
        })
        .collect();
    let mut days = Vec::with_capacity(7);
    for _ in 0..7 {
        let tomorrow = date.tomorrow()?;
        let from = boundary(date)?.max(at);
        let until = boundary(tomorrow)?;
        let mut candidates = Vec::new();
        let is_in_day = |s: &Schedule, due: f64| {
            due.is_finite() && due >= from && due < until && s.ends_at.is_none_or(|e| due <= e)
        };
        if from < until {
            for &s in &active {
                let Some(cursor) = s.next_run else { continue };
                // A missing cursor is not evidence of a scheduled run. For a future date, seek from its exact
                // start (inclusive), rather than replaying every intervening interval from the stored cursor.
                let first = if cursor >= from { Some(cursor) } else { s.next_after(from - 0.001) };
                if let Some(due) = first.filter(|due| is_in_day(s, *due)) {
                    candidates.push((s, due));
                }
            }
        }
        let mut occurrences = Vec::new();
        // Merge the candidates' ordered streams, advancing only the earliest schedule. This caps output and
        // computation per day even for dense five-minute intervals; tied instants use stable schedule IDs.
        while occurrences.len() < MAX_CALENDAR_DAY_RUNS {
            let Some((index, _)) = candidates
                .iter()
                .enumerate()
                .min_by(|(_, (a, ta)), (_, (b, tb))| ta.total_cmp(tb).then_with(|| a.id.cmp(&b.id)))
            else {
                break;
            };
            let (s, due) = candidates.swap_remove(index);
            occurrences.push(UpcomingOccurrence { schedule: s.id.clone(), due });
            if let Some(next) = s.next_after(due).filter(|n| *n > due && is_in_day(s, *n)) {
                candidates.push((s, next));
            }
        }
        days.push(UpcomingDay { date: date.to_string(), occurrences, truncated: !candidates.is_empty() });
        date = tomorrow;
    }
    Ok(UpcomingWeek { offset, today: today.to_string(), timezone: tz.iana_name().unwrap_or("UTC").into(), days })
}

/// A program that runs schedules: the desktop app, `leeway serve` or `leeway scheduler run`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Runner {
    /// `kind-pid-start`, unique per program run.
    pub id: String,
    /// `app`, `serve`, `daemon` or `cli` (one `leeway schedule run`).
    pub kind: String,
    pub pid: u32,
    pub started: f64,
    /// When it last said it was alive.
    pub beat: f64,
}

/// A runner that has not said it is alive for this long has stopped (it beats every [`BEAT`]).
pub const RUNNER_STALE_S: f64 = 150.0;
pub const BEAT: Duration = Duration::from_secs(30);

impl Runner {
    pub fn alive(&self, at: f64) -> bool {
        at - self.beat < RUNNER_STALE_S
    }
}

pub fn default_path() -> PathBuf {
    leeway_core::config::home().join("schedules.json")
}

fn lock_path(path: &Path) -> PathBuf {
    path.with_extension("json.lock")
}

/// Holds the lock file while alive.
pub(crate) struct Lock(PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Take the lock beside `path`: create it, waiting while another program holds it. A lock older than 30 seconds
/// was left by a program that ended mid-write, and is taken over.
pub(crate) fn lock(path: &Path) -> anyhow::Result<Lock> {
    let l = lock_path(path);
    if let Some(dir) = l.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&l) {
            Ok(mut f) => {
                use std::io::Write;
                let _ = write!(f, "{}", std::process::id());
                return Ok(Lock(l));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let old = std::fs::metadata(&l).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
                if old.is_some_and(|age| age > Duration::from_secs(30)) {
                    let _ = std::fs::remove_file(&l);
                    continue;
                }
                if std::time::Instant::now() > deadline {
                    anyhow::bail!("{} is held by another program; try again", l.display());
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(anyhow::anyhow!("{}: {e}", l.display())),
        }
    }
}

fn new_id() -> String {
    format!("sch-{}", leeway_core::util::new_session_id())
}

impl Schedules {
    /// Read `path`; a missing file is no schedules.
    pub fn load(path: &Path) -> anyhow::Result<Schedules> {
        leeway_core::json_store::load(path, leeway_core::json_store::EmptyFile::Default)
    }

    fn save(&self, path: &Path) -> anyhow::Result<()> {
        leeway_core::json_store::save(path, self)
    }

    /// Read `path` under its lock, let `f` change it, and write it back if `f` succeeded.
    pub fn update<T>(path: &Path, f: impl FnOnce(&mut Schedules) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let _held = lock(path)?;
        let mut s = Schedules::load(path)?;
        let out = f(&mut s)?;
        s.save(path)?;
        Ok(out)
    }

    pub fn get(&self, id: &str) -> Option<&Schedule> {
        self.schedules.iter().find(|s| s.id == id)
    }

    /// A schedule by id, its name (ignoring case), or a unique start of its id or its name.
    pub fn find(&self, key: &str) -> anyhow::Result<&Schedule> {
        let k = key.trim();
        if let Some(s) = self.get(k) {
            return Ok(s);
        }
        let by_name: Vec<&Schedule> = self.schedules.iter().filter(|s| s.name.eq_ignore_ascii_case(k)).collect();
        if by_name.len() == 1 {
            return Ok(by_name[0]);
        }
        let lower = k.to_lowercase();
        let by_id: Vec<&Schedule> = self
            .schedules
            .iter()
            .filter(|s| !k.is_empty() && (s.id.starts_with(k) || s.name.to_lowercase().starts_with(&lower)))
            .collect();
        match (by_name.len(), by_id.len()) {
            (0, 1) => Ok(by_id[0]),
            (0, 0) => anyhow::bail!("no schedule {k:?}; `leeway schedule list` shows them"),
            _ => anyhow::bail!("more than one schedule matches {k:?}; use its id"),
        }
    }

    pub fn find_mut(&mut self, key: &str) -> anyhow::Result<&mut Schedule> {
        let id = self.find(key)?.id.clone();
        Ok(self.schedules.iter_mut().find(|s| s.id == id).expect("found"))
    }

    /// Add a schedule. Name, instructions and when are required.
    pub fn create(&mut self, d: Draft) -> anyhow::Result<Schedule> {
        let at = now();
        let mut s = Schedule {
            id: new_id(),
            name: String::new(),
            description: String::new(),
            instructions: String::new(),
            project: None,
            space: None,
            bot: None,
            model: None,
            when: d.when.clone().ok_or_else(|| anyhow::anyhow!("say when it runs"))?,
            timezone: String::new(),
            permissions: Permissions::default(),
            paused: false,
            ends_at: None,
            created: at,
            updated: at,
            next_run: None,
            runs: vec![],
            extra: Map::new(),
        };
        if let Some(b) = d.bot.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
            let store = leeway_core::project::Projects::load(&leeway_core::project::default_path())?;
            let bot = leeway_core::bot::find(&store, b)?;
            s.bot = Some(bot.id.clone());
            s.project = Some(bot.id.clone());
        }
        apply(&mut s, d)?;
        if s.name.is_empty() {
            anyhow::bail!("give the schedule a name");
        }
        if self.schedules.iter().any(|o| o.bot == s.bot && o.name.eq_ignore_ascii_case(&s.name)) {
            anyhow::bail!(
                "there is already a {} named {:?}",
                if s.bot.is_some() { "routine" } else { "schedule" },
                s.name
            );
        }
        s.next_run = s.next_after(at);
        self.schedules.push(s.clone());
        Ok(s)
    }

    /// Change a schedule. A change to when it runs (or un-pausing it) works out its next run again.
    pub fn edit(&mut self, key: &str, d: Draft) -> anyhow::Result<Schedule> {
        let id = self.find(key)?.id.clone();
        let bot = self.get(&id).and_then(|s| s.bot.clone());
        if d.bot.as_deref().is_some_and(|b| !b.trim().is_empty() && Some(b.trim()) != bot.as_deref()) {
            anyhow::bail!("a schedule's bot is set when it is made");
        }
        if let Some(n) = &d.name {
            if self.schedules.iter().any(|o| o.id != id && o.bot == bot && o.name.eq_ignore_ascii_case(n.trim())) {
                anyhow::bail!(
                    "there is already a {} named {:?}",
                    if bot.is_some() { "routine" } else { "schedule" },
                    n.trim()
                );
            }
        }
        let s = self.schedules.iter_mut().find(|s| s.id == id).expect("found");
        let before = (s.when.clone(), s.timezone.clone(), s.paused, s.ends_at);
        apply(s, d)?;
        s.updated = now();
        if (s.when.clone(), s.timezone.clone(), s.paused, s.ends_at) != before || s.next_run.is_none() {
            s.next_run = s.next_after(now());
        }
        Ok(s.clone())
    }

    pub fn remove(&mut self, key: &str) -> anyhow::Result<Schedule> {
        let id = self.find(key)?.id.clone();
        let at = self.schedules.iter().position(|s| s.id == id).expect("found");
        Ok(self.schedules.remove(at))
    }

    /// Take out every routine of `bot` (its project id), when the bot is removed. Returns how many.
    pub fn remove_bot(&mut self, bot: &str) -> usize {
        let before = self.schedules.len();
        self.schedules.retain(|s| s.bot.as_deref() != Some(bot));
        before - self.schedules.len()
    }

    /// Record that `runner` is alive, and forget runners that stopped long ago.
    pub fn beat(&mut self, runner: &Runner) {
        let at = now();
        self.runners.retain(|r| r.id != runner.id && at - r.beat < 24.0 * 3600.0);
        self.runners.push(Runner { beat: at, ..runner.clone() });
    }

    /// The runners alive now.
    pub fn live_runners(&self) -> Vec<&Runner> {
        let at = now();
        self.runners.iter().filter(|r| r.alive(at)).collect()
    }

    /// Mark runs whose runner stopped (the program ended or crashed mid-run) as stopped. Returns how many.
    pub fn settle_orphans(&mut self) -> usize {
        let at = now();
        let live: Vec<String> = self.runners.iter().filter(|r| r.alive(at)).map(|r| r.id.clone()).collect();
        let mut n = 0;
        for s in &mut self.schedules {
            for r in &mut s.runs {
                if r.status == "running"
                    && !r.runner.as_ref().is_some_and(|id| live.contains(id))
                    && at - r.started > RUNNER_STALE_S
                {
                    // A run an older version copied from a host that ran the bot's routines by itself.
                    let host = r.runner.as_deref().is_some_and(|id| id.starts_with(HOST_RUNNER));
                    r.status = "stopped".into();
                    r.finished = Some(at);
                    r.waiting = None;
                    r.answer = None;
                    r.summary = Some(if host {
                        "The host ran this on its own; routines now run from this computer.".into()
                    } else {
                        "The program running it ended before the run finished.".into()
                    });
                    n += 1;
                }
            }
        }
        n
    }
}

/// Apply a draft's fields to `s`, checking each.
fn apply(s: &mut Schedule, d: Draft) -> anyhow::Result<()> {
    if let Some(n) = d.name {
        let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
        if n.is_empty() {
            anyhow::bail!("give the schedule a name");
        }
        if n.chars().count() > 100 {
            anyhow::bail!("the name is longer than 100 characters");
        }
        s.name = n;
    }
    if let Some(v) = d.description {
        s.description = v.trim().to_string();
    }
    if let Some(v) = d.instructions {
        s.instructions = v.trim().to_string();
    }
    if s.instructions.is_empty() {
        anyhow::bail!("write the instructions each run starts with");
    }
    // Space and bot project ownership are mutually exclusive. A routine cannot change its owner.
    if s.bot.is_some() {
        anyhow::ensure!(
            d.space.as_deref().is_none_or(|v| v.trim().is_empty()),
            "a bot routine cannot belong to a Space"
        );
    } else {
        if let Some(p) = d.project {
            let p = p.trim();
            s.project = if p.is_empty() {
                None
            } else {
                let store = leeway_core::project::Projects::load(&leeway_core::project::default_path())?;
                let found = store.find(p)?;
                Some(found.id.clone())
            };
        }
        if let Some(id) = d.space {
            let id = id.trim();
            s.space = if id.is_empty() {
                None
            } else {
                let store = leeway_core::space::Spaces::load(&leeway_core::space::default_path())?;
                let found = store.get(id).ok_or_else(|| anyhow::anyhow!("no such Space"))?;
                anyhow::ensure!(found.workdir.is_local(), "remote Space schedules are not supported");
                Some(found.id.clone())
            };
        }
    }
    anyhow::ensure!(
        s.space.is_none() || s.project.is_none(),
        "a schedule cannot have both a Project and a Space owner"
    );
    if let Some(m) = d.model {
        let m = m.trim();
        s.model = if m.is_empty() {
            None
        } else if m.contains('/') {
            Some(m.to_string())
        } else {
            anyhow::bail!("give the model as provider/model, like anthropic/claude-sonnet-5");
        };
    }
    if let Some(w) = d.when {
        s.when = w.normalized()?;
    } else {
        s.when = s.when.clone().normalized()?;
    }
    if let Some(p) = d.permissions {
        s.permissions = p.normalized()?;
    }
    if let Some(p) = d.paused {
        s.paused = p;
    }
    if let Some(e) = d.ends {
        let e = e.trim();
        let ends = if e.is_empty() { None } else { Some(parse_end(e, &s.tz())?) };
        if ends != s.ends_at && ends.is_some_and(|e| e <= now()) {
            anyhow::bail!("that end time has passed; pick a later one");
        }
        s.ends_at = ends;
    }
    Ok(())
}

/// An end time as Unix seconds: `YYYY-MM-DDTHH:MM` (or with a space) on `tz`'s clock, a date alone for the end of that
/// day, or a time with an offset like `2026-12-31T18:00+05:30`.
pub fn parse_end(text: &str, tz: &TimeZone) -> anyhow::Result<f64> {
    let t = text.trim();
    if let Ok(ts) = t.parse::<Timestamp>() {
        return Ok(ts.as_second() as f64);
    }
    let end_of_day = |d: Date| d.to_datetime(Time::new(23, 59, 59, 0).expect("a time"));
    let date_only = !t.contains(['T', 't', ' ']);
    let civil = if date_only {
        t.parse::<Date>().ok().map(end_of_day)
    } else {
        t.replacen(' ', "T", 1).parse::<jiff::civil::DateTime>().ok()
    }
    .ok_or_else(|| anyhow::anyhow!("{t:?} is not an end time; write it as YYYY-MM-DDTHH:MM, like 2026-12-31T18:00"))?;
    Ok(civil.to_zoned_datetime(tz.clone())?.timestamp().as_second() as f64)
}

/// `at` in `tz`, for people: `Wed 10 Dec, 09:00`.
pub fn local_label(at: f64, tz: &TimeZone) -> String {
    match Timestamp::from_second(at.floor() as i64) {
        Ok(t) => t.to_zoned_datetime(tz.clone()).strftime("%a %-d %b, %H:%M").to_string(),
        Err(_) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ts(text: &str, tz: &str) -> f64 {
        let dt: jiff::civil::DateTime = text.parse().unwrap();
        dt.to_zoned_datetime(TimeZone::get(tz).unwrap()).unwrap().timestamp().as_second() as f64
    }

    #[test]
    fn daily_weekly_monthly_next_runs() {
        let tz = TimeZone::get("Asia/Kolkata").unwrap();
        let daily = Recurrence::Daily { times: vec!["17:00".into(), "09:00".into()] }.normalized().unwrap();
        assert_eq!(daily, Recurrence::Daily { times: vec!["09:00".into(), "17:00".into()] });
        let at = ts("2026-12-10T08:00", "Asia/Kolkata");
        assert_eq!(daily.next_after(&tz, at), Some(ts("2026-12-10T09:00", "Asia/Kolkata")));
        assert_eq!(
            daily.next_after(&tz, ts("2026-12-10T09:00", "Asia/Kolkata")),
            Some(ts("2026-12-10T17:00", "Asia/Kolkata"))
        );
        assert_eq!(
            daily.next_after(&tz, ts("2026-12-10T18:00", "Asia/Kolkata")),
            Some(ts("2026-12-11T09:00", "Asia/Kolkata"))
        );

        // 2026-12-10 is a Thursday.
        let weekly = Recurrence::Weekly { days: vec!["fri".into(), "Monday".into()], times: vec!["9:30".into()] }
            .normalized()
            .unwrap();
        assert_eq!(weekly, Recurrence::Weekly { days: vec!["mon".into(), "fri".into()], times: vec!["09:30".into()] });
        assert_eq!(weekly.next_after(&tz, at), Some(ts("2026-12-11T09:30", "Asia/Kolkata")));
        assert_eq!(
            weekly.next_after(&tz, ts("2026-12-11T10:00", "Asia/Kolkata")),
            Some(ts("2026-12-14T09:30", "Asia/Kolkata"))
        );
        assert_eq!(weekly.describe(), "every Mon and Fri at 09:30");

        let monthly = Recurrence::Monthly { days: vec![31], times: vec!["06:00".into()] };
        assert_eq!(monthly.next_after(&tz, at), Some(ts("2026-12-31T06:00", "Asia/Kolkata")));
        // February has no 31st: its last day.
        assert_eq!(
            monthly.next_after(&tz, ts("2027-01-31T07:00", "Asia/Kolkata")),
            Some(ts("2027-02-28T06:00", "Asia/Kolkata"))
        );

        // Several days of the month, and an older file's single `day`.
        let twice = Recurrence::Monthly { days: vec![15, 1, 15], times: vec!["06:00".into()] }.normalized().unwrap();
        assert_eq!(twice, Recurrence::Monthly { days: vec![1, 15], times: vec!["06:00".into()] });
        assert_eq!(twice.next_after(&tz, at), Some(ts("2026-12-15T06:00", "Asia/Kolkata")));
        assert_eq!(
            twice.next_after(&tz, ts("2026-12-15T07:00", "Asia/Kolkata")),
            Some(ts("2027-01-01T06:00", "Asia/Kolkata"))
        );
        assert_eq!(twice.describe(), "monthly on the 1st and 15th at 06:00");
        let old: Recurrence = serde_json::from_str(r#"{"every":"monthly","day":3,"times":["06:00"]}"#).unwrap();
        assert_eq!(old, Recurrence::Monthly { days: vec![3], times: vec!["06:00".into()] });
        assert!(Recurrence::Monthly { days: vec![], times: vec!["06:00".into()] }.normalized().is_err());
    }

    #[test]
    fn hourly_runs_at_a_minute_past_each_hour() {
        // Kolkata is UTC+5:30, so :15 there is :45 in UTC: the minute is on the schedule's clock.
        let tz = TimeZone::get("Asia/Kolkata").unwrap();
        let hourly = Recurrence::Hourly { minute: 15 }.normalized().unwrap();
        assert_eq!(
            hourly.next_after(&tz, ts("2026-12-10T08:00", "Asia/Kolkata")),
            Some(ts("2026-12-10T08:15", "Asia/Kolkata"))
        );
        assert_eq!(
            hourly.next_after(&tz, ts("2026-12-10T08:15", "Asia/Kolkata")),
            Some(ts("2026-12-10T09:15", "Asia/Kolkata"))
        );
        assert_eq!(
            hourly.next_after(&tz, ts("2026-12-10T23:50", "Asia/Kolkata")),
            Some(ts("2026-12-11T00:15", "Asia/Kolkata"))
        );
        assert_eq!(hourly.describe(), "every hour at 15 past");
        assert_eq!(Recurrence::Hourly { minute: 0 }.describe(), "every hour, on the hour");
        assert!(Recurrence::Hourly { minute: 60 }.normalized().is_err());
        let json = serde_json::to_string(&hourly).unwrap();
        assert_eq!(json, r#"{"every":"hourly","minute":15}"#);
    }

    #[test]
    fn clock_changes() {
        let tz = TimeZone::get("Europe/London").unwrap();
        // 01:30 does not exist on 2027-03-28: it runs just after the gap, at 02:30 BST.
        let daily = Recurrence::Daily { times: vec!["01:30".into()] };
        let next = daily.next_after(&tz, ts("2027-03-27T12:00", "Europe/London")).unwrap();
        assert_eq!(next, ts("2027-03-28T02:30", "Europe/London"));
        // An interval is the same instants whatever the clocks do.
        let from = ts("2027-03-28T00:00", "Europe/London");
        let every = Recurrence::Interval { minutes: 60, from };
        assert_eq!(every.next_after(&tz, from + 1.0), Some(from + 3600.0));
        assert_eq!(every.next_after(&tz, from - 100.0), Some(from));
        assert!(Recurrence::Interval { minutes: 2, from }.normalized().is_err());
    }

    fn calendar_schedule(id: &str, when: Recurrence, timezone: &str, next_run: Option<f64>) -> Schedule {
        Schedule {
            id: id.into(),
            name: id.into(),
            description: String::new(),
            instructions: "check".into(),
            project: None,
            space: None,
            bot: None,
            model: None,
            when,
            timezone: timezone.into(),
            permissions: Permissions::default(),
            paused: false,
            ends_at: None,
            created: 0.0,
            updated: 0.0,
            next_run,
            runs: vec![],
            extra: Map::new(),
        }
    }

    #[test]
    fn calendar_respects_stored_cursor_pause_end_and_unset_schedule() {
        let zone = "Asia/Kolkata";
        let tz = TimeZone::get(zone).unwrap();
        let at = ts("2026-12-28T08:30", zone);
        let daily = Recurrence::Daily { times: vec!["09:00".into()] };
        let cursor = ts("2026-12-30T09:00", zone);
        let base = calendar_schedule("later", daily.clone(), zone, Some(cursor));
        let paused = Schedule { id: "paused".into(), paused: true, ..base.clone() };
        let unset = Schedule { id: "unset".into(), next_run: None, ..base.clone() };
        let ended = Schedule { id: "ended".into(), ends_at: Some(at - 1.0), ..base.clone() };
        let capped = Schedule { id: "capped".into(), ends_at: Some(cursor), ..base.clone() };
        let bot_paused = Schedule { id: "bot-paused".into(), bot: Some("bot".into()), ..base.clone() };
        let projected = upcoming_week(
            &[base, paused, unset, ended, capped, bot_paused],
            &std::collections::HashSet::from(["bot".into()]),
            at,
            &tz,
            0,
        )
        .unwrap();
        assert_eq!(projected.today, "2026-12-28");
        assert_eq!(projected.days.first().unwrap().date, "2026-12-28");
        assert_eq!(projected.days.last().unwrap().date, "2027-01-03");
        assert!(projected.days[0].occurrences.is_empty() && projected.days[1].occurrences.is_empty());
        let first = &projected.days[2].occurrences;
        assert_eq!(first.iter().map(|r| r.schedule.as_str()).collect::<Vec<_>>(), ["capped", "later"]);
        assert!(first.iter().all(|r| r.due == cursor));
        assert!(projected.days[3..].iter().all(|d| d.occurrences.len() == 1 && d.occurrences[0].schedule == "later"));
        assert!(upcoming_week(&[], &Default::default(), at, &tz, MAX_CALENDAR_WEEKS + 1).is_err());
    }

    #[test]
    fn calendar_uses_the_schedule_timezone_short_months_and_dst_gap() {
        let zone = "Europe/London";
        let tz = TimeZone::get(zone).unwrap();
        let at = ts("2027-03-22T00:00", zone);
        let recurrence = Recurrence::Daily { times: vec!["01:30".into()] };
        let first = ts("2027-03-22T01:30", zone);
        let schedule = calendar_schedule("dst", recurrence, zone, Some(first));
        let projected = upcoming_week(&[schedule], &Default::default(), at, &tz, 0).unwrap();
        assert_eq!(projected.days[6].date, "2027-03-28");
        assert_eq!(projected.days[6].occurrences[0].due, ts("2027-03-28T02:30", zone));

        // A different schedule zone is still authoritative when projected in the viewer's computer zone.
        let recurrence = Recurrence::Monthly { days: vec![30, 31], times: vec!["06:00".into()] };
        let first = ts("2027-02-28T06:00", "Asia/Kolkata");
        let schedule = calendar_schedule("monthly", recurrence, "Asia/Kolkata", Some(first));
        let week = upcoming_week(&[schedule], &Default::default(), ts("2027-02-22T01:00", zone), &tz, 0).unwrap();
        assert_eq!(week.days[6].date, "2027-02-28");
        assert_eq!(week.days[6].occurrences.len(), 1);
        assert_eq!(week.days[6].occurrences[0].due, first);
    }

    #[test]
    fn calendar_limits_dense_days_and_excludes_past_occurrences() {
        let tz = TimeZone::UTC;
        let at = ts("2026-12-28T12:00", "UTC");
        let from = ts("2026-12-28T00:00", "UTC");
        let schedule = calendar_schedule("dense", Recurrence::Interval { minutes: 5, from }, "UTC", Some(from));
        let week = upcoming_week(&[schedule.clone()], &Default::default(), at, &tz, 0).unwrap();
        assert_eq!(week.days[0].occurrences[0].due, at);
        assert_eq!(week.days[0].occurrences.len(), MAX_CALENDAR_DAY_RUNS);
        assert!(week.days[0].truncated && week.days[1].truncated);
        assert_eq!(week.days[1].occurrences[0].due, ts("2026-12-29T00:00", "UTC"));
        let next_week = upcoming_week(&[schedule], &Default::default(), at, &tz, 1).unwrap();
        assert_eq!(next_week.days[0].date, "2027-01-04");
        assert_eq!(next_week.days[0].occurrences[0].due, ts("2027-01-04T00:00", "UTC"));
    }

    #[test]
    fn permission_sets() {
        let p = Permissions { mode: " Bypass ".into() }.normalized().unwrap();
        assert_eq!(p.mode, "bypass");
        assert_eq!(p.describe(), "Approve all");
        assert_eq!(Permissions::default().mode(), Mode::Auto);
        assert_eq!(Permissions::default().describe(), "Auto-approve");
        assert!(Permissions { mode: "allow".into() }.normalized().is_err());
        assert!(Permissions { mode: "ask".into() }.normalized().is_err(), "nobody watches a run to ask");
        // A set saved before the modes falls back to Auto.
        let old: Permissions = serde_json::from_value(json!({"mode": "none", "tools": ["bash"]})).unwrap();
        assert_eq!(old.mode(), Mode::Auto);
    }

    #[test]
    fn schedule_store_preserves_cursor_runs_extras_and_calendar_projection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("schedules.json");
        assert!(Schedules::load(&path).unwrap().schedules.is_empty());
        for blank in ["", " \n"] {
            std::fs::write(&path, blank).unwrap();
            assert!(Schedules::load(&path).unwrap().schedules.is_empty());
        }
        let zone = "Asia/Kolkata";
        let at = ts("2026-12-28T08:30", zone);
        let cursor = ts("2026-12-30T09:00", zone);
        let mut row =
            calendar_schedule("stored", Recurrence::Daily { times: vec!["09:00".into()] }, zone, Some(cursor));
        row.extra.insert("future_schedule".into(), json!({"kept": true}));
        row.runs.push(Run {
            id: "run-1".into(),
            status: "running".into(),
            runner: Some("runner-1".into()),
            due: cursor - 86400.0,
            started: cursor - 86400.0,
            ..Run::default()
        });
        // A single run omits count in the existing JSON schema; its canonical decoded count is zero.
        // A missed run with a count greater than one must persist that explicit count.
        row.runs.insert(
            0,
            Run {
                id: "missed-1".into(),
                status: "missed".into(),
                count: 3,
                due: cursor - 4.0 * 86400.0,
                ..Run::default()
            },
        );
        let runner = Runner { id: "runner-1".into(), kind: "app".into(), pid: 12, started: at, beat: at };
        let before = upcoming_week(&[row.clone()], &Default::default(), at, &TimeZone::get(zone).unwrap(), 0).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        Schedules::update(&path, |all| {
            all.schedules.push(row.clone());
            all.runners.push(runner.clone());
            all.extra.insert("future_store".into(), json!("kept"));
            Ok(())
        })
        .unwrap();
        let saved = Schedules::load(&path).unwrap();
        assert_eq!(saved.schedules, vec![row]);
        assert_eq!(saved.runners, vec![runner]);
        assert_eq!(saved.extra["future_store"], "kept");
        let after = upcoming_week(&saved.schedules, &Default::default(), at, &TimeZone::get(zone).unwrap(), 0).unwrap();
        assert_eq!(serde_json::to_value(after).unwrap(), serde_json::to_value(before).unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(!lock_path(&path).exists());
    }

    #[test]
    fn schedule_store_aborts_malformed_and_failed_updates_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("schedules.json");
        std::fs::write(&path, "{broken").unwrap();
        let mut called = false;
        assert!(Schedules::update(&path, |_| {
            called = true;
            Ok(())
        })
        .is_err());
        assert!(!called);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken");
        assert!(!lock_path(&path).exists());

        std::fs::write(&path, "{}").unwrap();
        let original = std::fs::read(&path).unwrap();
        assert!(Schedules::update::<()>(&path, |all| {
            all.extra.insert("unsaved".into(), json!(true));
            anyhow::bail!("aborted mutation")
        })
        .is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(!lock_path(&path).exists());

        let blocked = dir.path().join("blocked.json");
        std::fs::create_dir(&blocked).unwrap();
        assert!(Schedules::default().save(&blocked).is_err());
        assert!(blocked.is_dir());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn schedule_store_preserves_each_concurrent_locked_cursor_update() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("schedules.json");
        let start = 1_000_000.0;
        Schedules::update(&path, |all| {
            all.schedules.push(calendar_schedule(
                "cursor",
                Recurrence::Daily { times: vec!["09:00".into()] },
                "UTC",
                Some(start),
            ));
            Ok(())
        })
        .unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..10 {
                        Schedules::update(&path, |all| {
                            let row = &mut all.schedules[0];
                            row.next_run = Some(row.next_run.unwrap() + 86400.0);
                            Ok(())
                        })
                        .unwrap();
                    }
                });
            }
        });
        assert_eq!(Schedules::load(&path).unwrap().schedules[0].next_run, Some(start + 40.0 * 86400.0));
        assert!(!lock_path(&path).exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn store_creates_edits_and_finds() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("schedules.json");
        let draft = Draft {
            name: Some("  Morning   triage ".into()),
            instructions: Some("Sort the issues".into()),
            when: Some(Recurrence::Daily { times: vec!["09:00".into()] }),
            ..Draft::default()
        };
        let s = Schedules::update(&path, |all| all.create(draft.clone())).unwrap();
        assert_eq!(s.name, "Morning triage");
        assert!(s.next_run.unwrap() > now());
        assert!(Schedules::update(&path, |all| all.create(draft)).is_err(), "same name twice");
        let paused = Schedules::update(&path, |all| {
            all.edit("morning TRIAGE", Draft { paused: Some(true), ..Draft::default() })
        })
        .unwrap();
        assert!(paused.paused && paused.next_run.is_none());
        let back =
            Schedules::update(&path, |all| all.edit(&s.id[..10], Draft { paused: Some(false), ..Draft::default() }))
                .unwrap();
        assert!(back.next_run.is_some());
        assert!(s.timezone.is_empty(), "it follows the computer's zone");
        assert!(s.project.is_none(), "without a project it runs in the home folder");
        let missing = Draft {
            name: Some("x".into()),
            when: Some(Recurrence::Daily { times: vec!["9:00".into()] }),
            ..Draft::default()
        };
        assert!(Schedules::update(&path, |all| all.create(missing)).is_err(), "no instructions");
        Schedules::update(&path, |all| all.remove(&s.id)).unwrap();
        assert!(Schedules::load(&path).unwrap().schedules.is_empty());
        assert!(!lock_path(&path).exists());
    }

    #[test]
    fn an_end_time_stops_its_runs() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("schedules.json");
        let tz = TimeZone::get("Asia/Kolkata").unwrap();
        assert_eq!(parse_end("2026-12-20T18:00", &tz).unwrap(), ts("2026-12-20T18:00", "Asia/Kolkata"));
        assert_eq!(parse_end("2026-12-20 18:00", &tz).unwrap(), ts("2026-12-20T18:00", "Asia/Kolkata"));
        assert_eq!(parse_end("2026-12-20", &tz).unwrap(), ts("2026-12-20T23:59:59", "Asia/Kolkata"));
        assert_eq!(parse_end("2026-12-20T12:30Z", &tz).unwrap(), ts("2026-12-20T18:00", "Asia/Kolkata"));
        assert!(parse_end("next week", &tz).is_err());

        let draft = Draft {
            name: Some("Launch watch".into()),
            instructions: Some("Check the launch".into()),
            when: Some(Recurrence::Daily { times: vec!["09:00".into()] }),
            ends: Some("2001-01-01T00:00".into()),
            ..Draft::default()
        };
        assert!(Schedules::update(&path, |all| all.create(draft.clone())).is_err(), "an end that has passed");

        // Ends in three days: runs up to then, none after.
        let end = now() + 3.0 * 86400.0;
        let end_text = Timestamp::from_second(end as i64).unwrap().to_string();
        let s = Schedules::update(&path, |all| all.create(Draft { ends: Some(end_text), ..draft })).unwrap();
        assert_eq!(s.ends_at, Some(end.floor()));
        assert!(!s.ended(now()));
        assert!(s.next_run.is_some_and(|n| n <= end));
        assert_eq!(s.next_after(end), None);
        assert!(s.ended(end + 1.0));

        // A schedule with no times left before its end has ended, though the end hasn't come.
        let soon = Schedule { ends_at: Some(s.next_run.unwrap() - 1.0), ..s.clone() };
        assert!(soon.ended(now()) && soon.next_after(now()).is_none());

        // Taking the end away runs it again; an edit that leaves it alone keeps it.
        let kept = Schedules::update(&path, |all| {
            all.edit(&s.id, Draft { description: Some("x".into()), ..Draft::default() })
        })
        .unwrap();
        assert_eq!(kept.ends_at, s.ends_at);
        let open =
            Schedules::update(&path, |all| all.edit(&s.id, Draft { ends: Some(String::new()), ..Draft::default() }))
                .unwrap();
        assert_eq!(open.ends_at, None);
        assert!(open.next_run.is_some() && !open.ended(end + 1.0));
        // A file without the key reads as no end.
        let json = serde_json::to_value(&open).unwrap();
        assert!(json.get("ends_at").is_none());
    }

    #[test]
    fn orphaned_runs_are_settled() {
        let mut all = Schedules::default();
        let gone = Runner { id: "app-1-0".into(), kind: "app".into(), pid: 1, started: 0.0, beat: now() - 1000.0 };
        all.runners.push(gone);
        all.schedules.push(Schedule {
            id: "sch-1".into(),
            name: "x".into(),
            description: String::new(),
            instructions: "y".into(),
            project: None,
            space: None,
            bot: None,
            model: None,
            when: Recurrence::Daily { times: vec!["09:00".into()] },
            timezone: "UTC".into(),
            permissions: Permissions::default(),
            paused: false,
            ends_at: None,
            created: 0.0,
            updated: 0.0,
            next_run: None,
            runs: vec![Run {
                status: "running".into(),
                started: now() - 1000.0,
                runner: Some("app-1-0".into()),
                ..Run::default()
            }],
            extra: Map::new(),
        });
        assert_eq!(all.settle_orphans(), 1);
        assert_eq!(all.schedules[0].runs[0].status, "stopped");

        // A run an older version copied from a host that ran the routine by itself is settled too.
        all.schedules[0].runs.push(Run {
            status: "running".into(),
            started: now() - 1000.0,
            runner: Some("host:gpu".into()),
            ..Run::default()
        });
        assert_eq!(all.settle_orphans(), 1);
        assert!(all.schedules[0].runs[1]
            .summary
            .as_deref()
            .is_some_and(|s| s.contains("routines now run from this computer")));
    }
}
