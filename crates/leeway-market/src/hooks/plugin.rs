//! Running a set of hooks at each of Leeway's moments.

use super::*;

impl PluginHooks {
    fn rules_for<'a>(&'a self, event: &'a str, subject: &'a str) -> impl Iterator<Item = &'a HookRule> + 'a {
        // Matchers are ignored on these events, and every model-switch hook runs when the model's name isn't one
        // `canonical_model` knows.
        let any = matches!(event, "UserPromptSubmit" | "Stop")
            || (matches!(event, "PreModelSwitch" | "PostModelSwitch") && canonical_model(subject).is_none());
        let subject = match event {
            "PreModelSwitch" | "PostModelSwitch" => canonical_model(subject).unwrap_or_default(),
            _ => subject.to_string(),
        };
        self.rules
            .iter()
            .filter(move |r| r.event == event && (any || matches_on(event, r.matcher.as_deref(), &subject)))
    }

    /// Where these hooks are set, as logs show it: `config.json`, or `plugin@version`.
    pub fn source(&self) -> String {
        if self.label == CONFIG_LABEL {
            return "config.json".into();
        }
        let id = self.label.strip_prefix("plugin ").unwrap_or(&self.label);
        let name = id.split('@').next().unwrap_or(id);
        format!("{name}@{}", self.version.as_deref().unwrap_or("unversioned"))
    }

    /// How a question these hooks ask is labelled for the person.
    pub fn ask_label(&self) -> String {
        if self.label == CONFIG_LABEL {
            return "[settings]".into();
        }
        let id = self.label.strip_prefix("plugin ").unwrap_or(&self.label);
        format!("[plugin:{}]", id.split('@').next().unwrap_or(id))
    }

    /// The JSON every event sends: each key is always there, `null` where the value is unknown or doesn't apply.
    pub fn payload(
        &self,
        event: &str,
        session: &str,
        cwd: &Path,
        info: &HookInfo,
        tool: Option<ToolPart<'_>>,
    ) -> Value {
        let (mut tool_name, mut tool_input, mut tool_use_id) = (Value::Null, Value::Null, Value::Null);
        let (mut tool_response, mut error, mut duration_ms) = (Value::Null, Value::Null, Value::Null);
        // The effort level, on the events of a turn's work.
        let effort = match (&info.effort, event) {
            (
                Some(level),
                "PreToolUse" | "PostToolUse" | "PostToolUseFailure" | "PermissionRequest" | "PermissionDenied" | "Stop"
                | "SubagentStop",
            ) => {
                json!({"level": level})
            }
            _ => Value::Null,
        };
        if let Some(t) = tool {
            tool_name = json!(their_tool_name_in(t.event.tool, t.event.info));
            tool_input = t.event.args.clone();
            tool_use_id = json!(t.event.tool_use_id);
            if let Some(o) = t.outcome {
                let output: String = o.output.chars().take(100_000).collect();
                if o.ok {
                    tool_response = json!({"output": output, "success": true});
                } else {
                    error = json!(output);
                }
                if o.duration_s.is_finite() && o.duration_s >= 0.0 {
                    duration_ms = json!((o.duration_s * 1000.0).round() as u64);
                }
            }
        }
        json!({
            "session_id": session,
            "cwd": cwd,
            "hook_event_name": event,
            "transcript_path": info.transcript_path,
            "permission_mode": permission_mode(info.mode),
            "tool_name": tool_name,
            "mcp_server": info.mcp_tool.as_ref().map(|t| &t.server),
            "mcp_tool": info.mcp_tool.as_ref().map(|t| &t.tool),
            "tool_input": tool_input,
            "tool_use_id": tool_use_id,
            "tool_response": tool_response,
            "error": error,
            "duration_ms": duration_ms,
            "model": info.model,
            "provider": info.provider,
            "context_input_tokens": info.context_input_tokens,
            "cache_creation_input_tokens": info.cache_creation_tokens,
            "tool_call_seq": info.tool_call_seq,
            "agent_id": info.agent_id,
            "agent_type": info.agent_type,
            "effort": effort,
            "leeway_version": leeway_core::hooks::leeway_version(),
            "plugin_version": self.version,
        })
    }

    /// Run every matching hook for `event` at once and merge what they say, in the order they are set. A handler set
    /// more than once runs once; one with `if` runs only when the tool call fits it; `async` and `asyncRewake`
    /// handlers start in the background and the moment goes on without them (see [`PluginHooks::background`]).
    pub fn fire(&self, event: &str, subject: &str, payload: &Value, cwd: &Path, info: &HookInfo) -> HookResponse {
        let (source, ask) = (self.source(), self.ask_label());
        let dir = info.session_dir.as_deref();
        let shown_subject = (!subject.is_empty()
            && !matches!(event, "UserPromptSubmit" | "Stop" | "SessionStart" | "PreCompact" | "PostCompact"))
        .then_some(subject);
        let m = Moment { event, subject: shown_subject, source: &source, ask_label: &ask, dir };
        let mut env: Vec<(String, String)> = vec![];
        if event == "SessionStart" {
            if let Some(d) = dir {
                env.push(("LEEWAY_ENV_FILE".into(), leeway_core::hooks::env_file(d).display().to_string()));
            }
        }
        if let Some(e) = &info.effort {
            env.push(("LEEWAY_EFFORT".into(), e.clone()));
        }
        let tool = payload.get("tool_name").and_then(Value::as_str).unwrap_or("");
        let input = payload.get("tool_input").unwrap_or(&Value::Null);
        let mut chosen: Vec<&HookRule> = vec![];
        for r in self.rules_for(event, subject) {
            if let Some(rule) = &r.handler.if_rule {
                if !IF_EVENTS.contains(&event) || !fits_if(rule, tool, input, cwd) {
                    continue;
                }
            }
            if chosen.iter().any(|c| c.handler.same_as(&r.handler)) {
                continue;
            }
            chosen.push(r);
        }
        let limit = |h: &Handler| self.limit(event, h);
        // Every hook on `Interrupt` is waited for.
        let waits = |r: &&&HookRule| r.handler.background == Background::No || event == "Interrupt";
        for r in chosen.iter().filter(|r| !waits(r)) {
            self.start_background(r, &m, payload, cwd, &env, limit(&r.handler));
        }
        let now: Vec<&HookRule> = chosen.iter().filter(waits).copied().collect();
        if let Some(status) = &info.status {
            for r in &now {
                if let Some(text) = &r.handler.status_message {
                    status.show(Some(text));
                }
            }
        }
        let rans: Vec<Ran> = std::thread::scope(|s| {
            let started: Vec<_> = now
                .iter()
                .map(|r| {
                    let (env, limit) = (&env, limit(&r.handler));
                    s.spawn(move || run_command(&r.handler, payload, cwd, &self.vars, env, Some(limit), None))
                })
                .collect();
            started.into_iter().map(|t| t.join().unwrap_or_default()).collect()
        });
        let mut out = HookResponse::default();
        for (r, ran) in now.iter().zip(rans) {
            let mut resp = respond(&m, &r.handler, &ran);
            for run in &mut resp.runs {
                run.matcher = r.matcher.clone();
            }
            out.merge(resp);
        }
        out
    }

    /// How long `h` may run for `event`. `SessionEnd` hooks share a budget that only config.json's hooks raise.
    pub fn limit(&self, event: &str, h: &Handler) -> f64 {
        if event != "SessionEnd" {
            return h.timeout_for(event);
        }
        let settings_max = (self.label == CONFIG_LABEL)
            .then(|| {
                self.rules
                    .iter()
                    .filter(|r| r.event == "SessionEnd")
                    .filter_map(|r| r.handler.timeout_s)
                    .reduce(f64::max)
            })
            .flatten();
        session_end_limit(h.timeout_s, settings_max, session_end_env())
    }

    /// Start `r` in the background: what it says is kept for its session's next model call.
    fn start_background(
        &self,
        r: &HookRule,
        m: &Moment<'_>,
        payload: &Value,
        cwd: &Path,
        env: &[(String, String)],
        limit: f64,
    ) {
        let session = payload.get("session_id").and_then(Value::as_str).unwrap_or("").to_string();
        let stop = Arc::new(AtomicBool::new(false));
        self.running.lock().unwrap_or_else(|e| e.into_inner()).now.push((session.clone(), stop.clone()));
        let (r, payload, cwd, env, vars, running) =
            (r.clone(), payload.clone(), cwd.to_path_buf(), env.to_vec(), self.vars.clone(), self.running.clone());
        let (event, subject, source, ask, dir) = (
            m.event.to_string(),
            m.subject.map(str::to_string),
            m.source.to_string(),
            m.ask_label.to_string(),
            m.dir.map(Path::to_path_buf),
        );
        // `async` runs to the end; `asyncRewake` keeps its `timeout`.
        let limit = (r.handler.background == Background::Rewake).then_some(limit);
        std::thread::spawn(move || {
            let ran = run_command(&r.handler, &payload, &cwd, &vars, &env, limit, Some(&stop));
            let m = Moment {
                event: &event,
                subject: subject.as_deref(),
                source: &source,
                ask_label: &ask,
                dir: dir.as_deref(),
            };
            let mut said = respond_background(&m, &r.handler, &ran);
            for run in &mut said.runs {
                run.matcher = r.matcher.clone();
            }
            let mut all = running.lock().unwrap_or_else(|e| e.into_inner());
            all.now.retain(|(_, f)| !Arc::ptr_eq(f, &stop));
            all.done.push((session, said));
        });
    }

    /// What hooks that ran in the background for `session` said since this was last asked.
    pub fn finished(&self, session: &str) -> HookResponse {
        let mut all = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = HookResponse::default();
        let mut kept = vec![];
        for (s, r) in std::mem::take(&mut all.done) {
            if s == session {
                out.merge(r);
            } else {
                kept.push((s, r));
            }
        }
        all.done = kept;
        out
    }

    /// Stop the hooks still running in the background for `session`, and wait a moment for them to end. Returns
    /// their runs, and those of any that finished since the last model call.
    pub fn stop_background(&self, session: &str) -> Vec<HandlerRun> {
        let stopping: Vec<Arc<AtomicBool>> = {
            let all = self.running.lock().unwrap_or_else(|e| e.into_inner());
            all.now.iter().filter(|(s, _)| s == session).map(|(_, f)| f.clone()).collect()
        };
        for f in &stopping {
            f.store(true, Ordering::SeqCst);
        }
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            let left = self
                .running
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .now
                .iter()
                .any(|(_, f)| stopping.iter().any(|s| Arc::ptr_eq(s, f)));
            if !left {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.finished(session).runs
    }
}

impl Hook for PluginHooks {
    fn name(&self) -> String {
        self.label.clone()
    }

    fn handles(&self, event: &str) -> bool {
        let theirs: &[&str] = match event {
            "on_session_start" => &["SessionStart"],
            "on_user_prompt" => &["UserPromptSubmit"],
            "pre_tool" => &["PreToolUse"],
            "post_tool" => &["PostToolUse", "PostToolUseFailure"],
            "post_turn" => &["Stop"],
            "on_session_end" => &["SessionEnd"],
            other => return self.rules.iter().any(|r| r.event == other),
        };
        self.rules.iter().any(|r| theirs.contains(&r.event.as_str()))
    }

    fn listing(&self) -> Vec<HookListing> {
        let source = self.source();
        let run = self.rules.iter().map(|r| HookListing {
            event: r.event.clone(),
            matcher: r.matcher.clone(),
            command: r.handler.shown(),
            source: source.clone(),
            timeout_s: self.limit(&r.event, &r.handler),
            not_run: None,
        });
        let skipped = self.skipped.iter().map(|l| HookListing { source: source.clone(), ..l.clone() });
        run.chain(skipped).collect()
    }

    fn on_session_start(&self, ev: &SessionEvent<'_>) {
        self.session_start(ev);
    }

    fn on_user_prompt(&self, ev: &SessionEvent<'_>, prompt: &str) {
        self.user_prompt(ev, prompt);
    }

    fn pre_tool(&self, ev: &ToolEvent<'_>) -> Option<String> {
        let r = self.before_tool(ev);
        r.block.or_else(|| (r.permission == Some(Permission::Deny)).then(|| r.permission_reason.unwrap_or_default()))
    }

    fn post_tool(&self, ev: &ToolEvent<'_>, o: &ToolOutcome<'_>) {
        self.after_tool(ev, o);
    }

    fn post_turn(&self, ev: &TurnEvent<'_>) {
        self.turn_end(ev);
    }

    fn on_session_end(&self, ev: &SessionEvent<'_>, reason: &str) {
        self.session_end(ev, reason);
    }

    fn session_start(&self, ev: &SessionEvent<'_>) -> HookResponse {
        // A subagent starts with `SubagentStart`.
        if ev.info.agent_id.is_some() {
            return HookResponse::default();
        }
        let mut p = self.payload("SessionStart", ev.session, ev.cwd, ev.info, None);
        p["source"] = json!("startup");
        self.fire("SessionStart", "startup", &p, ev.cwd, ev.info)
    }

    fn user_prompt(&self, ev: &SessionEvent<'_>, prompt: &str) -> HookResponse {
        let mut p = self.payload("UserPromptSubmit", ev.session, ev.cwd, ev.info, None);
        p["prompt"] = json!(prompt);
        self.fire("UserPromptSubmit", "", &p, ev.cwd, ev.info)
    }

    fn before_tool(&self, ev: &ToolEvent<'_>) -> HookResponse {
        let name = their_tool_name_in(ev.tool, ev.info);
        let p = self.payload("PreToolUse", ev.session, ev.cwd, ev.info, Some(ToolPart { event: ev, outcome: None }));
        self.fire("PreToolUse", &name, &p, ev.cwd, ev.info)
    }

    fn after_tool(&self, ev: &ToolEvent<'_>, o: &ToolOutcome<'_>) -> HookResponse {
        let event = if o.ok { "PostToolUse" } else { "PostToolUseFailure" };
        let name = their_tool_name_in(ev.tool, ev.info);
        let p = self.payload(event, ev.session, ev.cwd, ev.info, Some(ToolPart { event: ev, outcome: Some(o) }));
        self.fire(event, &name, &p, ev.cwd, ev.info)
    }

    fn turn_end(&self, ev: &TurnEvent<'_>) -> HookResponse {
        // A subagent ends with `SubagentStop`.
        if ev.tool_calls > 0 || ev.info.agent_id.is_some() {
            return HookResponse::default();
        }
        let mut p = self.payload("Stop", ev.session, ev.cwd, ev.info, None);
        p["stop_hook_active"] = json!(ev.stop_hook_active);
        p["last_assistant_message"] = json!(ev.last_assistant_message);
        self.fire("Stop", "", &p, ev.cwd, ev.info)
    }

    fn session_end(&self, ev: &SessionEvent<'_>, reason: &str) -> HookResponse {
        let mut p = self.payload("SessionEnd", ev.session, ev.cwd, ev.info, None);
        p["reason"] = json!(reason);
        let mut r = self.fire("SessionEnd", reason, &p, ev.cwd, ev.info);
        // What runs in the background ends with the session.
        r.runs.extend(self.stop_background(ev.session));
        r
    }

    fn background(&self, session: &str) -> HookResponse {
        self.finished(session)
    }

    fn running_in_background(&self, session: &str) -> bool {
        self.running.lock().unwrap_or_else(|e| e.into_inner()).now.iter().any(|(s, _)| s == session)
    }

    fn moment(&self, ev: &SessionEvent<'_>, event: &str, subject: &str, fields: &Value) -> HookResponse {
        if !SUPPORTED_EVENTS.contains(&event) || !self.rules.iter().any(|r| r.event == event) {
            return HookResponse::default();
        }
        let mut p = self.payload(event, ev.session, ev.cwd, ev.info, None);
        for (k, v) in fields.as_object().into_iter().flatten() {
            p[k.as_str()] = match k.as_str() {
                "tool_name" => json!(v.as_str().map(|t| their_tool_name_in(t, ev.info))),
                _ => v.clone(),
            };
        }
        let subject = match event {
            "PermissionRequest" | "PermissionDenied" => their_tool_name_in(subject, ev.info),
            _ => subject.to_string(),
        };
        self.fire(event, &subject, &p, ev.cwd, ev.info)
    }
}
