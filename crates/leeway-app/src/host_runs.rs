//! Scheduled runs of a project on an SSH host. The schedule stays on this computer, in `schedules.json`, and this
//! computer's scheduler decides when it is due, as for any schedule (see [`crate::scheduler`]). The run itself
//! happens on the host, through its relay: the relay gets this computer's settings, model keys and spend limits (in
//! memory), the host's copy of the project is brought in step, and the relay runs the session there, where its
//! transcript stays. The host never starts a run by itself and keeps no model key.
//!
//! So a run needs both computers: one due while this computer is off, or while no Leeway program runs here, is
//! missed as usual; one due while the host isn't connected is recorded as missed too. A tool call the run waits on
//! the person for is mirrored here, so it is answered in the app as for any scheduled run, and Stop reaches the host.
//!
//! The relay's side ([`serve`]) keeps the runs it was handed in `relay-runs.json` in its Leeway folder, a file only
//! the relay reads: its schedules are paused copies that hold their runs, so nothing there runs them again.

use crate::backend::on_host::{reachable_markets, settings_for_host, sync_projects, their_project};
use crate::backend::{Backend, Sink};
use crate::onhost::OnHost;
use crate::remote::{Hosts, Relay};
use crate::scheduler::{self, Scheduler};
use crate::schedules::{Schedule, Schedules, Waiting};
use crate::settings::KeyStore;
use leeway_core::project::{Folder, Project};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// How long a host that is connecting may take before a run due on it is missed.
const CONNECT_WAIT: Duration = Duration::from_secs(60);
/// How often a run on a host is looked at.
const POLL: Duration = Duration::from_millis(700);
/// How long one look may take.
const CALL: Duration = Duration::from_secs(20);
/// How long starting a run there may take: the settings, the project and its plugins come first.
const START: Duration = Duration::from_secs(120);

/// How a run on a host ended, to record on the run.
pub struct Ended {
    pub status: String,
    pub summary: Option<String>,
    pub cost: Option<f64>,
}

impl Ended {
    fn new(status: &str, summary: impl Into<String>) -> Ended {
        Ended {
            status: status.into(),
            summary: Some(summary.into()),
            cost: None,
        }
    }
}

/// One claimed run of a schedule whose project is on a host.
pub struct HostRun<'a> {
    /// The scheduler's `schedules.json`, where the run is recorded.
    pub path: &'a Path,
    pub schedule: &'a Schedule,
    pub run: &'a str,
    pub due: f64,
    pub trigger: &'a str,
    pub project: &'a Project,
    /// Set when the person stops the run.
    pub cancel: &'a AtomicBool,
    pub sink: &'a Sink,
}

/// The hosts a scheduler reaches: the app's own connections, or, in a program without them (the background
/// scheduler, the CLI), its own, made when a run needs one.
pub struct HostRuns {
    hosts: Hosts,
    on_host: Arc<OnHost>,
    /// The connections are this program's own, so a run may start one; the app's connect as the person set them.
    own: bool,
    /// What each host was last handed of its bots' kept routines: the relay's serial and the routines, as text.
    kept: std::sync::Mutex<std::collections::HashMap<String, (u64, String)>>,
}

impl HostRuns {
    /// Runs through `hosts`, the app's connections; sessions seen are noted in `on_host`, so the app opens them on
    /// their host.
    pub fn new(hosts: Hosts, on_host: Arc<OnHost>) -> Arc<HostRuns> {
        Arc::new(HostRuns {
            hosts,
            on_host,
            own: false,
            kept: Default::default(),
        })
    }

    /// Connections of this program's own, each started when a run first needs it.
    pub fn own() -> Arc<HostRuns> {
        let hosts = Hosts::new(Arc::new(|_| {}));
        hosts.start(&[]);
        Arc::new(HostRuns {
            hosts,
            on_host: Arc::new(OnHost::default()),
            own: true,
            kept: Default::default(),
        })
    }

    /// Host `target`'s relay: at once when it is connected, after a wait while it is connecting, else none.
    fn relay(&self, target: &str, cancel: &AtomicBool) -> Option<Arc<Relay>> {
        use crate::remote::Connection;
        if let Some(r) = self.hosts.relay(target) {
            return Some(r);
        }
        if self.own {
            self.hosts.sync(&[target.to_string()]);
        }
        let end = Instant::now() + CONNECT_WAIT;
        while Instant::now() < end && !cancel.load(Ordering::SeqCst) {
            if let Some(r) = self.hosts.relay(target) {
                return Some(r);
            }
            if self.hosts.status(target).connection != Connection::Connecting {
                break;
            }
            std::thread::sleep(POLL);
        }
        self.hosts.relay(target)
    }

    /// Run `r` on its project's host and wait for it to end.
    pub fn run(&self, r: HostRun) -> Ended {
        let Folder::Ssh { host, .. } = &r.project.workdir else {
            return Ended::new("failed", "Its project isn't on another computer.");
        };
        let key = crate::remote::key(host);
        let Some(relay) = self.relay(host, r.cancel) else {
            if r.cancel.load(Ordering::SeqCst) {
                return Ended::new("stopped", "Stopped.");
            }
            return if r.trigger == "manual" {
                Ended::new("failed", format!("{host} isn't connected."))
            } else {
                Ended::new(
                    "missed",
                    format!("{host} wasn't connected when it was due."),
                )
            };
        };
        match self.start(&r, &key, &relay) {
            Ok(()) => self.follow(&r, &key, host, &relay),
            Err(e) => Ended::new("failed", format!("It couldn't start on {host}: {e}")),
        }
    }

    /// Hand the host the settings and the project, and start the run there.
    fn start(&self, r: &HostRun, key: &str, relay: &Relay) -> Result<(), String> {
        let keys = KeyStore::load(&leeway_core::config::home());
        relay.call("use_settings", settings_for_host(keys.keys())?, CALL)?;
        for problem in sync_projects(
            &self.on_host,
            key,
            relay,
            std::slice::from_ref(r.project),
            &reachable_markets(),
        ) {
            tracing::warn!(target: "scheduler", "{key}: {problem}");
        }
        let theirs = their_project(&self.on_host, key, relay, r.project)?;
        let mut schedule = r.schedule.clone();
        // A bot's routine runs as a thread of the host copy's chat.
        if schedule.bot.is_some() {
            schedule.bot = Some(theirs.clone());
        }
        schedule.project = Some(theirs);
        schedule.runs.clear();
        relay.call(
            "scheduled_start",
            json!({"schedule": schedule, "run": r.run, "due": r.due, "trigger": r.trigger}),
            START,
        )?;
        Ok(())
    }

    /// Follow the run on the host until it ends: its session and the tool call it waits on are mirrored on the run
    /// here, and the person's answer and Stop go there.
    fn follow(&self, r: &HostRun, key: &str, host: &str, relay: &Relay) -> Ended {
        let which = json!({"schedule": r.schedule.id, "run": r.run});
        let tell = |status: &str| {
            (r.sink)(json!({"kind": "schedules", "schedule": r.schedule.id, "status": status}))
        };
        let mut asked_stop = false;
        let mut session: Option<String> = None;
        let mut waiting: Option<Waiting> = None;
        let mut failures = 0;
        loop {
            std::thread::sleep(POLL);
            if r.cancel.load(Ordering::SeqCst) && !asked_stop {
                asked_stop = relay.call("scheduled_stop", which.clone(), CALL).is_ok();
            }
            if waiting.is_some() {
                if let Some(allow) = take_answer(r) {
                    let mut args = which.clone();
                    args["allow"] = allow.into();
                    let _ = relay.call("scheduled_answer", args, CALL);
                }
            }
            let st = match relay.call("scheduled_status", which.clone(), CALL) {
                Ok(v) => {
                    failures = 0;
                    v
                }
                Err(e) => {
                    failures += 1;
                    if !relay.is_alive() {
                        return Ended::new(
                            "failed",
                            format!("The connection to {host} was lost during the run."),
                        );
                    }
                    if failures >= 10 {
                        return Ended::new("failed", e);
                    }
                    continue;
                }
            };
            if let Some(sid) = st["session"]
                .as_str()
                .filter(|s| session.as_deref() != Some(*s))
            {
                session = Some(sid.to_string());
                self.on_host.note_session(sid, key);
                record(r, |run| run.session = Some(sid.to_string()));
                (r.sink)(
                    json!({"kind": "schedules", "schedule": r.schedule.id, "session": sid, "status": "running"}),
                );
            }
            let now_waiting: Option<Waiting> = serde_json::from_value(st["waiting"].clone()).ok();
            if now_waiting != waiting {
                waiting = now_waiting;
                let w = waiting.clone();
                record(r, |run| {
                    run.waiting = w;
                    run.answer = None;
                });
                tell("running");
            }
            let status = st["status"].as_str().unwrap_or("running");
            if status != "running" {
                return Ended {
                    status: status.to_string(),
                    summary: st["summary"].as_str().map(str::to_string),
                    cost: st["cost"].as_f64(),
                };
            }
        }
    }
}

impl HostRuns {
    /// Keep the hosts' copies of their bots' kept routines (see [`crate::kept`]) in step with `path`, this computer's
    /// schedules, and copy the hosts' runs of them back into it. Only the app's own connections, and only the hosts
    /// connected now, are looked at. Returns whether `path` changed.
    pub fn sync_kept(&self, path: &Path) -> bool {
        if self.own {
            return false;
        }
        let store = leeway_core::project::Projects::load(&leeway_core::project::default_path()).unwrap_or_default();
        let mut by_host: std::collections::BTreeMap<String, Vec<(Project, leeway_core::bot::Bot)>> = Default::default();
        for p in store.projects.iter().filter(|p| p.is_bot()) {
            if let Some(key) = p.workdir.machine() {
                by_host.entry(key).or_default().push((p.clone(), leeway_core::bot::Bot::load(p).unwrap_or_default()));
            }
        }
        let mut changed = false;
        for (key, bots) in by_host {
            let Some(relay) = self.hosts.relay(&key) else { continue };
            match self.sync_kept_on(&key, &relay, &bots, path) {
                Ok(c) => changed |= c,
                Err(e) => tracing::warn!(target: "scheduler", "{key}: kept routines: {e}"),
            }
        }
        changed
    }

    fn sync_kept_on(
        &self,
        key: &str,
        relay: &Relay,
        bots: &[(Project, leeway_core::bot::Bot)],
        path: &Path,
    ) -> Result<bool, String> {
        let all = Schedules::load(path).map_err(|e| format!("{e:#}"))?;
        let mut want: Vec<(String, Vec<Schedule>)> = Vec::new();
        for (p, b) in bots {
            let theirs = their_project(&self.on_host, key, relay, p)?;
            let routines = if b.keep_running {
                all.schedules
                    .iter()
                    .filter(|s| s.bot.as_deref() == Some(p.id.as_str()))
                    .map(|s| Schedule {
                        project: Some(theirs.clone()),
                        bot: Some(theirs.clone()),
                        next_run: None,
                        runs: vec![],
                        ..s.clone()
                    })
                    .collect()
            } else {
                vec![]
            };
            want.push((theirs, routines));
        }
        let text = serde_json::to_string(&want).unwrap_or_default();
        let handed = self.kept.lock().unwrap_or_else(|e| e.into_inner()).get(key).cloned();
        if handed != Some((relay.serial, text.clone())) {
            let keys = KeyStore::load(&leeway_core::config::home());
            relay.call("use_settings", settings_for_host(keys.keys())?, CALL)?;
            for (theirs, routines) in &want {
                relay.call("kept_set", json!({"bot": theirs, "routines": routines}), CALL)?;
            }
            self.kept.lock().unwrap_or_else(|e| e.into_inner()).insert(key.to_string(), (relay.serial, text));
        }
        if !bots.iter().any(|(_, b)| b.keep_running) {
            return Ok(false);
        }
        let kept = relay.call("kept_runs", json!({}), CALL)?;
        // The runs' sessions are the host's, so the app opens them there.
        for k in kept.as_array().into_iter().flatten() {
            for r in k["runs"].as_array().into_iter().flatten() {
                if let Some(sid) = r["session"].as_str() {
                    self.on_host.note_session(sid, key);
                }
            }
        }
        Schedules::update(path, |all| Ok(crate::kept::merge(all, key, &kept))).map_err(|e| format!("{e:#}"))
    }
}

/// Change run `r`'s record here, if it is still there.
fn record(r: &HostRun, f: impl FnOnce(&mut crate::schedules::Run)) {
    let _ = Schedules::update(r.path, |all| {
        if let Some(run) = all
            .schedules
            .iter_mut()
            .find(|s| s.id == r.schedule.id)
            .and_then(|s| s.run_mut(r.run))
        {
            f(run);
        }
        Ok(())
    });
}

/// The person's answer to the tool call run `r` waits on, taken off the run: true to allow.
fn take_answer(r: &HostRun) -> Option<bool> {
    let mut answer = None;
    record(r, |run| {
        answer = run.answer.take().map(|a| a == "allow");
    });
    answer
}

/// The relay's scheduler for the runs it is handed: never started, so it runs nothing by itself.
fn relay_scheduler(backend: &Backend) -> &'static Arc<Scheduler> {
    static RUNS: OnceLock<Arc<Scheduler>> = OnceLock::new();
    RUNS.get_or_init(|| {
        let s = Scheduler::at_path(
            backend.base_registry(),
            backend.event_sink(),
            "relay",
            leeway_core::config::home().join("relay-runs.json"),
        );
        s.wake_through(backend.thread_host());
        s
    })
}

/// The relay side: `scheduled_start {schedule, run, due, trigger}` runs a schedule another computer keeps as run
/// `run`; `scheduled_status {schedule, run}` says how it stands (`status`, `session`, `summary`, `cost`, `waiting`);
/// `scheduled_answer {schedule, run, allow}` answers the tool call it waits on; `scheduled_stop {schedule, run}`
/// stops it.
pub(crate) fn serve(backend: &Backend, cmd: &str, args: &Value) -> Result<Value, String> {
    let e = |e: anyhow::Error| format!("{e:#}");
    let s = |k: &str| -> Result<String, String> {
        args.get(k)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("{cmd} needs {k}"))
    };
    let sch = relay_scheduler(backend);
    match cmd {
        "scheduled_start" => {
            let schedule: Schedule = serde_json::from_value(args["schedule"].clone())
                .map_err(|e| format!("bad schedule: {e}"))?;
            let due = args["due"].as_f64().unwrap_or_else(leeway_core::util::now);
            sch.run_given(schedule, &s("run")?, due, &s("trigger")?)
                .map_err(e)?;
            Ok(json!(true))
        }
        "scheduled_status" => {
            let (schedule, run) = (s("schedule")?, s("run")?);
            let all = Schedules::load(sch.path()).map_err(e)?;
            let r = all
                .get(&schedule)
                .and_then(|x| x.runs.iter().rev().find(|r| r.id == run))
                .ok_or("no such run here")?;
            Ok(json!({
                "status": r.status,
                "session": r.session,
                "summary": r.summary,
                "cost": r.cost,
                "waiting": r.waiting,
            }))
        }
        "scheduled_answer" => {
            let allow = args["allow"].as_bool().unwrap_or(false);
            scheduler::answer(sch.path(), &s("schedule")?, &s("run")?, allow).map_err(e)?;
            Ok(json!(true))
        }
        "scheduled_stop" => {
            sch.stop(&s("schedule")?, &s("run")?).map_err(e)?;
            Ok(json!(true))
        }
        other => Err(format!("unknown command {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_due_while_its_host_is_away_is_missed() {
        let tmp = tempfile::tempdir().unwrap();
        let runs = HostRuns::new(Hosts::new(Arc::new(|_| {})), Arc::new(OnHost::default()));
        let project: Project = serde_json::from_value(json!({"id": "p", "name": "Remote",
            "workdir": {"kind": "ssh", "host": "away", "path": "/work"}, "created": 0.0, "updated": 0.0}))
        .unwrap();
        let schedule: Schedule =
            serde_json::from_value(json!({"id": "s", "name": "Nightly", "instructions": "x",
            "when": {"every": "daily", "times": ["3:00"]}, "created": 0.0, "updated": 0.0}))
            .unwrap();
        let sink: Sink = Arc::new(|_| {});
        let cancel = AtomicBool::new(false);
        let run = |trigger: &str| {
            runs.run(HostRun {
                path: &tmp.path().join("schedules.json"),
                schedule: &schedule,
                run: "run-1",
                due: 0.0,
                trigger,
                project: &project,
                cancel: &cancel,
                sink: &sink,
            })
        };
        let end = run("schedule");
        assert_eq!(end.status, "missed");
        assert_eq!(
            end.summary.as_deref(),
            Some("away wasn't connected when it was due.")
        );
        // Run now says so at once.
        let end = run("manual");
        assert_eq!(
            (end.status.as_str(), end.summary.as_deref()),
            ("failed", Some("away isn't connected."))
        );
    }
}
