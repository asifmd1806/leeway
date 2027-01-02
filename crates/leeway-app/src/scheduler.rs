//! What starts scheduled sessions (see [`crate::schedules`]): a thread that wakes every few seconds, claims the
//! schedules that are due and runs each in a new session on its own thread.
//!
//! Three programs host it: the desktop app's daemon ([`crate::daemon`], which outlives the app until the computer
//! restarts), `leeway serve` while it is open, and `leeway scheduler run` (which `leeway scheduler install` makes a
//! login service, so schedules run after a restart too). Any number of them
//! may run at once: a run is claimed in `schedules.json` under its lock before it starts, so each due run starts
//! once. Each host says it is alive in the same file every [`schedules::BEAT`]; a run whose host stopped saying so
//! is marked stopped.
//!
//! Schedules run only while a host is running: due times that passed while none was (the app closed, the computer
//! off or asleep) are not made up for later, but recorded as one `missed` entry, so the app can say so and suggest
//! keeping Leeway open or installing the scheduler. A run up to [`schedules::GRACE_S`] late is on time. When a run
//! is due while the previous one is still going, it is skipped.
//!
//! A run of a project on an SSH host happens on that host, through its relay (see [`crate::host_runs`]): the
//! schedule and its runs stay here, the session there.
//!
//! A run of a bot's routine is a thread of the bot's chat (see [`leeway_core::thread::adopt`]): its last reply goes to
//! the chat as a report, which wakes the chat in this program when it has a [`ThreadHost`] (see
//! [`Scheduler::wake_through`]), or waits in the chat's inbox for its next turn otherwise. A routine pauses after
//! [`schedules::PAUSE_AFTER_FAILURES`] failed runs in a row, and the chat is told.
//!
//! A run follows its schedule's permission mode through a [`RunGate`]. In Auto-approve, a destructive tool call
//! waits, recorded on the run in `schedules.json`, until the person allows or declines it in the
//! app (any window, whichever program runs it); then the run carries on.

use crate::backend::{apply_new_project_context, apply_new_space_context, session_config, BaseRegistry, Sink, Use};
use crate::host_runs::{HostRun, HostRuns};
use crate::schedules::{self, local_label, Run, Runner, Schedule, Schedules, Waiting};
use crate::settings::{DesktopSettings, KeyStore};
use leeway_core::item::Item;
use leeway_core::permission::{Gate, Mode};
use leeway_core::project::{self, Project, Projects};
use leeway_core::session::{Meta, Session};
use leeway_core::thread::{self, ThreadHost};
use leeway_core::title::TitleSource;
use leeway_core::util::now;
use leeway_core::{Agent, Config};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How often the scheduler looks for due runs and stop requests.
const TICK: Duration = Duration::from_secs(5);
/// How often a run waiting on the person looks for their answer.
const ANSWER_POLL: Duration = Duration::from_millis(700);

pub struct Scheduler {
    registry: BaseRegistry,
    sink: Sink,
    pub runner: Runner,
    path: PathBuf,
    /// This program's runs under way: their cancel flags, by run id.
    running: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// The loop thread is started.
    looping: AtomicBool,
    /// When `run_and_wait` last said this program is alive.
    last_beat: Mutex<f64>,
    /// How runs of projects on SSH hosts reach them: the app's connections, or this program's own.
    host_runs: std::sync::OnceLock<Arc<HostRuns>>,
    /// What wakes a bot's chat when one of its routine runs reports: the app's sessions.
    threads: std::sync::OnceLock<Arc<dyn ThreadHost>>,
    /// Cleared when this program stops starting runs (a daemon a newer build took over from): the runs it has go on.
    claiming: AtomicBool,
}

/// A run claimed in the file, to start.
struct Claim {
    schedule: Schedule,
    run: String,
    /// When it was due (when it was asked for, for Run now).
    due: f64,
    trigger: String,
}

impl Scheduler {
    /// A scheduler that runs sessions with `registry` and tells the window through `sink`. `kind` says which program
    /// hosts it: `app`, `serve`, `daemon` or `cli`.
    pub fn new(registry: BaseRegistry, sink: Sink, kind: &str) -> Arc<Scheduler> {
        Self::at(registry, sink, kind, schedules::default_path())
    }

    /// A scheduler keeping its schedules in `path`.
    pub(crate) fn at_path(registry: BaseRegistry, sink: Sink, kind: &str, path: PathBuf) -> Arc<Scheduler> {
        Self::at(registry, sink, kind, path)
    }

    fn at(registry: BaseRegistry, sink: Sink, kind: &str, path: PathBuf) -> Arc<Scheduler> {
        let pid = std::process::id();
        let started = now();
        Arc::new(Scheduler {
            registry,
            sink,
            runner: Runner {
                id: format!("{kind}-{pid}-{}", started as u64),
                kind: kind.into(),
                pid,
                started,
                beat: started,
            },
            path,
            running: Mutex::new(HashMap::new()),
            looping: AtomicBool::new(false),
            last_beat: Mutex::new(0.0),
            host_runs: std::sync::OnceLock::new(),
            threads: std::sync::OnceLock::new(),
            claiming: AtomicBool::new(true),
        })
    }

    /// Reach SSH hosts through `runs` (the app's connections). Without this, a run on a host makes its own.
    pub fn reach_hosts(&self, runs: Arc<HostRuns>) {
        let _ = self.host_runs.set(runs);
    }

    /// Wake bots' chats through `host` (the app's sessions) when their routine runs report. Without it, a report
    /// waits for the chat's next turn.
    pub fn wake_through(&self, host: Arc<dyn ThreadHost>) {
        let _ = self.threads.set(host);
    }

    /// Start no more runs; the ones running go on, and this program still says it is alive while they do.
    pub fn stop_claiming(&self) {
        self.claiming.store(false, Ordering::SeqCst);
    }

    /// How many runs this program is running.
    pub fn runs_running(&self) -> usize {
        self.cancels().len()
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// Start the loop on its own thread (once).
    pub fn start(self: &Arc<Self>) {
        if self.looping.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let _ = std::thread::Builder::new().name("leeway-scheduler".into()).spawn(move || me.run_loop());
    }

    /// Run the loop on this thread, for good (`leeway scheduler run`).
    pub fn run_forever(self: &Arc<Self>) -> ! {
        self.looping.store(true, Ordering::SeqCst);
        self.run_loop()
    }

    fn run_loop(self: &Arc<Self>) -> ! {
        let mut last_beat = 0.0;
        loop {
            let beat = now() - last_beat >= schedules::BEAT.as_secs_f64();
            if beat {
                last_beat = now();
            }
            if let Err(e) = self.tick(beat) {
                tracing::error!(target: "scheduler", "scheduler: {e:#}");
            }
            std::thread::sleep(TICK);
        }
    }

    fn runner_beat(&self) -> f64 {
        *self.last_beat.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn mark_beat(&self) {
        *self.last_beat.lock().unwrap_or_else(|e| e.into_inner()) = now();
    }

    fn cancels(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<AtomicBool>>> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One look: interrupt this program's runs that were asked to stop, and, when something is due or every
    /// [`schedules::BEAT`], say this host is alive, settle runs whose host stopped, and claim and start the due ones.
    fn tick(self: &Arc<Self>, beat: bool) -> anyhow::Result<()> {
        let at = now();
        // Most looks only read the file: it is written only when something is due, or to beat.
        let file = Schedules::load(&self.path)?;
        {
            let cancels = self.cancels();
            for r in file.schedules.iter().flat_map(|s| &s.runs).filter(|r| r.stop && r.status == "running") {
                if let Some(c) = cancels.get(&r.id) {
                    c.store(true, Ordering::SeqCst);
                }
            }
        }
        let claiming = self.claiming.load(Ordering::SeqCst);
        let due = claiming && file.schedules.iter().any(|s| !s.paused && s.next_run.is_some_and(|n| n <= at));
        if !(due || beat) {
            return Ok(());
        }
        let (claims, settled) = Schedules::update(&self.path, |all| {
            all.beat(&self.runner);
            let settled = all.settle_orphans();
            let claims = if claiming { self.claim_due_with(all, now(), &paused_bots()) } else { Vec::new() };
            Ok((claims, settled))
        })?;
        if settled > 0 || !claims.is_empty() {
            self.tell(json!({"kind": "schedules"}));
        }
        for c in claims {
            self.spawn(c);
        }
        Ok(())
    }

    /// Claim every due run in `all`: move each schedule's next run on, and record the run as started by this host
    /// (or as missed or skipped). Of the times that have passed, only the latest can run, and only if it is at most
    /// [`schedules::GRACE_S`] late; the others are recorded as missed.
    #[cfg(test)]
    fn claim_due(&self, all: &mut Schedules, at: f64) -> Vec<Claim> {
        self.claim_due_with(all, at, &paused_bots())
    }

    /// [`Scheduler::claim_due`], with the routines of the bots in `paused` skipped.
    fn claim_due_with(&self, all: &mut Schedules, at: f64, paused: &std::collections::HashSet<String>) -> Vec<Claim> {
        let mut claims = vec![];
        for s in all.schedules.iter_mut() {
            let Some(first) = s.next_run.filter(|n| *n <= at && !s.paused) else { continue };
            // The due times that have passed: `first` and those after it up to now, the latest being `due`.
            let mut count = 1u32;
            let mut due = first;
            while let Some(n) = s.next_after(due).filter(|n| *n <= at) {
                count += 1;
                due = n;
                if count >= 100_000 {
                    break;
                }
            }
            s.next_run = s.next_after(at);
            let on_time = at - due <= schedules::GRACE_S;
            let missed = if on_time { count - 1 } else { count };
            if missed > 0 {
                s.push_run(Run {
                    id: new_run_id(),
                    due: first,
                    started: at,
                    finished: Some(at),
                    status: "missed".into(),
                    trigger: "schedule".into(),
                    count: missed,
                    summary: Some(if missed == 1 {
                        "Leeway wasn't running when it was due.".into()
                    } else {
                        format!("Leeway wasn't running for {missed} of its times.")
                    }),
                    ..Run::default()
                });
            }
            if !on_time {
                continue;
            }
            let base =
                Run { id: new_run_id(), due, started: at, count: 1, trigger: "schedule".into(), ..Run::default() };
            if s.running().is_some() {
                s.push_run(Run {
                    status: "skipped".into(),
                    finished: Some(at),
                    summary: Some("The previous run was still going.".into()),
                    ..base
                });
                continue;
            }
            if s.bot.as_ref().is_some_and(|b| paused.contains(b)) {
                s.push_run(Run {
                    status: "skipped".into(),
                    finished: Some(at),
                    summary: Some("The bot is paused.".into()),
                    ..base
                });
                continue;
            }
            let run = Run { status: "running".into(), runner: Some(self.runner.id.clone()), ..base };
            claims.push(Claim { schedule: s.clone(), run: run.id.clone(), due, trigger: "schedule".into() });
            s.push_run(run);
        }
        claims
    }

    /// Claim a run of `schedule` now, whatever its schedule says (Run now). Its next scheduled run stays as it is.
    fn claim_now(&self, schedule: &str) -> anyhow::Result<Claim> {
        Schedules::update(&self.path, |all| {
            all.beat(&self.runner);
            let s = all.find_mut(schedule)?;
            if let Some(r) = s.running() {
                anyhow::bail!(
                    "{} is already running (started {}); stop that run first",
                    s.name,
                    local_label(r.started, &s.tz())
                );
            }
            let at = now();
            let run = Run {
                id: new_run_id(),
                due: at,
                started: at,
                status: "running".into(),
                trigger: "manual".into(),
                count: 1,
                runner: Some(self.runner.id.clone()),
                ..Run::default()
            };
            let c = Claim { schedule: s.clone(), run: run.id.clone(), due: at, trigger: "manual".into() };
            s.push_run(run);
            Ok(c)
        })
    }

    /// Start a run of `schedule` now on its own thread (Run now). Returns the run's id.
    pub fn run_now(self: &Arc<Self>, schedule: &str) -> anyhow::Result<String> {
        let claim = self.claim_now(schedule)?;
        let id = claim.run.clone();
        self.tell(json!({"kind": "schedules", "schedule": claim.schedule.id}));
        self.spawn(claim);
        Ok(id)
    }

    /// Run `s`, a schedule another computer keeps, now as its run `run` (due at `due`, started by `trigger`), on its
    /// own thread: how a relay runs what the app that connected to it asked for (see [`crate::host_runs`]). The
    /// schedule is kept in this scheduler's file only to hold its runs, paused, so nothing here starts it again.
    pub(crate) fn run_given(self: &Arc<Self>, s: Schedule, run: &str, due: f64, trigger: &str) -> anyhow::Result<()> {
        let claim = Schedules::update(&self.path, |all| {
            all.beat(&self.runner);
            let at = now();
            let fresh = Schedule { paused: true, next_run: None, runs: vec![], ..s };
            let i = match all.schedules.iter().position(|x| x.id == fresh.id) {
                Some(i) => {
                    let runs = std::mem::take(&mut all.schedules[i].runs);
                    all.schedules[i] = Schedule { runs, ..fresh };
                    i
                }
                None => {
                    all.schedules.push(fresh);
                    all.schedules.len() - 1
                }
            };
            let entry = &mut all.schedules[i];
            if entry.runs.iter().any(|r| r.id == run) {
                anyhow::bail!("that run has started already");
            }
            entry.push_run(Run {
                id: run.into(),
                due,
                started: at,
                status: "running".into(),
                trigger: trigger.into(),
                count: 1,
                runner: Some(self.runner.id.clone()),
                ..Run::default()
            });
            Ok(Claim { schedule: entry.clone(), run: run.into(), due, trigger: trigger.into() })
        })?;
        self.spawn(claim);
        Ok(())
    }

    /// Run `schedule` now on this thread and wait for it (`leeway schedule run`). Returns the run as it ended.
    pub fn run_and_wait(self: &Arc<Self>, schedule: &str) -> anyhow::Result<(Schedule, Run)> {
        let claim = self.claim_now(schedule)?;
        let (sched, run) = (claim.schedule.id.clone(), claim.run.clone());
        // Say this program is alive while the run goes on, so the run isn't taken for one whose program ended.
        let done = Arc::new(AtomicBool::new(false));
        let (me, d, id) = (self.clone(), done.clone(), run.clone());
        let beat = std::thread::spawn(move || {
            while !d.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(500));
                if d.load(Ordering::SeqCst) || now() - me.runner_beat() < TICK.as_secs_f64() {
                    continue;
                }
                let stop = Schedules::update(&me.path, |all| {
                    all.beat(&me.runner);
                    Ok(all.schedules.iter().flat_map(|s| &s.runs).any(|r| r.id == id && r.stop))
                });
                // A stop asked for from elsewhere (the app, or `leeway schedule stop`).
                if stop.unwrap_or(false) {
                    if let Some(c) = me.cancels().get(&id) {
                        c.store(true, Ordering::SeqCst);
                    }
                }
                me.mark_beat();
            }
        });
        self.execute(claim);
        done.store(true, Ordering::SeqCst);
        let _ = beat.join();
        let all = Schedules::load(&self.path)?;
        let s = all.get(&sched).ok_or_else(|| anyhow::anyhow!("the schedule was removed while it ran"))?;
        let r = s
            .runs
            .iter()
            .rev()
            .find(|r| r.id == run)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("the run's record is gone"))?;
        Ok((s.clone(), r))
    }

    /// Ask a run to stop (by its id or its session's). The program running it interrupts it within a few seconds.
    pub fn stop(&self, schedule: &str, run: &str) -> anyhow::Result<()> {
        stop(&self.path, schedule, run)?;
        let id = Schedules::load(&self.path)?
            .find(schedule)?
            .runs
            .iter()
            .rev()
            .find(|r| r.id == run || r.session.as_deref() == Some(run))
            .map(|r| r.id.clone());
        if let Some(c) = id.and_then(|id| self.cancels().get(&id).cloned()) {
            c.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    fn tell(&self, v: Value) {
        (self.sink)(v);
    }

    fn spawn(self: &Arc<Self>, c: Claim) {
        let me = self.clone();
        let _ = std::thread::Builder::new().name("leeway-scheduled-run".into()).spawn(move || me.execute(c));
    }

    /// Run a claimed run to its end and record how it ended.
    fn execute(&self, c: Claim) {
        let sched = c.schedule.id.clone();
        let _claim = match c.schedule.space.as_deref().map(|id| crate::worker::space_claim(id, false)).transpose() {
            Ok(claim) => claim,
            Err(e) => {
                self.finish(&sched, &c.run, "failed", Some(format!("It couldn't start: {e:#}")), None);
                return;
            }
        };
        if let Some(p) = project_on_host(&c.schedule) {
            return self.execute_on_host(c, &p);
        }
        let (mut agent, prompt, gate) = match self.prepare(&c) {
            Ok(a) => a,
            Err(e) => {
                self.finish(&sched, &c.run, "failed", Some(format!("It couldn't start: {e:#}")), None);
                return;
            }
        };
        let sid = agent.meta.session_id.clone();
        agent.set_task_run_id(&c.run);
        *gate.session.lock().unwrap_or_else(|e| e.into_inner()) = Some(agent.session.clone());
        self.cancels().insert(c.run.clone(), agent.cancel_handle());
        *gate.cancel.lock().unwrap_or_else(|e| e.into_inner()) = Some(agent.cancel_handle());
        let _ = Schedules::update(&self.path, |all| {
            if let Some(r) = all.schedules.iter_mut().find(|s| s.id == sched).and_then(|s| s.run_mut(&c.run)) {
                r.session = Some(sid.clone());
            }
            Ok(())
        });
        self.tell(json!({"kind": "schedules", "schedule": sched, "session": sid, "status": "running"}));
        let outcome = agent.submit(&prompt, vec![]);
        self.cancels().remove(&c.run);
        let cost = agent.meta.meter.cost_known.then_some(agent.meta.meter.cost_usd);
        let (status, summary) = match outcome {
            Ok((st, text)) => {
                let status = match st.as_str() {
                    _ if st.ok() => "done",
                    "interrupted" => "stopped",
                    _ => "failed",
                };
                let summary = if st.ok() {
                    last_reply(&agent).unwrap_or(text)
                } else {
                    format!(
                        "{}{}",
                        ended_because(st.as_str()),
                        if text.trim().is_empty() { String::new() } else { format!(" {text}") }
                    )
                };
                (status, Some(summary))
            }
            Err(e) => ("failed", Some(format!("{e:#}"))),
        };
        self.finish(&sched, &c.run, status, summary, cost);
    }

    /// Run a claimed run of project `p`, which is on an SSH host, there (see [`crate::host_runs`]).
    fn execute_on_host(&self, c: Claim, p: &Project) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancels().insert(c.run.clone(), cancel.clone());
        let runs = self.host_runs.get_or_init(HostRuns::own).clone();
        let end = runs.run(HostRun {
            path: &self.path,
            schedule: &c.schedule,
            run: &c.run,
            due: c.due,
            trigger: &c.trigger,
            project: p,
            cancel: &cancel,
            sink: &self.sink,
        });
        self.cancels().remove(&c.run);
        self.finish(&c.schedule.id, &c.run, &end.status, end.summary, end.cost);
    }

    fn finish(&self, schedule: &str, run: &str, status: &str, summary: Option<String>, cost: Option<f64>) {
        let short = summary.map(|s| shorten(&s, 400));
        let paused = Schedules::update(&self.path, |all| {
            let Some(s) = all.schedules.iter_mut().find(|s| s.id == schedule) else { return Ok(None) };
            if let Some(r) = s.run_mut(run) {
                r.status = status.into();
                r.finished = Some(now());
                r.summary = short.clone();
                r.cost = cost;
                r.stop = false;
                r.waiting = None;
                r.answer = None;
            }
            // A routine that keeps failing stops until the person turns it back on.
            if s.bot.is_some()
                && !s.paused
                && status == "failed"
                && s.failed_in_a_row() >= schedules::PAUSE_AFTER_FAILURES
            {
                s.paused = true;
                s.next_run = None;
                s.updated = now();
                let session = s.runs.iter().rev().find(|r| r.id == run).and_then(|r| r.session.clone());
                return Ok(Some((s.clone(), session)));
            }
            Ok(None)
        })
        .ok()
        .flatten();
        if let Some((s, session)) = paused {
            self.tell_bot_paused(&s, session, short.as_deref());
        }
        self.tell(json!({"kind": "schedules", "schedule": schedule, "status": status}));
    }

    /// Tell a routine's bot, in its chat, that the routine paused after failing again and again.
    fn tell_bot_paused(&self, s: &Schedule, session: Option<String>, last: Option<&str>) {
        let Some((chat_dir, chat)) = s.bot.as_deref().and_then(bot_chat) else { return };
        let text = format!(
            "The routine \"{}\" failed {} times in a row, so it is paused and won't run until the person turns it back \
             on. The last run ended: {}\nTell the person in a line or two, and offer to fix the routine.",
            s.name,
            schedules::PAUSE_AFTER_FAILURES,
            last.unwrap_or("with an error.")
        );
        let d = thread::Delivery {
            t: now(),
            thread: session.unwrap_or_else(|| s.id.clone()),
            title: s.name.clone(),
            kind: "report".into(),
            state: "failed".into(),
            text,
        };
        if thread::deliver(&chat_dir, &d).is_ok() {
            if let Some(host) = self.threads.get() {
                host.wake(&chat.session_id);
            }
        }
    }

    /// The run's session and agent, the message it starts with, and its permission gate.
    fn prepare(&self, c: &Claim) -> anyhow::Result<(Agent, String, Arc<RunGate>)> {
        let s = &c.schedule;
        let (mut config, dir) = run_config(&self.registry, s)?;
        // A routine's run is a thread of its bot's chat, when the chat is there (a bot made with the CLI has none
        // until the app first opens it): then it reports to the chat, and starts no threads of its own.
        let chat = s.bot.as_deref().and_then(bot_chat);
        if chat.is_some() {
            config.threads = false;
        }
        let mut registry = (self.registry)(&config, &dir, Use::Session)?;
        if let (Some(_), Some(host)) = (&chat, self.threads.get()) {
            registry.set_thread_host(host.clone());
        }
        // A bot's routine follows the bot's permission setting.
        let mode = crate::pool::bot_mode(s.bot.as_deref()).unwrap_or_else(|| s.permissions.mode());
        let gate = Arc::new(RunGate {
            mode,
            path: self.path.clone(),
            schedule: s.id.clone(),
            run: c.run.clone(),
            sink: self.sink.clone(),
            cancel: Mutex::new(None),
            session: Mutex::new(None),
        });
        registry.set_gate(gate.clone());
        // The session is made only once its tools and model are found, and taken away if the agent can't start
        // (an unknown provider, say), so a run that never started leaves no empty session behind.
        let session = Session::create_with(&Session::root(), &dir, &config, true)?;
        let folder = session.dir.clone();
        let started = (|| {
            let title = format!("{} · {}", s.name, local_label(c.due, &s.tz()));
            session.save_meta(&Meta {
                project: s.project.clone(),
                space: s.space.clone(),
                schedule: Some(s.id.clone()),
                title: Some(title.clone()),
                title_by: TitleSource::Person,
                ..session.load_meta()?
            })?;
            if let Some((chat_dir, chat)) = &chat {
                thread::adopt(chat_dir, chat, &session, &title, TitleSource::Person)?;
            }
            let mut agent = Agent::new(config, session, registry)?;
            // Scheduled runs keep to the spend limits too, and their spending counts toward the day's.
            agent.set_spend_book(leeway_core::spend::SpendBook::default_book());
            Ok(agent)
        })();
        match started {
            Ok(agent) => Ok((agent, prompt_for(s, &c.trigger, c.due), gate)),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&folder);
                Err(e)
            }
        }
    }
}

/// A scheduled run's permission gate: its schedule's mode. A tool call that needs the person (a destructive one in
/// Auto-approve) waits: the run records it as `waiting` in `schedules.json`, and carries on once the person
/// allows or declines it (see [`answer`]), or stops if the run is stopped meanwhile.
pub struct RunGate {
    mode: Mode,
    path: PathBuf,
    schedule: String,
    run: String,
    sink: Sink,
    /// The run's cancel flag, once its agent exists.
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    session: Mutex<Option<Session>>,
}

impl RunGate {
    fn cancelled(&self) -> bool {
        self.cancel.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|c| c.load(Ordering::SeqCst))
    }

    /// Change this run's record, if it is still there.
    fn update(&self, f: impl FnOnce(&mut Run)) -> anyhow::Result<()> {
        Schedules::update(&self.path, |all| {
            let r = all
                .schedules
                .iter_mut()
                .find(|s| s.id == self.schedule)
                .and_then(|s| s.run_mut(&self.run))
                .ok_or_else(|| anyhow::anyhow!("the run's record is gone"))?;
            f(r);
            Ok(())
        })
    }

    fn tell(&self) {
        (self.sink)(json!({"kind": "schedules", "schedule": self.schedule}));
    }
}

impl Gate for RunGate {
    fn mode(&self) -> Mode {
        self.mode
    }

    fn ask(&self, tool: &str, args: &Value, reason: Option<&str>) -> Option<String> {
        self.ask_status(tool, args, reason).map(|(_, reason)| reason)
    }

    fn ask_status(
        &self,
        tool: &str,
        args: &Value,
        reason: Option<&str>,
    ) -> Option<(leeway_core::item::ToolStatus, String)> {
        use leeway_core::item::ToolStatus;
        let what = args
            .get("description")
            .or_else(|| args.get("command"))
            .and_then(Value::as_str)
            .map(|d| shorten(&leeway_log::redact::ui_text(d), 160))
            .unwrap_or_default();
        let waiting =
            Waiting { tool: tool.into(), what, reason: reason.map(leeway_log::redact::ui_text), since: now() };
        if let Err(e) = self.update(|r| {
            r.waiting = Some(waiting.clone());
            r.answer = None;
        }) {
            return Some((
                ToolStatus::Blocked,
                format!("this scheduled run couldn't ask the person ({e:#}), so the call was not run"),
            ));
        }
        let session = self.session.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(s) = &session {
            s.mark_waiting(&leeway_core::session::Waiting {
                tool: waiting.tool,
                what: waiting.what,
                reason: waiting.reason,
                since: waiting.since,
            });
        }
        self.tell();
        let answer = loop {
            std::thread::sleep(ANSWER_POLL);
            if self.cancelled() {
                break None;
            }
            let file = match Schedules::load(&self.path) {
                Ok(f) => f,
                Err(_) => continue,
            };
            let Some(r) = file.get(&self.schedule).and_then(|s| s.runs.iter().rev().find(|r| r.id == self.run)) else {
                break None;
            };
            if r.stop {
                break None;
            }
            if let Some(a) = &r.answer {
                break Some(a == "allow");
            }
        };
        let _ = self.update(|r| {
            r.waiting = None;
            r.answer = None;
        });
        if let Some(s) = &session {
            s.clear_waiting();
        }
        self.tell();
        match answer {
            Some(true) => None,
            Some(false) => Some((ToolStatus::Declined, "the person declined this tool call".into())),
            None => Some((ToolStatus::Cancelled, "the run was stopped before the person answered".into())),
        }
    }
}

/// Allow or decline the tool call a run of `schedule` (by its id or its session's) is waiting on.
pub fn answer(path: &std::path::Path, schedule: &str, run: &str, allow: bool) -> anyhow::Result<()> {
    Schedules::update(path, |all| {
        let s = all.find_mut(schedule)?;
        let name = s.name.clone();
        let r = s.run_mut(run).ok_or_else(|| anyhow::anyhow!("{name} has no such run"))?;
        if r.status != "running" || r.waiting.is_none() {
            anyhow::bail!("that run isn't waiting for you");
        }
        r.answer = Some(if allow { "allow" } else { "decline" }.into());
        Ok(())
    })
}

/// Ask a run of `schedule` (by its id or its session's) to stop. The program running it interrupts it within a few
/// seconds; with no program running it, it is marked stopped now.
pub fn stop(path: &std::path::Path, schedule: &str, run: &str) -> anyhow::Result<()> {
    Schedules::update(path, |all| {
        let live: Vec<String> = all.live_runners().iter().map(|r| r.id.clone()).collect();
        let s = all.find_mut(schedule)?;
        let name = s.name.clone();
        let r = s.run_mut(run).ok_or_else(|| anyhow::anyhow!("{name} has no such run"))?;
        if r.status != "running" {
            anyhow::bail!("that run is not running");
        }
        if r.runner.as_ref().is_some_and(|id| live.contains(id)) {
            r.stop = true;
        } else {
            r.status = "stopped".into();
            r.finished = Some(now());
            r.summary = Some("Stopped.".into());
        }
        Ok(())
    })
}

/// The ids of the bots that are paused, whose routines don't run.
pub(crate) fn paused_bots() -> std::collections::HashSet<String> {
    let Ok(store) = Projects::load(&project::default_path()) else { return Default::default() };
    store
        .projects
        .iter()
        .filter(|p| p.is_bot() && leeway_core::bot::Bot::load(p).is_ok_and(|b| b.paused))
        .map(|p| p.id.clone())
        .collect()
}

/// Bot `bot`'s chat, when it has one: its folder and meta.
fn bot_chat(bot: &str) -> Option<(PathBuf, Meta)> {
    let store = Projects::load(&project::default_path()).ok()?;
    let p = store.find(bot).ok()?;
    let id = leeway_core::bot::Bot::load(p).ok()?.chat?;
    let dir = Session::root().join(&id);
    let meta = Session::open(&dir).ok()?.load_meta().ok()?;
    Some((dir, meta))
}

/// The project of `s`, when its working folder is on an SSH host.
fn project_on_host(s: &Schedule) -> Option<Project> {
    if s.space.is_some() {
        return None;
    }
    let id = s.project.as_deref()?;
    let p = Projects::load(&project::default_path()).ok()?.find(id).ok()?.clone();
    p.workdir.machine().is_some().then_some(p)
}

/// The settings and folder a run of `s` starts with: the settings new sessions get (config.json, then the app's
/// Settings), in its project (working folder, source folders, workbenches) or the person's home folder, on its
/// model. API keys saved in the app are handed to the providers first.
pub fn run_config(registry: &BaseRegistry, s: &Schedule) -> anyhow::Result<(Config, PathBuf)> {
    use leeway_core::config::WorkspaceOwner;
    match WorkspaceOwner::checked(s.project.as_deref(), s.space.as_deref())? {
        WorkspaceOwner::Space(id) => {
            anyhow::ensure!(s.bot.is_none(), "a bot routine cannot belong to a Space");
            let store = leeway_core::space::Spaces::load(&leeway_core::space::default_path())?;
            let space = store.get(id).ok_or_else(|| anyhow::anyhow!("no such Space"))?;
            let dir = space
                .workdir
                .local_path()
                .ok_or_else(|| anyhow::anyhow!("remote Space schedules are not supported"))?
                .to_path_buf();
            anyhow::ensure!(dir.is_dir(), "its folder {} is not there", dir.display());
            let home = leeway_core::config::home();
            KeyStore::load(&home).apply();
            let settings = DesktopSettings::load(&home).normalized();
            let mut config = crate::backend::session_config_scoped(registry, &settings, &dir, Some(space))?;
            if let Some((provider, model)) =
                s.model.as_deref().or(space.model.as_deref()).and_then(|m| m.split_once('/'))
            {
                config = crate::worker::switched(
                    &config,
                    &crate::worker::Switch::for_model(&config, provider.trim(), model.trim()),
                );
            }
            apply_new_space_context(&mut config, space)?;
            Ok((config, dir))
        }
        WorkspaceOwner::Project(id) => {
            let store = Projects::load(&project::default_path())?;
            let p = store.get(id).ok_or_else(|| anyhow::anyhow!("no such project"))?;
            anyhow::ensure!(s.bot.as_deref().is_none_or(|bot| bot == id), "schedule bot owner does not match");
            project_config(registry, Some(p), s.model.as_deref())
        }
        WorkspaceOwner::Standalone => {
            anyhow::ensure!(s.bot.is_none(), "a bot routine has no owner");
            project_config(registry, None, s.model.as_deref())
        }
    }
}

/// The settings and folder a session started by the app (not the person) gets in `project`, or in the person's home
/// folder, on `model` (`provider/model`) when one is given. See [`run_config`].
pub fn project_config(
    registry: &BaseRegistry,
    project: Option<&Project>,
    model: Option<&str>,
) -> anyhow::Result<(Config, PathBuf)> {
    let home = leeway_core::config::home();
    KeyStore::load(&home).apply();
    let dir = match project {
        Some(p) => p
            .workdir
            .local_path()
            .ok_or_else(|| anyhow::anyhow!("{}'s working folder is on another computer", p.name))?
            .to_path_buf(),
        None => leeway_host::home_dir(),
    };
    if !dir.is_dir() {
        anyhow::bail!("its folder {} is not there", dir.display());
    }
    let settings = DesktopSettings::load(&home).normalized();
    let mut config = session_config(registry, &settings, &dir)?;
    if let Some((provider, model)) = model.and_then(|m| m.split_once('/')) {
        let switch = crate::worker::Switch::for_model(&config, provider.trim(), model.trim());
        config = crate::worker::switched(&config, &switch);
    }
    // The explicit execution override above is intentional; don't probe/fallback as when opening
    // an interactive chat. Only the model-independent project context is shared.
    apply_new_project_context(&mut config, project);
    Ok((config, dir))
}

/// The message a run starts with: a line on what this is, then the schedule's instructions
/// (`prompts/session/routine-run.md.jinja` for a bot's routine, `prompts/session/scheduled-run.md.jinja` otherwise).
pub fn prompt_for(s: &Schedule, trigger: &str, due: f64) -> String {
    let tz = s.tz();
    let template = if s.bot.is_some() { "session/routine-run.md.jinja" } else { "session/scheduled-run.md.jinja" };
    leeway_prompts::render(
        template,
        leeway_prompts::context! {
            name => &s.name,
            due => local_label(due, &tz),
            manual => trigger == "manual",
            when => s.when.describe(),
            ends => s.ends_at.map(|e| local_label(e, &tz)),
            asks => !matches!(s.permissions.mode(), Mode::Bypass),
            instructions => &s.instructions,
        },
    )
}

fn ended_because(status: &str) -> &'static str {
    match status {
        "stopped_max_turns" => "It reached its limit on model calls.",
        "stopped_max_cost" => "It reached its cost limit.",
        "context_full" => "Its conversation got too long.",
        "interrupted" => "Stopped.",
        _ => "It ended with an error.",
    }
}

/// The run's last reply, if it ended with one.
fn last_reply(agent: &Agent) -> Option<String> {
    agent.items.iter().rev().find_map(|i| match i {
        Item::Assistant { text } if !text.trim().is_empty() => Some(text.clone()),
        _ => None,
    })
}

fn shorten(s: &str, max: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= max {
        return t.to_string();
    }
    let cut: String = t.chars().take(max).collect();
    format!("{}…", cut.trim_end())
}

fn new_run_id() -> String {
    format!("run-{}", leeway_core::util::new_session_id())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedules::{Draft, Permissions, Recurrence};

    fn scheduler(dir: &std::path::Path) -> Arc<Scheduler> {
        let registry: BaseRegistry =
            Arc::new(|c: &Config, cwd: &std::path::Path, _| Ok(leeway_core::plugin::Registry::core(c, cwd)));
        Scheduler::at(registry, Arc::new(|_| {}), "app", dir.join("schedules.json"))
    }

    fn add(path: &std::path::Path, name: &str) -> Schedule {
        Schedules::update(path, |all| {
            all.create(Draft {
                name: Some(name.into()),
                instructions: Some("say hi".into()),
                when: Some(Recurrence::Interval { minutes: 60, from: 0.0 }),
                ..Draft::default()
            })
        })
        .unwrap()
    }

    #[test]
    fn due_runs_are_claimed_once_and_missed_ones_are_skipped() {
        let t = tempfile::tempdir().unwrap();
        let sch = scheduler(t.path());
        let late = add(&sch.path, "late");
        let fresh = add(&sch.path, "fresh");
        let at = now();
        Schedules::update(&sch.path, |all| {
            for s in &mut all.schedules {
                if s.id == late.id {
                    // Due three hours ago and every hour since; the last time was an hour ago, too late to run.
                    s.when = Recurrence::Interval { minutes: 60, from: at - 10.0 * 3600.0 - 1800.0 };
                    s.next_run = Some(at - 3.0 * 3600.0 - 1800.0);
                } else {
                    // Missed twice, and due again a minute ago: the latest runs, the two before it are missed.
                    s.when = Recurrence::Interval { minutes: 60, from: at - 10.0 * 3600.0 - 60.0 };
                    s.next_run = Some(at - 2.0 * 3600.0 - 60.0);
                }
            }
            Ok(())
        })
        .unwrap();
        let claims = Schedules::update(&sch.path, |all| Ok(sch.claim_due(all, at))).unwrap();
        assert_eq!(claims.len(), 1);
        assert_eq!(claims[0].schedule.id, fresh.id);
        assert_eq!(claims[0].trigger, "schedule");
        let all = Schedules::load(&sch.path).unwrap();
        let l = all.get(&late.id).unwrap();
        assert_eq!(l.runs.len(), 1);
        assert_eq!((l.runs[0].status.as_str(), l.runs[0].count), ("missed", 4));
        assert!(l.next_run.unwrap() > at);
        let f = all.get(&fresh.id).unwrap();
        let st: Vec<(&str, u32)> = f.runs.iter().map(|r| (r.status.as_str(), r.count.max(1))).collect();
        assert_eq!(st, [("missed", 2), ("running", 1)]);
        // Nothing is due again until its next time: a second look claims nothing.
        assert!(Schedules::update(&sch.path, |all| Ok(sch.claim_due(all, at))).unwrap().is_empty());
        // Due again while the first is still going: skipped.
        Schedules::update(&sch.path, |all| {
            all.schedules.iter_mut().find(|s| s.id == fresh.id).unwrap().next_run = Some(at - 1.0);
            Ok(())
        })
        .unwrap();
        assert!(Schedules::update(&sch.path, |all| Ok(sch.claim_due(all, at))).unwrap().is_empty());
        let c = Schedules::load(&sch.path).unwrap().get(&fresh.id).unwrap().clone();
        assert_eq!(c.runs.last().unwrap().status, "skipped");
        assert!(sch.claim_now(&fresh.id).is_err(), "already running");
        // A stop with no live program running it marks it stopped at once.
        let running = c.running().unwrap().id.clone();
        Schedules::update(&sch.path, |all| {
            all.runners.clear();
            Ok(())
        })
        .unwrap();
        stop(&sch.path, &fresh.id, &running).unwrap();
        let c = Schedules::load(&sch.path).unwrap().get(&fresh.id).unwrap().clone();
        assert!(c.running().is_none());
    }

    #[test]
    fn a_paused_bots_routines_are_skipped() {
        let t = tempfile::tempdir().unwrap();
        let sch = scheduler(t.path());
        let r = add(&sch.path, "routine");
        let at = now();
        Schedules::update(&sch.path, |all| {
            all.schedules[0].bot = Some("b-1".into());
            all.schedules[0].next_run = Some(at - 1.0);
            Ok(())
        })
        .unwrap();
        let paused = std::collections::HashSet::from(["b-1".to_string()]);
        assert!(Schedules::update(&sch.path, |all| Ok(sch.claim_due_with(all, at, &paused))).unwrap().is_empty());
        let s = Schedules::load(&sch.path).unwrap().get(&r.id).unwrap().clone();
        let last = s.runs.last().unwrap();
        assert_eq!((last.status.as_str(), last.summary.as_deref()), ("skipped", Some("The bot is paused.")));
        assert!(s.next_run.unwrap() > at, "it waits for its next time");
    }

    #[test]
    fn a_run_that_cannot_start_is_recorded_as_failed() {
        let t = tempfile::tempdir().unwrap();
        let sch = scheduler(t.path());
        let s = add(&sch.path, "gone");
        // Its project was deleted after it was made.
        Schedules::update(&sch.path, |all| {
            all.schedules[0].project = Some("p-gone".into());
            Ok(())
        })
        .unwrap();
        let claim = sch.claim_now(&s.id).unwrap();
        let run = claim.run.clone();
        sch.execute(claim);
        let r = Schedules::load(&sch.path).unwrap().get(&s.id).unwrap().runs.last().unwrap().clone();
        assert_eq!(r.id, run);
        assert_eq!(r.status, "failed");
        assert!(r.summary.unwrap().starts_with("It couldn't start"));
    }

    #[test]
    fn the_prompt_says_what_the_run_is() {
        let s = Schedule {
            id: "sch-1".into(),
            name: "Triage".into(),
            description: String::new(),
            instructions: "Sort the issues.".into(),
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
            runs: vec![],
            extra: Default::default(),
        };
        let p = prompt_for(&s, "schedule", 0.0);
        assert!(p.starts_with("[Scheduled run of \"Triage\", Thu 1 Jan, 00:00: it runs every day at 09:00."), "{p}");
        assert!(p.contains("waits until the person allows or declines it"));
        assert!(p.ends_with("Sort the issues."));
    }
}
