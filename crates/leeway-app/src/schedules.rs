//! Scheduled sessions: a task that starts a new session on a schedule, with the same instructions each time.
//!
//! A schedule has a name, a description, the instructions each run starts with, where it runs (a project or a
//! folder), when it runs (a [`Recurrence`] in a time zone), and what its runs may do (a [`Permissions`] set). Each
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
//!     "timezone": "Asia/Kolkata",
//!     "permissions": {"mode": "allow", "tools": ["read_file"], "commands": ["git log", "gh issue list"]},
//!     "missed": "run_once",
//!     "paused": false,
//!     "next_run": 1765337400.0,
//!     "runs": [{"session": "20261210-090000-4d5e6f", "status": "done", "...": "..."}]
//! }]}
//! ```
//!
//! Every process that runs schedules (the desktop app, `leeway serve`, `leeway scheduler run`) reads and writes the
//! file under a lock file beside it, and claims a run by moving `next_run` on before starting it, so two of them
//! never start the same run (see [`crate::scheduler`]).

use jiff::civil::{Date, Time, Weekday};
use jiff::tz::TimeZone;
use jiff::Timestamp;
use leeway_core::hooks::{Hook, ToolEvent};
use leeway_core::util::now;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How many runs a schedule remembers (the sessions themselves stay until deleted).
pub const KEEP_RUNS: usize = 100;
/// The shortest interval between runs.
pub const MIN_INTERVAL_MINUTES: u32 = 5;
/// A run that starts this late (the computer was asleep, or nothing was running) still counts as on time.
pub const GRACE_S: f64 = 10.0 * 60.0;

/// When a schedule runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "every", rename_all = "snake_case")]
pub enum Recurrence {
    /// Every `minutes` minutes, counted from `from` (Unix seconds): the same instants whatever the time zone does.
    Interval { minutes: u32, from: f64 },
    /// Every day at each of `times` (`HH:MM`, local time in the schedule's time zone).
    Daily { times: Vec<String> },
    /// On each of `days` (`mon` .. `sun`) at each of `times`.
    Weekly { days: Vec<String>, times: Vec<String> },
    /// On `day` of each month (1-31; a month with fewer days runs on its last day) at each of `times`.
    Monthly { day: u8, times: Vec<String> },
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
    let (h, m) = t.split_once(':').ok_or_else(|| anyhow::anyhow!("{t:?} is not a time; write it as HH:MM, like 09:30"))?;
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
                Recurrence::Interval { minutes, from: if from > 0.0 { from.floor() } else { (now() / 60.0).ceil() * 60.0 } }
            }
            Recurrence::Daily { times } => Recurrence::Daily { times: fmt(times_of(&times)?) },
            Recurrence::Weekly { days, times } => {
                if days.is_empty() {
                    anyhow::bail!("pick at least one day of the week");
                }
                for d in &days {
                    weekday(d).ok_or_else(|| anyhow::anyhow!("{d:?} is not a day of the week (mon, tue, wed, thu, fri, sat, sun)"))?;
                }
                let days = DAYS.iter().filter(|(_, w, _)| days.iter().any(|d| weekday(d) == Some(*w))).map(|(s, _, _)| s.to_string()).collect();
                Recurrence::Weekly { days, times: fmt(times_of(&times)?) }
            }
            Recurrence::Monthly { day, times } => {
                if !(1..=31).contains(&day) {
                    anyhow::bail!("the day of the month is 1 to 31");
                }
                Recurrence::Monthly { day, times: fmt(times_of(&times)?) }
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
            Recurrence::Interval { .. } | Recurrence::Daily { .. } => true,
            Recurrence::Weekly { days, .. } => days.iter().any(|d| weekday(d) == Some(date.weekday())),
            Recurrence::Monthly { day, .. } => date.day() == (*day as i8).min(date.days_in_month()),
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
            Recurrence::Monthly { day, times } => {
                let nth = match day {
                    1 | 21 | 31 => "st",
                    2 | 22 => "nd",
                    3 | 23 => "rd",
                    _ => "th",
                };
                let last = if *day >= 29 { " (or the month's last day)" } else { "" };
                format!("monthly on the {day}{nth}{last} at {}", list(times))
            }
        }
    }
}

/// What a scheduled run may do. Nobody is there to answer a question, so there is no "ask" mode: a tool call the
/// set does not allow is declined, and the model is told why.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Permissions {
    /// `auto`: every tool call runs, as with "Run without asking" in the message box. `allow`: only the `tools`
    /// and `commands` listed. `none`: no tool calls; the run can only reply.
    pub mode: String,
    /// With `allow`: tools that may run, by name (`bash`, an MCP tool, a plugin's tool...).
    pub tools: Vec<String>,
    /// With `allow`, when `bash` is not in `tools`: bash commands that may run, by how they start (`git status`,
    /// `cargo test`). Only a single plain command matches: one with `;`, `&&`, `|`, `>`, `$(` or a backtick never
    /// does.
    pub commands: Vec<String>,
    /// Stop the run when it has cost this much (USD).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_cost_usd: Option<f64>,
    /// Stop the run after this many model calls.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<u64>,
}

impl Default for Permissions {
    fn default() -> Permissions {
        Permissions { mode: "auto".into(), tools: vec![], commands: vec![], max_cost_usd: None, max_turns: None }
    }
}

/// Characters that make a bash command more than one plain command.
const SHELL_JOINS: [&str; 9] = [";", "&", "|", ">", "<", "`", "$(", "\n", "\r"];

impl Permissions {
    pub fn normalized(mut self) -> anyhow::Result<Permissions> {
        self.mode = self.mode.trim().to_ascii_lowercase();
        if !["auto", "allow", "none"].contains(&self.mode.as_str()) {
            anyhow::bail!("unknown permission mode {:?}; use auto, allow or none", self.mode);
        }
        let tidy = |v: Vec<String>| {
            let mut out: Vec<String> = v.into_iter().map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|s| !s.is_empty()).collect();
            out.dedup();
            out
        };
        self.tools = tidy(std::mem::take(&mut self.tools));
        self.commands = tidy(std::mem::take(&mut self.commands));
        if let Some(c) = self.max_cost_usd {
            if !(c > 0.0) {
                anyhow::bail!("the cost limit must be more than $0");
            }
        }
        if self.max_turns == Some(0) {
            anyhow::bail!("the model-call limit must be at least 1");
        }
        Ok(self)
    }

    /// Why a call to `tool` with `args` may not run, or None when it may.
    pub fn refuse(&self, tool: &str, args: &Value) -> Option<String> {
        match self.mode.as_str() {
            "auto" => None,
            "none" => Some(format!(
                "This scheduled run's permission set allows no tool calls, so {tool} was not run. Answer from what you know."
            )),
            _ => {
                if self.tools.iter().any(|t| t == tool) {
                    return None;
                }
                if tool == "bash" {
                    let cmd = args.get("command").and_then(Value::as_str).unwrap_or("").trim();
                    let plain = !SHELL_JOINS.iter().any(|j| cmd.contains(j));
                    let cmd_words = cmd.split_whitespace().collect::<Vec<_>>().join(" ");
                    let allowed = plain
                        && self.commands.iter().any(|p| cmd_words == *p || cmd_words.starts_with(&format!("{p} ")));
                    if allowed {
                        return None;
                    }
                    let list = if self.commands.is_empty() { "none".to_string() } else { self.commands.join(", ") };
                    return Some(format!(
                        "This scheduled run's permission set does not allow that command, so it was not run. Allowed \
                         commands (each on its own, with no ; && | > or $(...)): {list}."
                    ));
                }
                let list = if self.tools.is_empty() { "none".to_string() } else { self.tools.join(", ") };
                Some(format!(
                    "This scheduled run's permission set does not allow the {tool} tool, so it was not run. Allowed tools: {list}{}.",
                    if self.commands.is_empty() { String::new() } else { format!("; bash commands starting with: {}", self.commands.join(", ")) }
                ))
            }
        }
    }

    /// In words, for lists.
    pub fn describe(&self) -> String {
        let mut s = match self.mode.as_str() {
            "auto" => "every tool call runs".to_string(),
            "none" => "no tool calls".to_string(),
            _ => {
                let mut bits = vec![];
                if !self.tools.is_empty() {
                    bits.push(self.tools.join(", "));
                }
                if !self.commands.is_empty() {
                    bits.push(format!("commands: {}", self.commands.join(", ")));
                }
                if bits.is_empty() {
                    "allow list (empty: nothing runs)".into()
                } else {
                    format!("only {}", bits.join("; "))
                }
            }
        };
        if let Some(c) = self.max_cost_usd {
            s.push_str(&format!(", stops at ${c:.2}"));
        }
        if let Some(t) = self.max_turns {
            s.push_str(&format!(", at most {t} model calls"));
        }
        s
    }
}

/// The hook that holds a scheduled run to its permission set.
pub struct PermissionHook {
    pub permissions: Permissions,
}

impl Hook for PermissionHook {
    fn name(&self) -> String {
        "Leeway scheduler (permission set)".into()
    }

    fn handles(&self, event: &str) -> bool {
        event == "pre_tool" && self.permissions.mode != "auto"
    }

    fn pre_tool(&self, ev: &ToolEvent<'_>) -> Option<String> {
        self.permissions.refuse(ev.tool, ev.args)
    }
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
    /// `running`, `done`, `failed`, `stopped` (asked to stop, or the program running it ended), `missed` (skipped
    /// while nothing was running schedules) or `skipped` (the previous run was still going).
    pub status: String,
    /// `schedule`, `manual` (Run now) or `catch_up` (one run for times missed while nothing was running).
    pub trigger: String,
    /// The run's last reply or why it ended, shortened.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
    /// How many due times this run stands for (a catch-up run, or a missed entry).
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
    /// The project its runs belong to and start in (its working folder, source folders and workbenches).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// The folder its runs start in, when it has no project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workdir: Option<PathBuf>,
    /// `provider/model` for its runs; unset uses the model new sessions use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub when: Recurrence,
    /// The IANA time zone its times are in, like `Asia/Kolkata`.
    pub timezone: String,
    #[serde(default)]
    pub permissions: Permissions,
    /// What happens to runs due while nothing was running schedules: `run_once` (one run as soon as it can) or
    /// `skip`.
    #[serde(default = "run_once")]
    pub missed: String,
    #[serde(default)]
    pub paused: bool,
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

fn run_once() -> String {
    "run_once".into()
}

impl Schedule {
    pub fn tz(&self) -> TimeZone {
        TimeZone::get(&self.timezone).unwrap_or_else(|_| TimeZone::system())
    }

    /// The run after `after`, unless paused.
    pub fn next_after(&self, after: f64) -> Option<f64> {
        if self.paused {
            return None;
        }
        self.when.next_after(&self.tz(), after)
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
    /// A project id; an empty string takes the schedule out of its project.
    pub project: Option<String>,
    pub workdir: Option<String>,
    /// `provider/model`; an empty string goes back to the model new sessions use.
    pub model: Option<String>,
    pub when: Option<Recurrence>,
    pub timezone: Option<String>,
    pub permissions: Option<Permissions>,
    pub missed: Option<String>,
    pub paused: Option<bool>,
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
struct Lock(PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Take the lock beside `path`: create it, waiting while another program holds it. A lock older than 30 seconds
/// was left by a program that ended mid-write, and is taken over.
fn lock(path: &Path) -> anyhow::Result<Lock> {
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
        match std::fs::read_to_string(path) {
            Ok(s) if s.trim().is_empty() => Ok(Schedules::default()),
            Ok(s) => serde_json::from_str(&s).map_err(|e| anyhow::anyhow!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Schedules::default()),
            Err(e) => Err(anyhow::anyhow!("{}: {e}", path.display())),
        }
    }

    fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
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

    /// Add a schedule. Name, instructions and when are required; it starts in `workdir` or a project.
    pub fn create(&mut self, d: Draft) -> anyhow::Result<Schedule> {
        let at = now();
        let mut s = Schedule {
            id: new_id(),
            name: String::new(),
            description: String::new(),
            instructions: String::new(),
            project: None,
            workdir: None,
            model: None,
            when: d.when.clone().ok_or_else(|| anyhow::anyhow!("say when it runs"))?,
            timezone: system_timezone(),
            permissions: Permissions::default(),
            missed: run_once(),
            paused: false,
            created: at,
            updated: at,
            next_run: None,
            runs: vec![],
            extra: Map::new(),
        };
        apply(&mut s, d)?;
        if s.name.is_empty() {
            anyhow::bail!("give the schedule a name");
        }
        if self.schedules.iter().any(|o| o.name.eq_ignore_ascii_case(&s.name)) {
            anyhow::bail!("there is already a schedule named {:?}", s.name);
        }
        s.next_run = s.next_after(at);
        self.schedules.push(s.clone());
        Ok(s)
    }

    /// Change a schedule. A change to when it runs (or un-pausing it) works out its next run again.
    pub fn edit(&mut self, key: &str, d: Draft) -> anyhow::Result<Schedule> {
        let id = self.find(key)?.id.clone();
        if let Some(n) = &d.name {
            if self.schedules.iter().any(|o| o.id != id && o.name.eq_ignore_ascii_case(n.trim())) {
                anyhow::bail!("there is already a schedule named {:?}", n.trim());
            }
        }
        let s = self.schedules.iter_mut().find(|s| s.id == id).expect("found");
        let before = (s.when.clone(), s.timezone.clone(), s.paused);
        apply(s, d)?;
        s.updated = now();
        if (s.when.clone(), s.timezone.clone(), s.paused) != before || s.next_run.is_none() {
            s.next_run = s.next_after(now());
        }
        Ok(s.clone())
    }

    pub fn remove(&mut self, key: &str) -> anyhow::Result<Schedule> {
        let id = self.find(key)?.id.clone();
        let at = self.schedules.iter().position(|s| s.id == id).expect("found");
        Ok(self.schedules.remove(at))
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
                if r.status == "running" && !r.runner.as_ref().is_some_and(|id| live.contains(id)) && at - r.started > RUNNER_STALE_S {
                    r.status = "stopped".into();
                    r.finished = Some(at);
                    r.summary = Some("The program running it ended before the run finished.".into());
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
    if let Some(p) = d.project {
        let p = p.trim();
        if p.is_empty() {
            s.project = None;
        } else {
            let store = leeway_core::project::Projects::load(&leeway_core::project::default_path())?;
            let found = store.find(p)?;
            if found.workdir.local_path().is_none() {
                anyhow::bail!("{}'s working folder is on another computer; scheduled sessions run on this one", found.name);
            }
            s.project = Some(found.id.clone());
            s.workdir = None;
        }
    }
    if let Some(w) = d.workdir {
        let w = w.trim();
        if w.is_empty() {
            s.workdir = None;
        } else {
            let p = PathBuf::from(w);
            if !p.is_absolute() {
                anyhow::bail!("the folder must be a full path, like /home/me/project");
            }
            if !p.is_dir() {
                anyhow::bail!("{} is not a folder on this computer", p.display());
            }
            s.workdir = Some(p);
            s.project = None;
        }
    }
    if s.project.is_none() && s.workdir.is_none() {
        anyhow::bail!("choose a project or a folder for its runs to work in");
    }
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
    if let Some(tz) = d.timezone {
        let tz = tz.trim();
        let tz = if tz.is_empty() { system_timezone() } else { tz.to_string() };
        TimeZone::get(&tz).map_err(|_| anyhow::anyhow!("{tz:?} is not a time zone; use a name like Europe/London or Asia/Kolkata"))?;
        s.timezone = tz;
    }
    if let Some(p) = d.permissions {
        s.permissions = p.normalized()?;
    }
    if let Some(m) = d.missed {
        let m = m.trim().to_ascii_lowercase().replace('-', "_");
        if m != "run_once" && m != "skip" {
            anyhow::bail!("missed runs are run_once or skip");
        }
        s.missed = m;
    }
    if let Some(p) = d.paused {
        s.paused = p;
    }
    Ok(())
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
        assert_eq!(daily.next_after(&tz, ts("2026-12-10T09:00", "Asia/Kolkata")), Some(ts("2026-12-10T17:00", "Asia/Kolkata")));
        assert_eq!(daily.next_after(&tz, ts("2026-12-10T18:00", "Asia/Kolkata")), Some(ts("2026-12-11T09:00", "Asia/Kolkata")));

        // 2026-12-10 is a Thursday.
        let weekly = Recurrence::Weekly { days: vec!["fri".into(), "Monday".into()], times: vec!["9:30".into()] }.normalized().unwrap();
        assert_eq!(weekly, Recurrence::Weekly { days: vec!["mon".into(), "fri".into()], times: vec!["09:30".into()] });
        assert_eq!(weekly.next_after(&tz, at), Some(ts("2026-12-11T09:30", "Asia/Kolkata")));
        assert_eq!(weekly.next_after(&tz, ts("2026-12-11T10:00", "Asia/Kolkata")), Some(ts("2026-12-14T09:30", "Asia/Kolkata")));
        assert_eq!(weekly.describe(), "every Mon and Fri at 09:30");

        let monthly = Recurrence::Monthly { day: 31, times: vec!["06:00".into()] };
        assert_eq!(monthly.next_after(&tz, at), Some(ts("2026-12-31T06:00", "Asia/Kolkata")));
        // February has no 31st: its last day.
        assert_eq!(monthly.next_after(&tz, ts("2027-01-31T07:00", "Asia/Kolkata")), Some(ts("2027-02-28T06:00", "Asia/Kolkata")));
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

    #[test]
    fn permission_sets() {
        let p = Permissions { mode: "allow".into(), tools: vec!["read".into()], commands: vec!["git  status".into(), "ls".into()], ..Default::default() }
            .normalized()
            .unwrap();
        assert_eq!(p.commands, vec!["git status", "ls"]);
        assert!(p.refuse("read", &json!({})).is_none());
        assert!(p.refuse("write", &json!({})).is_some());
        assert!(p.refuse("bash", &json!({"command": "git status --short"})).is_none());
        assert!(p.refuse("bash", &json!({"command": "ls"})).is_none());
        assert!(p.refuse("bash", &json!({"command": "lsof"})).is_some());
        assert!(p.refuse("bash", &json!({"command": "git status; rm -rf ~"})).is_some());
        assert!(p.refuse("bash", &json!({"command": "ls $(rm x)"})).is_some());
        assert!(p.refuse("bash", &json!({"command": "ls > out"})).is_some());
        let none = Permissions { mode: "none".into(), ..Default::default() };
        assert!(none.refuse("bash", &json!({"command": "ls"})).is_some());
        assert!(Permissions::default().refuse("bash", &json!({"command": "rm -rf x"})).is_none());
        assert!(Permissions { mode: "ask".into(), ..Default::default() }.normalized().is_err());
    }

    #[test]
    fn store_creates_edits_and_finds() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("schedules.json");
        let work = t.path().join("w");
        std::fs::create_dir(&work).unwrap();
        let draft = Draft {
            name: Some("  Morning   triage ".into()),
            instructions: Some("Sort the issues".into()),
            workdir: Some(work.display().to_string()),
            when: Some(Recurrence::Daily { times: vec!["09:00".into()] }),
            timezone: Some("Asia/Kolkata".into()),
            ..Draft::default()
        };
        let s = Schedules::update(&path, |all| all.create(draft.clone())).unwrap();
        assert_eq!(s.name, "Morning triage");
        assert!(s.next_run.unwrap() > now());
        assert!(Schedules::update(&path, |all| all.create(draft)).is_err(), "same name twice");
        let paused = Schedules::update(&path, |all| all.edit("morning TRIAGE", Draft { paused: Some(true), ..Draft::default() })).unwrap();
        assert!(paused.paused && paused.next_run.is_none());
        let back = Schedules::update(&path, |all| all.edit(&s.id[..10], Draft { paused: Some(false), ..Draft::default() })).unwrap();
        assert!(back.next_run.is_some());
        assert!(Schedules::update(&path, |all| all.edit(&s.id, Draft { timezone: Some("Mars/Olympus".into()), ..Draft::default() })).is_err());
        let missing = Draft { name: Some("x".into()), instructions: Some("y".into()), when: Some(Recurrence::Daily { times: vec!["9:00".into()] }), ..Draft::default() };
        assert!(Schedules::update(&path, |all| all.create(missing)).is_err(), "no folder or project");
        Schedules::update(&path, |all| all.remove(&s.id)).unwrap();
        assert!(Schedules::load(&path).unwrap().schedules.is_empty());
        assert!(!lock_path(&path).exists());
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
            workdir: Some("/".into()),
            model: None,
            when: Recurrence::Daily { times: vec!["09:00".into()] },
            timezone: "UTC".into(),
            permissions: Permissions::default(),
            missed: run_once(),
            paused: false,
            created: 0.0,
            updated: 0.0,
            next_run: None,
            runs: vec![Run { status: "running".into(), started: now() - 1000.0, runner: Some("app-1-0".into()), ..Run::default() }],
            extra: Map::new(),
        });
        assert_eq!(all.settle_orphans(), 1);
        assert_eq!(all.schedules[0].runs[0].status, "stopped");
    }
}
