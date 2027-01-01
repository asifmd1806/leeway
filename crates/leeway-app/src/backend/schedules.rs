//! Schedules: the scheduler that runs them in this program, the Schedules page's commands, and recommending a schedule.

use super::*;

impl Backend {
    /// Start running scheduled sessions in this program (once). `kind` is `app` or `serve`.
    pub fn start_scheduler(&self, kind: &str) {
        self.scheduler_as(kind).start();
        // This program is the app: it carries work between bots on different computers.
        crate::bot_post::start(
            self.hosts.clone(),
            self.on_host.clone(),
            self.registry.clone(),
            self.pool.thread_host(),
        );
    }

    /// Scheduled runs this program is running now.
    pub fn scheduled_runs_here(&self) -> usize {
        self.scheduler.get().map_or(0, |s| s.runs_running())
    }

    /// Start no more scheduled runs here; those running go on (a daemon a newer build took over from).
    pub fn stop_starting_runs(&self) {
        if let Some(s) = self.scheduler.get() {
            s.stop_claiming();
        }
    }

    /// This program's scheduler, made as `kind` the first time; it reaches SSH hosts through the app's connections.
    pub(super) fn scheduler_as(&self, kind: &str) -> Arc<Scheduler> {
        self.scheduler
            .get_or_init(|| {
                let s = Scheduler::new(self.registry.clone(), self.sink.clone(), kind);
                s.reach_hosts(crate::host_runs::HostRuns::new(self.hosts.clone(), self.on_host.clone()));
                s.wake_through(self.pool.thread_host());
                s
            })
            .clone()
    }

    pub(super) fn scheduler(&self) -> Arc<Scheduler> {
        self.scheduler_as("app")
    }

    /// A schedule suggested from the person's recent chats (see [`crate::recommend`]), for the new-schedule dialog
    /// to open with; nothing is created. `{"suggestion": null}` when the model saw nothing worth scheduling. The call
    /// goes to the fast tier's model when there is one, else to the model new sessions use.
    pub(super) fn recommend_schedule(&self, space: Option<&str>) -> Res<Value> {
        let projects = Projects::load(&project::default_path()).map_err(err)?;
        let spaces = leeway_core::space::Spaces::load(&leeway_core::space::default_path()).map_err(err)?;
        if let Some(id) = space {
            self.load_space(id)?;
        }
        let chats = crate::recommend::recent_chats(&Session::root(), &projects, &spaces, space);
        if chats.is_empty() {
            return Err(if space.is_some() {
                "This Space has no chats to recommend from yet."
            } else {
                "There are no chats to recommend from yet."
            }
            .into());
        }
        let existing = Schedules::load(&sched::default_path()).map_err(|e| format!("{e:#}"))?.schedules;
        let s = DesktopSettings::load(&home());
        let cwd = s.last_workdir.clone().unwrap_or_else(|| PathBuf::from("."));
        let cfg = self.new_config(&s, &cwd).map_err(err)?;
        let probe = (self.registry)(&cfg, &cwd, Use::Probe).map_err(err)?;
        let ask = |cfg: &Config| -> Res<Option<crate::recommend::Suggestion>> {
            let provider = probe.provider(cfg).map_err(|e| format!("{e:#}"))?;
            crate::recommend::recommend(provider.as_ref(), cfg, &chats, &spaces, &existing)
                .map(|(s, _)| s)
                .map_err(|e| e.to_string())
        };
        // The cheapest selected model first; the usual one if there is none or it fails.
        let fast = leeway_core::suggest::choose(&cfg, &probe).map(|c| leeway_core::catalog::subagent_config(&cfg, &c));
        let found = match fast.map(|f| ask(&f)) {
            Some(Ok(s)) => s,
            _ => ask(&cfg)?,
        };
        Ok(json!({"suggestion": found, "chats": chats.len()}))
    }

    /// The Scheduled page's actions: `list`, `create`, `edit`, `remove`, `pause`, `resume`, `run_now`, `stop`,
    /// `answer` (allow or decline the tool call a run is waiting on), `preview` (the next runs of a recurrence
    /// being edited, before its `ends` if given, as Unix seconds), `upcoming_week` (read-only due dates) and `recommend` (a schedule suggested from recent chats; nothing is made).
    pub fn schedules(&self, action: &str, args: Value) -> Res<Value> {
        let path = sched::default_path();
        let e = |e: anyhow::Error| format!("{e:#}");
        let key = || -> Res<String> {
            args.get("key")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
                .ok_or_else(|| format!("{action} needs key"))
        };
        let draft = || -> Res<sched::Draft> {
            serde_json::from_value(args.get("draft").cloned().unwrap_or(json!({})))
                .map_err(|e| format!("bad schedule: {e}"))
        };
        let row = |s: &sched::Schedule| serde_json::to_value(ScheduleRow::of(s)).map_err(err);
        let changed = |v: Res<Value>| {
            if v.is_ok() {
                (self.sink)(json!({"kind": "schedules"}));
            }
            v
        };
        match action {
            "list" => {
                let all = Schedules::load(&path).map_err(e)?;
                let rows: Vec<ScheduleRow> = all.schedules.iter().map(ScheduleRow::of).collect();
                let runners: Vec<&sched::Runner> = all.live_runners();
                Ok(
                    json!({"schedules": rows, "runners": runners, "timezone": sched::system_timezone(), "now": leeway_core::util::now()}),
                )
            }
            "create" => changed(row(
                &Schedules::update(&path, |all| all.create(draft().map_err(anyhow::Error::msg)?)).map_err(e)?
            )),
            "edit" => changed(row(&Schedules::update(&path, |all| {
                all.edit(&key().map_err(anyhow::Error::msg)?, draft().map_err(anyhow::Error::msg)?)
            })
            .map_err(e)?)),
            "pause" | "resume" => {
                let d = sched::Draft { paused: Some(action == "pause"), ..sched::Draft::default() };
                changed(row(
                    &Schedules::update(&path, |all| all.edit(&key().map_err(anyhow::Error::msg)?, d)).map_err(e)?
                ))
            }
            "remove" => changed(row(
                &Schedules::update(&path, |all| all.remove(&key().map_err(anyhow::Error::msg)?)).map_err(e)?
            )),
            "run_now" => changed(Ok(json!({"run": self.scheduler().run_now(&key()?).map_err(e)?}))),
            "stop" => {
                let run = args.get("run").and_then(Value::as_str).ok_or("stop needs run")?;
                self.scheduler().stop(&key()?, run).map_err(e)?;
                changed(Ok(json!({})))
            }
            "answer" => {
                let run = args.get("run").and_then(Value::as_str).ok_or("answer needs run")?;
                let allow = args.get("allow").and_then(Value::as_bool).ok_or("answer needs allow")?;
                crate::scheduler::answer(&path, &key()?, run, allow).map_err(e)?;
                changed(Ok(json!({})))
            }
            "preview" => {
                let when: sched::Recurrence = serde_json::from_value(args.get("when").cloned().unwrap_or(Value::Null))
                    .map_err(|e| format!("bad recurrence: {e}"))?;
                let when = when.normalized().map_err(e)?;
                let tz = jiff::tz::TimeZone::system();
                let ends = match args.get("ends").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()) {
                    Some(t) => Some(sched::parse_end(t, &tz).map_err(e)?),
                    None => None,
                };
                let mut at = leeway_core::util::now();
                let mut next = vec![];
                while next.len() < 3 {
                    let Some(n) = when.next_after(&tz, at).filter(|n| ends.is_none_or(|e| *n <= e)) else { break };
                    next.push(n);
                    at = n;
                }
                Ok(json!({"describe": when.describe(), "next": next, "ends": ends}))
            }
            "upcoming_week" => {
                let offset = match args.get("offset") {
                    None => 0,
                    Some(v) => v.as_u64().filter(|n| *n <= sched::MAX_CALENDAR_WEEKS as u64).ok_or_else(|| {
                        format!("calendar week offset must be between 0 and {}", sched::MAX_CALENDAR_WEEKS)
                    })? as u32,
                };
                let all = Schedules::load(&path).map_err(e)?;
                let week = sched::upcoming_week(
                    &all.schedules,
                    &crate::scheduler::paused_bots(),
                    leeway_core::util::now(),
                    &jiff::tz::TimeZone::system(),
                    offset,
                )
                .map_err(e)?;
                serde_json::to_value(week).map_err(err)
            }
            "recommend" => {
                if args.get("project").and_then(Value::as_str).is_some_and(|p| !p.is_empty()) {
                    return Err("schedule recommendations use a Space, not a legacy project".into());
                }
                let space = args.get("space").and_then(Value::as_str).filter(|p| !p.is_empty());
                self.recommend_schedule(space)
            }
            other => Err(format!("unknown schedules action {other}")),
        }
    }
}
