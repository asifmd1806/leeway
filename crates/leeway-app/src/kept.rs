//! "Keep running when this computer is off": the routines of a bot on an SSH host, run by the host by itself.
//!
//! A bot on a host normally runs its routines as any host project does (see [`crate::host_runs`]): this computer's
//! scheduler says when one is due and has the host run it, so both computers must be on. With `keep_running` set on
//! the bot, the host keeps copies of the bot's routines in `~/.leeway/kept-routines.json` there and its relay runs
//! them with its own scheduler, on the settings and model keys this computer handed it, which it keeps in memory only.
//!
//! So the relay that holds them keeps running after the app disconnects (see [`stay`]). One relay runs them at a
//! time: the last one handed the routines notes itself in `~/.leeway/kept-runner`, and an older one stops claiming
//! runs, finishes the ones it has, and ends. Restarting the host loses the keys, so its routines wait until the app
//! connects again.
//!
//! This computer keeps the routines themselves, as for any schedule: the app hands the host every change
//! ([`HostRuns::sync_kept`](crate::host_runs::HostRuns::sync_kept)), and copies the host's runs back into its own
//! `schedules.json` while connected, so they show in the app, and a run waiting on the person shows in Waiting on you
//! once the app connects again. Its answer and Stop go back to the host. This computer's scheduler leaves the routines
//! alone (see [`crate::scheduler`]).

use crate::backend::Backend;
use crate::scheduler::{self, Scheduler};
use crate::schedules::{Schedule, Schedules};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// The marker a run copied from a host carries as its runner here: `host:KEY`. Such a run is the host's to settle.
pub const HOST_RUNNER: &str = "host:";

/// The host's copies of its kept routines.
pub fn path() -> PathBuf {
    leeway_core::config::home().join("kept-routines.json")
}

/// The relay that runs them: its process id.
fn owner_path() -> PathBuf {
    leeway_core::config::home().join("kept-runner")
}

fn owner() -> Option<u32> {
    std::fs::read_to_string(owner_path()).ok()?.trim().parse().ok()
}

/// This relay runs the kept routines from now on.
fn take_over() -> anyhow::Result<()> {
    let p = owner_path();
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(p, std::process::id().to_string())?;
    Ok(())
}

fn is_owner() -> bool {
    owner() == Some(std::process::id())
}

/// Whether any kept routine is left to run.
fn any_kept() -> bool {
    Schedules::load(&path()).is_ok_and(|all| all.schedules.iter().any(|s| !s.paused))
}

/// The relay's scheduler for the kept routines; started when the first routines are handed to it.
fn kept_scheduler(backend: &Backend) -> &'static Arc<Scheduler> {
    static KEPT: OnceLock<Arc<Scheduler>> = OnceLock::new();
    KEPT.get_or_init(|| {
        let s = Scheduler::at_path(backend.base_registry(), backend.event_sink(), "kept", path());
        s.wake_through(backend.thread_host());
        s.claim_only_if(Arc::new(is_owner));
        s
    })
}

/// After the relay's input ended and its turns finished: while it is the relay that runs kept routines and some are
/// left, keep going, so they run while the app's computer is off. Ends once another relay took over (when the app
/// connected again) or none are left, and the runs it has under way have finished.
pub fn stay(backend: &Backend) {
    if KEPT_STARTED.get().is_none() {
        return;
    }
    let sch = kept_scheduler(backend);
    loop {
        let keep = is_owner() && any_kept();
        if !keep && sch.active() == 0 {
            return;
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

/// Set once the relay was handed kept routines.
static KEPT_STARTED: OnceLock<()> = OnceLock::new();

/// The relay side:
///
/// * `kept_set {bot, routines}`: the routines of host bot `bot` that this host runs by itself, in place of what it
///   had for that bot (an empty list: none). Each keeps its runs and next time while its times are unchanged. The
///   relay takes over running them.
/// * `kept_runs {}`: each kept routine's `id`, `next_run` and `runs`.
/// * `kept_answer {schedule, run, allow}`: answer the tool call a run waits on.
/// * `kept_stop {schedule, run}`: stop a run.
pub(crate) fn serve(backend: &Backend, cmd: &str, args: &Value) -> Result<Value, String> {
    let e = |e: anyhow::Error| format!("{e:#}");
    let s = |k: &str| -> Result<String, String> {
        args.get(k).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("{cmd} needs {k}"))
    };
    match cmd {
        "kept_set" => {
            let bot = s("bot")?;
            let routines: Vec<Schedule> = serde_json::from_value(args.get("routines").cloned().unwrap_or(json!([])))
                .map_err(|e| format!("bad routines: {e}"))?;
            Schedules::update(&path(), |all| {
                set(all, &bot, routines, leeway_core::util::now());
                Ok(())
            })
            .map_err(e)?;
            if any_kept() {
                take_over().map_err(e)?;
                let _ = KEPT_STARTED.set(());
                kept_scheduler(backend).start();
            }
            Ok(json!(true))
        }
        "kept_runs" => {
            let all = Schedules::load(&path()).map_err(e)?;
            Ok(Value::Array(
                all.schedules
                    .iter()
                    .map(|s| json!({"id": s.id, "next_run": s.next_run, "paused": s.paused, "runs": s.runs}))
                    .collect(),
            ))
        }
        "kept_answer" => {
            let allow = args["allow"].as_bool().unwrap_or(false);
            scheduler::answer(&path(), &s("schedule")?, &s("run")?, allow).map_err(e)?;
            Ok(json!(true))
        }
        "kept_stop" => {
            if KEPT_STARTED.get().is_some() {
                kept_scheduler(backend).stop(&s("schedule")?, &s("run")?).map_err(e)?;
            } else {
                scheduler::stop(&path(), &s("schedule")?, &s("run")?).map_err(e)?;
            }
            Ok(json!(true))
        }
        other => Err(format!("unknown command {other:?}")),
    }
}

/// Put `routines` in place of bot `bot`'s in `all`. A routine whose times are unchanged keeps its next time and its
/// runs; a new or changed one gets its next time from `now`.
pub(crate) fn set(all: &mut Schedules, bot: &str, routines: Vec<Schedule>, now: f64) {
    let mut old: Vec<Schedule> = Vec::new();
    all.schedules.retain(|s| {
        if s.bot.as_deref() == Some(bot) {
            old.push(s.clone());
            false
        } else {
            true
        }
    });
    for mut r in routines {
        r.bot = Some(bot.to_string());
        r.runs.clear();
        let before = old.iter().find(|o| o.id == r.id);
        let same_times = before.is_some_and(|o| o.when == r.when && o.timezone == r.timezone && o.paused == r.paused);
        r.next_run = match before {
            Some(o) if same_times && o.next_run.is_some() => o.next_run,
            _ => r.next_after(now),
        };
        if let Some(o) = before {
            r.runs = o.runs.clone();
        }
        all.schedules.push(r);
    }
}

/// Copy host `key`'s kept runs (`kept`, as `kept_runs` gives them) into this computer's `all`: each routine's next
/// time, and its runs by id, marked as the host's. Returns whether anything changed.
pub(crate) fn merge(all: &mut Schedules, key: &str, kept: &Value) -> bool {
    let mut changed = false;
    for k in kept.as_array().into_iter().flatten() {
        let Some(id) = k["id"].as_str() else { continue };
        let Some(s) = all.schedules.iter_mut().find(|s| s.id == id) else { continue };
        let next: Option<f64> = k["next_run"].as_f64();
        if !s.paused && s.next_run != next {
            s.next_run = next;
            changed = true;
        }
        let runs: Vec<crate::schedules::Run> = serde_json::from_value(k["runs"].clone()).unwrap_or_default();
        for mut r in runs {
            r.runner = Some(format!("{HOST_RUNNER}{key}"));
            match s.runs.iter_mut().find(|x| x.id == r.id) {
                Some(x) => {
                    // An answer given here and not yet seen there stays.
                    if x.answer.is_some() && r.waiting.is_some() {
                        r.answer = x.answer.clone();
                    }
                    if *x != r {
                        *x = r;
                        changed = true;
                    }
                }
                None => {
                    s.push_run(r);
                    changed = true;
                }
            }
        }
        s.runs.sort_by(|a, b| a.started.total_cmp(&b.started));
    }
    changed
}

/// The host a run copied from one is the host's (see [`HOST_RUNNER`]): its key.
pub fn run_host(runner: Option<&str>) -> Option<&str> {
    runner?.strip_prefix(HOST_RUNNER)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn routine(id: &str, bot: &str) -> Schedule {
        serde_json::from_value(json!({"id": id, "name": id, "instructions": "x", "bot": bot, "project": bot,
            "when": {"every": "daily", "times": ["3:00"]}, "created": 0.0, "updated": 0.0}))
        .unwrap()
    }

    #[test]
    fn a_bots_routines_are_put_in_place_and_keep_their_runs() {
        let mut all = Schedules::default();
        set(&mut all, "b1", vec![routine("r1", "b1"), routine("r2", "b1")], 1000.0);
        set(&mut all, "b2", vec![routine("r3", "b2")], 1000.0);
        assert_eq!(all.schedules.len(), 3);
        let next = all.get("r1").unwrap().next_run;
        assert!(next.is_some_and(|n| n > 1000.0));
        all.schedules[0].runs.push(crate::schedules::Run { id: "run-1".into(), status: "done".into(), ..Default::default() });
        // r2 is gone, r1 stays as it was: same next time, same runs.
        set(&mut all, "b1", vec![routine("r1", "b1")], 5000.0);
        let r1 = all.get("r1").unwrap();
        assert_eq!((r1.next_run, r1.runs.len()), (next, 1));
        assert!(all.get("r2").is_none() && all.get("r3").is_some());
        set(&mut all, "b1", vec![], 5000.0);
        assert_eq!(all.schedules.len(), 1);
    }

    #[test]
    fn host_runs_are_copied_here_by_id() {
        let mut all = Schedules::default();
        all.schedules.push(routine("r1", "b-here"));
        let kept = json!([{"id": "r1", "next_run": 9000.0, "runs": [
            {"id": "run-1", "status": "running", "started": 10.0, "due": 10.0, "trigger": "schedule",
             "waiting": {"tool": "bash", "what": "rm", "since": 11.0}}
        ]}, {"id": "not-here", "runs": []}]);
        assert!(merge(&mut all, "gpu", &kept));
        let s = all.get("r1").unwrap();
        assert_eq!(s.next_run, Some(9000.0));
        assert_eq!(run_host(s.runs[0].runner.as_deref()), Some("gpu"));
        assert!(s.runs[0].waiting.is_some());
        // An answer given here stays until the host has taken it.
        all.schedules[0].runs[0].answer = Some("allow".into());
        merge(&mut all, "gpu", &kept);
        assert_eq!(all.get("r1").unwrap().runs[0].answer.as_deref(), Some("allow"));
        assert!(!merge(&mut all, "gpu", &kept), "nothing new");
    }
}
