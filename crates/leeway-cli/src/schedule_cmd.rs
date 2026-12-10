//! `leeway schedule`: recurring sessions (made here or on the app's Scheduled page), and `leeway scheduler`: the
//! program that starts them while the app is closed.

use clap::{Args, Subcommand};
use leeway_app::scheduler::{self, Scheduler};
use leeway_app::schedules::{self, local_label, Draft, Recurrence, Schedule, Schedules};
use leeway_app::BaseRegistry;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Subcommand, Debug)]
pub enum ScheduleCmd {
    /// The schedules, with when each runs next (the default).
    List,
    /// One schedule in full, with its latest runs.
    Show { schedule: String },
    /// Make a schedule. It runs in --project, or in --folder (default: this folder).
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
    #[arg(long, conflicts_with = "folder")]
    pub project: Option<String>,
    /// The folder its runs start in, when it has no project.
    #[arg(long)]
    pub folder: Option<PathBuf>,
    /// PROVIDER/MODEL for its runs (default: the model new sessions use). An empty value goes back to that.
    #[arg(long)]
    pub model: Option<String>,
    /// How often: 30m or 2h (an interval), day, weekdays, weekends, days like mon,thu, or month:DAY (1-31).
    #[arg(long)]
    pub every: Option<String>,
    /// The times of day, HH:MM in its time zone, comma-separated (for day, weekdays, days and month).
    #[arg(long, value_delimiter = ',')]
    pub at: Vec<String>,
    /// Its time zone, like Asia/Kolkata (default: this computer's).
    #[arg(long)]
    pub timezone: Option<String>,
    /// Which tool calls its runs may make: auto (all of them), allow (only --allow and --allow-command) or none.
    #[arg(long, value_name = "MODE")]
    pub permissions: Option<String>,
    /// A tool its runs may use, by name (repeatable or comma-separated); sets --permissions allow.
    #[arg(long, value_delimiter = ',')]
    pub allow: Vec<String>,
    /// A bash command its runs may run, by how it starts, like "git status" (repeatable); sets --permissions allow.
    #[arg(long = "allow-command")]
    pub allow_command: Vec<String>,
    /// Stop a run when it has cost this much (USD). 0 removes the limit.
    #[arg(long, value_name = "USD")]
    pub max_cost: Option<f64>,
    /// Stop a run after this many model calls. 0 removes the limit.
    #[arg(long, value_name = "N")]
    pub max_turns: Option<u64>,
    /// Times missed while nothing was running schedules: run-once (one catch-up run, the default) or skip.
    #[arg(long, value_name = "WHAT")]
    pub missed: Option<String>,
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
        let n: u32 = n.trim().parse().map_err(|_| anyhow::anyhow!("{every:?} is not an interval; write it like 30m or 2h"))?;
        if !times.is_empty() {
            anyhow::bail!("an interval runs from now on; leave out --at");
        }
        Ok(Recurrence::Interval { minutes: n * unit, from: 0.0 })
    };
    let r = if let Some(n) = e.strip_suffix('m').filter(|n| n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty()) {
        interval(n, 1)?
    } else if let Some(n) = e.strip_suffix('h').filter(|n| n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty()) {
        interval(n, 60)?
    } else if e == "day" || e == "daily" || e == "days" {
        Recurrence::Daily { times: need_times("day")? }
    } else if e == "weekday" || e == "weekdays" {
        Recurrence::Weekly { days: ["mon", "tue", "wed", "thu", "fri"].map(String::from).to_vec(), times: need_times(&e)? }
    } else if e == "weekend" || e == "weekends" {
        Recurrence::Weekly { days: vec!["sat".into(), "sun".into()], times: need_times(&e)? }
    } else if let Some(d) = e.strip_prefix("month:") {
        let day: u8 = d.trim().parse().map_err(|_| anyhow::anyhow!("month:{d} needs a day of the month, 1 to 31"))?;
        Recurrence::Monthly { day, times: need_times("month")? }
    } else {
        let days: Vec<String> = e.split(',').map(|d| d.trim().to_string()).filter(|d| !d.is_empty()).collect();
        Recurrence::Weekly { days, times: need_times(&e)? }
    };
    r.normalized()
}

impl Fields {
    /// The draft these options make, over `old` permissions when editing.
    fn draft(&self, cwd: &Path, old: Option<&Schedule>) -> anyhow::Result<Draft> {
        let instructions = match (&self.instructions, &self.instructions_file) {
            (Some(t), _) => Some(t.clone()),
            (None, Some(f)) => Some(std::fs::read_to_string(f).map_err(|e| anyhow::anyhow!("could not read {}: {e}", f.display()))?),
            (None, None) => None,
        };
        let when = match &self.every {
            Some(e) => Some(parse_when(e, &self.at)?),
            None if !self.at.is_empty() => {
                // New times for the days it already runs on.
                let Some(old) = old else { anyhow::bail!("--at needs --every") };
                Some(match &old.when {
                    Recurrence::Daily { .. } => Recurrence::Daily { times: self.at.clone() },
                    Recurrence::Weekly { days, .. } => Recurrence::Weekly { days: days.clone(), times: self.at.clone() },
                    Recurrence::Monthly { day, .. } => Recurrence::Monthly { day: *day, times: self.at.clone() },
                    Recurrence::Interval { .. } => anyhow::bail!("it runs at an interval; give --every to change that"),
                })
            }
            None => None,
        };
        let touched = self.permissions.is_some()
            || !self.allow.is_empty()
            || !self.allow_command.is_empty()
            || self.max_cost.is_some()
            || self.max_turns.is_some();
        let permissions = if touched {
            let mut p = old.map(|s| s.permissions.clone()).unwrap_or_default();
            if !self.allow.is_empty() || !self.allow_command.is_empty() {
                p.mode = "allow".into();
                p.tools.extend(self.allow.iter().cloned());
                p.commands.extend(self.allow_command.iter().cloned());
            }
            if let Some(m) = &self.permissions {
                p.mode = m.clone();
                if p.mode != "allow" {
                    p.tools.clear();
                    p.commands.clear();
                }
            }
            if let Some(c) = self.max_cost {
                p.max_cost_usd = (c > 0.0).then_some(c);
            }
            if let Some(t) = self.max_turns {
                p.max_turns = (t > 0).then_some(t);
            }
            Some(p)
        } else {
            None
        };
        let missed = match self.missed.as_deref().map(str::trim) {
            None => None,
            Some("run-once" | "run_once" | "once") => Some("run_once".to_string()),
            Some("skip") => Some("skip".to_string()),
            Some(o) => anyhow::bail!("--missed is run-once or skip, not {o:?}"),
        };
        let folder = match &self.folder {
            Some(f) => Some(if f.is_absolute() { f.clone() } else { cwd.join(f) }),
            None if old.is_none() && self.project.is_none() => Some(cwd.to_path_buf()),
            None => None,
        };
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
            workdir: folder.map(|f| f.canonicalize().unwrap_or(f).display().to_string()),
            model: self.model.clone(),
            when,
            timezone: self.timezone.clone(),
            permissions,
            missed,
            paused: None,
        })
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
    let place = match (&s.project, &s.workdir) {
        (Some(p), _) => format!("project {p}"),
        (None, Some(w)) => w.display().to_string(),
        _ => "?".into(),
    };
    println!("  Runs:        {} ({})", s.when.describe(), s.timezone);
    println!(
        "  Next:        {}",
        if s.paused { "paused".into() } else { s.next_run.map(|n| local_label(n, &s.tz())).unwrap_or_else(|| "never".into()) }
    );
    println!("  In:          {place}");
    println!("  Model:       {}", s.model.as_deref().unwrap_or("the one new sessions use"));
    println!("  Allows:      {}", s.permissions.describe());
    println!("  Missed runs: {}", if s.missed == "skip" { "skipped" } else { "one catch-up run" });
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
            "catch_up" if r.count > 1 => " (catch-up for several missed times)",
            "catch_up" => " (catch-up)",
            _ => "",
        };
        let cost = r.cost.map(|c| format!(" ${c:.2}")).unwrap_or_default();
        let session = r.session.as_deref().map(|id| format!("  session {id}")).unwrap_or_default();
        println!("    {}  {}{how}{cost}{session}", local_label(r.started, &s.tz()), r.status);
        if let Some(sum) = &r.summary {
            let line = sum.lines().next().unwrap_or("");
            println!("      {line}");
        }
    }
}

pub fn run(cmd: &ScheduleCmd, cwd: &Path, registry: impl FnOnce() -> BaseRegistry) -> anyhow::Result<i32> {
    let path = schedules::default_path();
    match cmd {
        ScheduleCmd::List => {
            let all = Schedules::load(&path)?;
            if all.schedules.is_empty() {
                println!("No schedules yet. Make one with `leeway schedule add`, or on the app's Scheduled page.");
            }
            for s in &all.schedules {
                let next = if s.paused { "paused".to_string() } else { s.next_run.map(|n| format!("next {}", local_label(n, &s.tz()))).unwrap_or_default() };
                println!("{:<24} {:<32} {:<26} {}", s.name, s.when.describe(), next, last_status(s));
            }
            if !all.schedules.is_empty() && all.live_runners().is_empty() {
                println!("\nNothing is running schedules now: open the app, `leeway serve`, or `leeway scheduler install`.");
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
            let d = fields.draft(cwd, None)?;
            let s = Schedules::update(&path, |all| all.create(d))?;
            println!("Made {}: it runs {}.", s.name, s.when.describe());
            if let Some(n) = s.next_run {
                println!("Its first run is {} ({}).", local_label(n, &s.tz()), s.timezone);
            }
            if Schedules::load(&path)?.live_runners().is_empty() {
                println!("Schedules run while the app or `leeway serve` is open; `leeway scheduler install` runs them at other times too.");
            }
        }
        ScheduleCmd::Edit { schedule, rename, fields } => {
            let old = Schedules::load(&path)?.find(schedule)?.clone();
            let mut d = fields.draft(cwd, Some(&old))?;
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
            let s = Schedules::update(&path, |all| all.edit(schedule, Draft { paused: Some(pause), ..Draft::default() }))?;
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
    let out = std::process::Command::new(program).args(args).output().map_err(|e| anyhow::anyhow!("could not run {program}: {e}"))?;
    if !out.status.success() {
        anyhow::bail!("{program} {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

pub fn scheduler_cmd(cmd: &SchedulerCmd, registry: impl FnOnce() -> BaseRegistry) -> anyhow::Result<i32> {
    match cmd {
        SchedulerCmd::Run => {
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
                std::process::Command::new("schtasks").args(["/Query", "/TN", "Leeway scheduler"]).output().is_ok_and(|o| o.status.success())
            } else {
                service_file().is_some_and(|f| f.exists())
            };
            println!("Login service: {}", if installed { "installed" } else { "not installed (`leeway scheduler install`)" });
            let on = all.schedules.iter().filter(|s| !s.paused).count();
            println!("Schedules: {} ({} paused)", all.schedules.len(), all.schedules.len() - on);
        }
        SchedulerCmd::Install => {
            let exe = std::env::current_exe()?;
            if cfg!(windows) {
                let tr = format!("\"{}\" scheduler run", exe.display());
                sh("schtasks", &["/Create", "/TN", "Leeway scheduler", "/TR", &tr, "/SC", "ONLOGON", "/RL", "LIMITED", "/F"])?;
                let _ = sh("schtasks", &["/Run", "/TN", "Leeway scheduler"]);
                println!("Installed: Windows starts `leeway scheduler run` when you sign in, and it is running now.");
            } else if cfg!(target_os = "macos") {
                let file = service_file().ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
                let log = leeway_core::config::home().join("scheduler.log");
                std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
                std::fs::write(&file, launch_agent(&exe, &log))?;
                let _ = sh("launchctl", &["unload", &file.display().to_string()]);
                sh("launchctl", &["load", "-w", &file.display().to_string()])?;
                println!("Installed {}: macOS starts `leeway scheduler run` at login, and it is running now.", file.display());
                println!("Its log is {}.", log.display());
            } else {
                let file = service_file().ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
                std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
                std::fs::write(&file, systemd_unit(&exe))?;
                sh("systemctl", &["--user", "daemon-reload"])?;
                sh("systemctl", &["--user", "enable", "--now", &format!("{SERVICE}.service")])?;
                println!("Installed {}: systemd starts `leeway scheduler run` when you log in, and it is running now.", file.display());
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
        assert_eq!(parse_when("day", &at(&["18:00", "9:00"])).unwrap(), Recurrence::Daily { times: at(&["09:00", "18:00"]) });
        assert_eq!(
            parse_when("weekdays", &at(&["09:30"])).unwrap().describe(),
            "weekdays at 09:30"
        );
        assert_eq!(
            parse_when("fri,mon", &at(&["09:00"])).unwrap(),
            Recurrence::Weekly { days: at(&["mon", "fri"]), times: at(&["09:00"]) }
        );
        assert_eq!(parse_when("month:15", &at(&["08:00"])).unwrap(), Recurrence::Monthly { day: 15, times: at(&["08:00"]) });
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
