//! `leeway schedule`: recurring sessions (made here or on the app's Scheduled page), and `leeway scheduler`: the
//! program that starts them while the app is closed.

use clap::{Args, Subcommand};
use leeway_app::scheduler::{self, Scheduler};
use leeway_app::schedules::{self, local_label, Draft, Permissions, Recurrence, Schedule, Schedules};
use leeway_app::BaseRegistry;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Subcommand, Debug)]
pub enum ScheduleCmd {
    /// The schedules, with when each runs next (the default).
    List,
    /// One schedule in full, with its latest runs.
    Show { schedule: String },
    /// Make a schedule. It runs in --project, or in your home folder.
    Add {
        #[command(flatten)]
        fields: Fields,
    },
    /// Change a schedule: only the options given change.
    Edit {
        schedule: String,
        /// A new name.
        #[arg(long)]
        rename: Option<String>,
        #[command(flatten)]
        fields: Fields,
    },
    /// Delete a schedule. The sessions its runs made stay.
    Remove { schedule: String },
    /// Stop a schedule from running until it is resumed.
    Pause { schedule: String },
    /// Let a paused schedule run again (from its next time; times missed while paused don't run).
    Resume { schedule: String },
    /// Run a schedule now, in this terminal, and wait for it to end.
    Run { schedule: String },
    /// Stop the run of a schedule under way.
    Stop { schedule: String },
    /// A schedule's latest runs.
    Runs {
        schedule: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
}

/// A schedule's settings, as options.
#[derive(Args, Debug, Default)]
pub struct Fields {
    /// Its name (`add` needs one).
    #[arg(long)]
    pub name: Option<String>,
    /// A line on what it is for.
    #[arg(long)]
    pub description: Option<String>,
    /// The message each run starts with.
    #[arg(long, conflicts_with = "instructions_file")]
    pub instructions: Option<String>,
    /// Read the instructions from a file.
    #[arg(long, value_name = "FILE")]
    pub instructions_file: Option<PathBuf>,
    /// The project its runs belong to and start in (name or id). An empty value takes it out of its project.
    #[arg(long)]
    pub project: Option<String>,
    /// The Space to run in (empty removes the owner).
    #[arg(long)]
    pub space: Option<String>,
    /// Make it a routine of this bot (name or id): it runs as a thread of the bot's chat. Only with `add`.
    #[arg(long)]
    pub bot: Option<String>,
    /// PROVIDER/MODEL for its runs (default: the model new sessions use). An empty value goes back to that.
    #[arg(long)]
    pub model: Option<String>,
    /// How often: hour (with --at :MM, the minute past each hour), day, weekdays, weekends, days like mon,thu,
    /// month:DAYS (days of the month, like month:1,15), or an interval like 30m or 2h.
    #[arg(long)]
    pub every: Option<String>,
    /// The times of day, HH:MM on this computer's clock, comma-separated (for day, weekdays, days and month); for
    /// hour, the minute past the hour, like :15.
    #[arg(long, value_delimiter = ',')]
    pub at: Vec<String>,
    /// Its runs' permissions: auto (Auto-approve: a destructive tool call waits for you to allow or decline it
    /// in the app, the rest run; the default) or bypass (every tool call runs).
    #[arg(long, value_name = "MODE")]
    pub permissions: Option<String>,
    /// When it stops running: YYYY-MM-DDTHH:MM on this computer's clock (a date alone is the end of that day). An
    /// empty value takes the end away.
    #[arg(long, value_name = "TIME")]
    pub ends: Option<String>,
}

#[derive(Subcommand, Debug)]
pub enum SchedulerCmd {
    /// What runs schedules now, and whether the login service is installed (the default).
    Status,
    /// Run schedules in this terminal until it is stopped (what the login service runs).
    Run,
    /// Start `leeway scheduler run` at login, so schedules run while the app is closed: a systemd user service on
    /// Linux, a launch agent on macOS, a logon task on Windows.
    Install,
    /// Remove the login service.
    Uninstall,
}

/// Parse `--every` and `--at` as a recurrence.
pub fn parse_when(every: &str, at: &[String]) -> anyhow::Result<Recurrence> {
    let e = every.trim().to_ascii_lowercase();
    let times: Vec<String> = at.iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
    let need_times = |what: &str| -> anyhow::Result<Vec<String>> {
        if times.is_empty() {
            anyhow::bail!("--every {what} needs --at, like --at 09:00");
        }
        Ok(times.clone())
    };
    let interval = |n: &str, unit: u32| -> anyhow::Result<Recurrence> {
        let n: u32 =
            n.trim().parse().map_err(|_| anyhow::anyhow!("{every:?} is not an interval; write it like 30m or 2h"))?;
        if !times.is_empty() {
            anyhow::bail!("an interval runs from now on; leave out --at");
        }
        Ok(Recurrence::Interval { minutes: n * unit, from: 0.0 })
    };
    let r = if e == "hour" || e == "hourly" {
        let minute = match times.as_slice() {
            [] => 0,
            [one] => {
                let m = one.trim_start_matches(':');
                m.parse::<u8>()
                    .map_err(|_| anyhow::anyhow!("--every hour takes the minute past the hour, like --at :15"))?
            }
            _ => anyhow::bail!("--every hour takes one minute past the hour, like --at :15"),
        };
        Recurrence::Hourly { minute }
    } else if let Some(n) = e.strip_suffix('m').filter(|n| n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty()) {
        interval(n, 1)?
    } else if let Some(n) = e.strip_suffix('h').filter(|n| n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty()) {
        interval(n, 60)?
    } else if e == "day" || e == "daily" || e == "days" {
        Recurrence::Daily { times: need_times("day")? }
    } else if e == "weekday" || e == "weekdays" {
        Recurrence::Weekly {
            days: ["mon", "tue", "wed", "thu", "fri"].map(String::from).to_vec(),
            times: need_times(&e)?,
        }
    } else if e == "weekend" || e == "weekends" {
        Recurrence::Weekly { days: vec!["sat".into(), "sun".into()], times: need_times(&e)? }
    } else if let Some(d) = e.strip_prefix("month:") {
        let days = d
            .split(',')
            .map(|n| {
                n.trim()
                    .parse::<u8>()
                    .map_err(|_| anyhow::anyhow!("month:{d} needs days of the month, 1 to 31, like month:1,15"))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        Recurrence::Monthly { days, times: need_times("month")? }
    } else {
        let days: Vec<String> = e.split(',').map(|d| d.trim().to_string()).filter(|d| !d.is_empty()).collect();
        Recurrence::Weekly { days, times: need_times(&e)? }
    };
    r.normalized()
}

impl Fields {
    /// The draft these options make (`old` is the schedule being edited).
    fn draft(&self, old: Option<&Schedule>) -> anyhow::Result<Draft> {
        let instructions = match (&self.instructions, &self.instructions_file) {
            (Some(t), _) => Some(t.clone()),
            (None, Some(f)) => {
                Some(std::fs::read_to_string(f).map_err(|e| anyhow::anyhow!("could not read {}: {e}", f.display()))?)
            }
            (None, None) => None,
        };
        let when = match &self.every {
            Some(e) => Some(parse_when(e, &self.at)?),
            None if !self.at.is_empty() => {
                // New times for the days it already runs on.
                let Some(old) = old else { anyhow::bail!("--at needs --every") };
                Some(match &old.when {
                    Recurrence::Daily { .. } => Recurrence::Daily { times: self.at.clone() },
                    Recurrence::Weekly { days, .. } => {
                        Recurrence::Weekly { days: days.clone(), times: self.at.clone() }
                    }
                    Recurrence::Monthly { days, .. } => {
                        Recurrence::Monthly { days: days.clone(), times: self.at.clone() }
                    }
                    Recurrence::Hourly { .. } => parse_when("hour", &self.at)?,
                    Recurrence::Interval { .. } => anyhow::bail!("it runs at an interval; give --every to change that"),
                })
            }
            None => None,
        };
        let permissions = self.permissions.as_ref().map(|m| Permissions { mode: m.clone() });
        let project = match self.project.as_deref() {
            Some("") => Some(String::new()),
            Some(p) => {
                Some(leeway_core::project::Projects::load(&leeway_core::project::default_path())?.find(p)?.id.clone())
            }
            None => None,
        };
        Ok(Draft {
            name: self.name.clone(),
            description: self.description.clone(),
            instructions,
            project,
            space: self.space.clone(),
            bot: self.bot.clone(),
            model: self.model.clone(),
            when,
            permissions,
            paused: None,
            ends: self.ends.clone(),
        })
    }
}

/// When it runs next, or why it won't.
fn next_label(s: &Schedule) -> String {
    if s.ended(leeway_core::util::now()) {
        "ended".into()
    } else if s.paused {
        "paused".into()
    } else {
        s.next_run.map(|n| local_label(n, &s.tz())).unwrap_or_else(|| "never".into())
    }
}

fn last_status(s: &Schedule) -> String {
    match s.runs.last() {
        None => "no runs yet".into(),
        Some(r) => format!("last {} {}", r.status, local_label(r.started, &s.tz())),
    }
}

fn print_schedule(s: &Schedule, runs: usize) {
    println!("{}  ({})", s.name, s.id);
    if !s.description.is_empty() {
        println!("  {}", s.description);
    }
    let place = if let Some(id) = &s.space {
        format!("Space {id}")
    } else {
        match (&s.bot, &s.project) {
            (Some(b), _) => format!("bot {b}, as a routine"),
            (None, Some(p)) => format!("project {p}"),
            (None, None) => "your home folder".into(),
        }
    };
    println!("  Runs:        {}", s.when.describe());
    if let Some(e) = s.ends_at {
        println!("  Ends:        {}", local_label(e, &s.tz()));
    }
    println!("  Next:        {}", next_label(s));
    println!("  In:          {place}");
    println!("  Model:       {}", s.model.as_deref().unwrap_or("the one new sessions use"));
    println!("  Permissions: {}", s.permissions.describe());
    println!("  Instructions:");
    for l in s.instructions.lines() {
        println!("    {l}");
    }
    if runs > 0 {
        print_runs(s, runs);
    }
}

fn print_runs(s: &Schedule, limit: usize) {
    if s.runs.is_empty() {
        println!("  No runs yet.");
        return;
    }
    println!("  Runs, newest first:");
    for r in s.runs.iter().rev().take(limit) {
        let how = match r.trigger.as_str() {
            "manual" => " (run now)",
            _ => "",
        };
        let cost = r.cost.map(|c| format!(" ${c:.2}")).unwrap_or_default();
        let session = r.session.as_deref().map(|id| format!("  session {id}")).unwrap_or_default();
        println!("    {}  {}{how}{cost}{session}", local_label(r.started, &s.tz()), r.status);
        if let Some(w) = &r.waiting {
            println!("      Waiting for you to allow or decline {} ({}) in the app.", w.tool, w.what);
        }
        if let Some(sum) = &r.summary {
            let line = sum.lines().next().unwrap_or("");
            println!("      {line}");
        }
    }
}

pub fn run(cmd: &ScheduleCmd, registry: impl FnOnce() -> BaseRegistry) -> anyhow::Result<i32> {
    let path = schedules::default_path();
    match cmd {
        ScheduleCmd::List => {
            let all = Schedules::load(&path)?;
            if all.schedules.is_empty() {
                println!("No schedules yet. Make one with `leeway schedule add`, or on the app's Scheduled page.");
            }
            for s in &all.schedules {
                let next = match next_label(s) {
                    l if s.next_run.is_some() && !s.paused && l != "ended" => format!("next {l}"),
                    l if l == "never" => String::new(),
                    l => l,
                };
                println!("{:<24} {:<32} {:<26} {}", s.name, s.when.describe(), next, last_status(s));
            }
            if !all.schedules.is_empty() && all.live_runners().is_empty() {
                println!(
                    "\nNothing is running schedules now: open the app, `leeway serve`, or `leeway scheduler install`."
                );
            }
        }
        ScheduleCmd::Show { schedule } => print_schedule(Schedules::load(&path)?.find(schedule)?, 10),
        ScheduleCmd::Runs { schedule, limit } => {
            let all = Schedules::load(&path)?;
            let s = all.find(schedule)?;
            println!("{}", s.name);
            print_runs(s, *limit);
        }
        ScheduleCmd::Add { fields } => {
            let d = fields.draft(None)?;
            let s = Schedules::update(&path, |all| all.create(d))?;
            let until = s.ends_at.map(|e| format!(", until {}", local_label(e, &s.tz()))).unwrap_or_default();
            println!("Made {}: it runs {}{until}.", s.name, s.when.describe());
            if let Some(n) = s.next_run {
                println!("Its first run is {}.", local_label(n, &s.tz()));
            }
            if Schedules::load(&path)?.live_runners().is_empty() {
                println!("Schedules run while the app or `leeway serve` is open; `leeway scheduler install` runs them at other times too.");
            }
        }
        ScheduleCmd::Edit { schedule, rename, fields } => {
            let old = Schedules::load(&path)?.find(schedule)?.clone();
            let mut d = fields.draft(Some(&old))?;
            if rename.is_some() {
                d.name = rename.clone();
            }
            let s = Schedules::update(&path, |all| all.edit(&old.id, d))?;
            println!("Changed {}: it runs {}.", s.name, s.when.describe());
        }
        ScheduleCmd::Remove { schedule } => {
            let s = Schedules::update(&path, |all| all.remove(schedule))?;
            println!("Deleted {}. The sessions its runs made are still in your session list.", s.name);
        }
        ScheduleCmd::Pause { schedule } | ScheduleCmd::Resume { schedule } => {
            let pause = matches!(cmd, ScheduleCmd::Pause { .. });
            let s =
                Schedules::update(&path, |all| all.edit(schedule, Draft { paused: Some(pause), ..Draft::default() }))?;
            match (pause, s.next_run) {
                (true, _) => println!("Paused {}.", s.name),
                (false, Some(n)) => println!("Resumed {}: its next run is {}.", s.name, local_label(n, &s.tz())),
                (false, None) => println!("Resumed {}.", s.name),
            }
        }
        ScheduleCmd::Stop { schedule } => {
            let all = Schedules::load(&path)?;
            let s = all.find(schedule)?;
            let r = s.running().ok_or_else(|| anyhow::anyhow!("{} has no run under way", s.name))?;
            scheduler::stop(&path, &s.id, &r.id)?;
            println!("Asked {}'s run to stop.", s.name);
        }
        ScheduleCmd::Run { schedule } => {
            let sch = Scheduler::new(registry(), Arc::new(|_| {}), "cli");
            let name = Schedules::load(&path)?.find(schedule)?.name.clone();
            println!("Running {name} now…");
            let (s, r) = sch.run_and_wait(schedule)?;
            println!("{}: {}", s.name, r.status);
            if let Some(sum) = &r.summary {
                println!("{sum}");
            }
            if let Some(id) = &r.session {
                println!("Session {id} (open it in the app, or `leeway --resume {id}`).");
            }
            return Ok(if r.status == "done" { 0 } else { 1 });
        }
    }
    Ok(0)
}

const SERVICE: &str = "leeway-scheduler";

fn service_file() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        home.map(|h| h.join("Library/LaunchAgents/dev.leeway.scheduler.plist"))
    } else if cfg!(windows) {
        None
    } else {
        let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| home.map(|h| h.join(".config")));
        base.map(|b| b.join("systemd/user").join(format!("{SERVICE}.service")))
    }
}

/// The systemd user unit that runs `exe scheduler run`.
pub fn systemd_unit(exe: &Path) -> String {
    format!(
        "[Unit]\nDescription=Leeway scheduled sessions\nAfter=network-online.target\n\n[Service]\nExecStart=\"{}\" scheduler run\nRestart=on-failure\nRestartSec=30\n\n[Install]\nWantedBy=default.target\n",
        exe.display()
    )
}

/// The launch agent that runs `exe scheduler run` at login.
pub fn launch_agent(exe: &Path, log: &Path) -> String {
    let esc = |p: &Path| p.display().to_string().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>dev.leeway.scheduler</string>
  <key>ProgramArguments</key>
  <array><string>{}</string><string>scheduler</string><string>run</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardOutPath</key><string>{}</string>
  <key>StandardErrorPath</key><string>{}</string>
</dict>
</plist>
"#,
        esc(exe),
        esc(log),
        esc(log)
    )
}

fn sh(program: &str, args: &[&str]) -> anyhow::Result<()> {
    let out = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| anyhow::anyhow!("could not run {program}: {e}"))?;
    if !out.status.success() {
        anyhow::bail!("{program} {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// While no window (the desktop app or a `leeway serve` page) is asking for them, show the bots' notifications that
/// are due as system notifications, from a thread of their own. The window shows them when there is one.
fn show_notifications_without_window() {
    use leeway_app::notifications::{default_path, Store};
    // On a Mac they show as the desktop app's when it's installed, so they're allowed and listed with its own.
    #[cfg(target_os = "macos")]
    let _ = notify_rust::set_application("dev.leeway.desktop");
    let _ = std::thread::Builder::new().name("leeway-notifications".into()).spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_secs(5));
        let path = default_path();
        if !path.exists() {
            continue;
        }
        let now = leeway_core::util::now();
        let due = match Store::update(&path, |s| {
            let prefs =
                leeway_app::settings::DesktopSettings::load(&leeway_core::config::home()).notifications.normalized();
            Ok(s.take_due_without_window(&prefs, now))
        }) {
            Ok(due) => due,
            Err(e) => {
                tracing::warn!(target: "scheduler", "notifications: {e:#}");
                continue;
            }
        };
        for n in due {
            if let Err(e) = notify_rust::Notification::new().appname("Leeway").summary(&n.title).body(&n.body).show() {
                tracing::warn!(target: "scheduler", "showing a notification: {e}");
            }
        }
    });
}

pub fn scheduler_cmd(cmd: &SchedulerCmd, registry: impl FnOnce() -> BaseRegistry) -> anyhow::Result<i32> {
    match cmd {
        SchedulerCmd::Run => {
            show_notifications_without_window();
            let sch = Scheduler::new(registry(), Arc::new(|_| {}), "daemon");
            println!("Running schedules ({}). Ctrl-C stops it.", schedules::default_path().display());
            sch.run_forever()
        }
        SchedulerCmd::Status => {
            let all = Schedules::load(&schedules::default_path())?;
            let live = all.live_runners();
            if live.is_empty() {
                println!("Nothing is running schedules now.");
            }
            for r in live {
                let what = match r.kind.as_str() {
                    "app" => "the desktop app",
                    "serve" => "leeway serve",
                    "daemon" => "leeway scheduler run",
                    _ => "leeway schedule run",
                };
                println!("Running schedules: {what} (process {})", r.pid);
            }
            let installed = if cfg!(windows) {
                std::process::Command::new("schtasks")
                    .args(["/Query", "/TN", "Leeway scheduler"])
                    .output()
                    .is_ok_and(|o| o.status.success())
            } else {
                service_file().is_some_and(|f| f.exists())
            };
            println!(
                "Login service: {}",
                if installed { "installed" } else { "not installed (`leeway scheduler install`)" }
            );
            let on = all.schedules.iter().filter(|s| !s.paused).count();
            println!("Schedules: {} ({} paused)", all.schedules.len(), all.schedules.len() - on);
        }
        SchedulerCmd::Install => {
            let exe = std::env::current_exe()?;
            if cfg!(windows) {
                let tr = format!("\"{}\" scheduler run", exe.display());
                sh(
                    "schtasks",
                    &["/Create", "/TN", "Leeway scheduler", "/TR", &tr, "/SC", "ONLOGON", "/RL", "LIMITED", "/F"],
                )?;
                let _ = sh("schtasks", &["/Run", "/TN", "Leeway scheduler"]);
                println!("Installed: Windows starts `leeway scheduler run` when you sign in, and it is running now.");
            } else if cfg!(target_os = "macos") {
                let file = service_file().ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
                let log = leeway_core::config::home().join("scheduler.log");
                std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
                std::fs::write(&file, launch_agent(&exe, &log))?;
                let _ = sh("launchctl", &["unload", &file.display().to_string()]);
                sh("launchctl", &["load", "-w", &file.display().to_string()])?;
                println!(
                    "Installed {}: macOS starts `leeway scheduler run` at login, and it is running now.",
                    file.display()
                );
                println!("Its log is {}.", log.display());
            } else {
                let file = service_file().ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
                std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
                std::fs::write(&file, systemd_unit(&exe))?;
                sh("systemctl", &["--user", "daemon-reload"])?;
                sh("systemctl", &["--user", "enable", "--now", &format!("{SERVICE}.service")])?;
                println!(
                    "Installed {}: systemd starts `leeway scheduler run` when you log in, and it is running now.",
                    file.display()
                );
                println!("To keep it running while you're logged out: loginctl enable-linger");
            }
            println!("If you move or update the leeway program, run `leeway scheduler install` again.");
        }
        SchedulerCmd::Uninstall => {
            if cfg!(windows) {
                let _ = sh("schtasks", &["/End", "/TN", "Leeway scheduler"]);
                sh("schtasks", &["/Delete", "/TN", "Leeway scheduler", "/F"])?;
            } else {
                let file = service_file().ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
                if cfg!(target_os = "macos") {
                    let _ = sh("launchctl", &["unload", "-w", &file.display().to_string()]);
                } else {
                    let _ = sh("systemctl", &["--user", "disable", "--now", &format!("{SERVICE}.service")]);
                }
                if file.exists() {
                    std::fs::remove_file(&file)?;
                }
                if !cfg!(target_os = "macos") {
                    let _ = sh("systemctl", &["--user", "daemon-reload"]);
                }
            }
            println!("Removed the login service. Schedules still run while the app or `leeway serve` is open.");
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_and_at_make_recurrences() {
        let at = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(matches!(parse_when("30m", &[]).unwrap(), Recurrence::Interval { minutes: 30, .. }));
        assert!(matches!(parse_when("2h", &[]).unwrap(), Recurrence::Interval { minutes: 120, .. }));
        assert!(parse_when("2m", &[]).is_err(), "too often");
        assert!(parse_when("1h", &at(&["09:00"])).is_err());
        assert_eq!(
            parse_when("day", &at(&["18:00", "9:00"])).unwrap(),
            Recurrence::Daily { times: at(&["09:00", "18:00"]) }
        );
        assert_eq!(parse_when("weekdays", &at(&["09:30"])).unwrap().describe(), "weekdays at 09:30");
        assert_eq!(
            parse_when("fri,mon", &at(&["09:00"])).unwrap(),
            Recurrence::Weekly { days: at(&["mon", "fri"]), times: at(&["09:00"]) }
        );
        assert_eq!(
            parse_when("month:15", &at(&["08:00"])).unwrap(),
            Recurrence::Monthly { days: vec![15], times: at(&["08:00"]) }
        );
        assert_eq!(
            parse_when("month:15,1", &at(&["08:00"])).unwrap(),
            Recurrence::Monthly { days: vec![1, 15], times: at(&["08:00"]) }
        );
        assert_eq!(parse_when("hour", &at(&[":15"])).unwrap(), Recurrence::Hourly { minute: 15 });
        assert_eq!(parse_when("hourly", &[]).unwrap(), Recurrence::Hourly { minute: 0 });
        assert!(parse_when("hour", &at(&[":75"])).is_err());
        assert!(parse_when("day", &[]).is_err(), "needs --at");
        assert!(parse_when("someday", &at(&["08:00"])).is_err());
    }

    #[test]
    fn service_files_run_the_scheduler() {
        let exe = Path::new("/opt/leeway/bin/leeway");
        assert!(systemd_unit(exe).contains("ExecStart=\"/opt/leeway/bin/leeway\" scheduler run"));
        let plist = launch_agent(exe, Path::new("/tmp/a&b.log"));
        assert!(plist.contains("<string>/opt/leeway/bin/leeway</string><string>scheduler</string><string>run</string>"));
        assert!(plist.contains("/tmp/a&amp;b.log"));
    }
}
