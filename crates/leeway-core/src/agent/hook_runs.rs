//! Running the hooks: each event the loop sends them (session start and end, a prompt, a turn's end, notifications),
//! what they said back, their stats, and the session a subagent's hooks see.

use super::*;

impl Agent {
    /// The hooks that ran in the last turn: each hook's runs, time and blocked calls per event.
    pub fn hook_stats(&self) -> &HookStats {
        &self.hook_stats
    }

    /// Keep the last turn's hook stats with its reply (see [`Session::hook_stats`]), when the turn ended in one.
    pub(super) fn log_hook_stats(&self, message: &str) {
        let reply = self.items.iter().rev().take_while(|i| !matches!(i, Item::User { .. })).find_map(|i| match i {
            Item::Assistant { text } => Some(text.as_str()),
            _ => None,
        });
        if let Some(reply) = reply {
            self.session.log_hook_stats(reply, message, &self.hook_stats);
        }
    }

    /// Count a hook's run, and put it in the trace.
    pub(super) fn hook_done(&mut self, hook: &str, event: &str, took: Duration, blocked: bool) {
        self.hook_stats.record(hook, event, took, blocked);
        let end = now();
        self.trace.done(
            &format!("hook {event}:{hook}"),
            end - took.as_secs_f64(),
            end,
            json!({"leeway.hook": hook, "leeway.hook.event": event, "leeway.hook.blocked": blocked}),
        );
    }

    /// What hooks get to know about the session now (see [`HookInfo`]).
    pub fn hook_info(&self) -> HookInfo {
        HookInfo {
            transcript_path: Some(match &self.subagent {
                Some(s) => s.parent_transcript.clone(),
                None => self.session.transcript_path(),
            }),
            mode: self.registry.gate().map(|g| g.mode()),
            model: Some(self.config.model.clone()).filter(|m| !m.is_empty()),
            provider: Some(self.provider.name().to_string()).filter(|p| !p.is_empty()),
            context_input_tokens: self.last_usage.as_ref().map(|u| u.input_tokens),
            cache_creation_tokens: self.last_usage.as_ref().map(|u| u.cache_write_tokens),
            tool_call_seq: self.meta.meter.tool_calls,
            mcp_tool: None,
            session_dir: Some(self.session.dir.clone()),
            agent_id: self.subagent.as_ref().map(|s| s.agent_id.clone()),
            agent_type: self.subagent.as_ref().map(|s| s.agent_type.clone()),
            effort: self.config.reasoning_effort.clone().filter(|e| !e.is_empty()),
            status: Some({
                let tx = self.hook_status.0.clone();
                crate::hooks::StatusLine(Arc::new(move |t: Option<&str>| {
                    let _ = tx.send(Some(t.map(str::to_string)));
                }))
            }),
        }
    }

    /// Make this agent a subagent of the session `parent_session`, whose folder is `parent_dir`, running as
    /// `agent_type`. Its hooks then see the parent's session and transcript, with `agent_id` and `agent_type` set, and
    /// it sends `SubagentStart` and `SubagentStop` in place of the person's events.
    pub fn as_subagent(&mut self, agent_type: &str, parent_dir: &Path) {
        let parent_session = parent_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.subagent = Some(SubagentOf {
            agent_id: self.meta.session_id.clone(),
            agent_type: agent_type.to_string(),
            parent_session,
            parent_transcript: parent_dir.join("transcript.json"),
        });
    }

    /// The session id hooks are told: the session's, or for a subagent the session that started it.
    pub(super) fn hook_session(&self) -> String {
        match &self.subagent {
            Some(s) => s.parent_session.clone(),
            None => self.meta.session_id.clone(),
        }
    }

    /// Run one of the other events (see [`crate::hooks::MOMENTS`]) on every hook, keep what the hooks did
    /// and return their answer.
    pub(super) fn moment(&mut self, event: &str, subject: &str, fields: Value) -> HookResponse {
        let r = self.moment_quiet(event, subject, fields);
        self.hooks_said(event, &r, None);
        r
    }

    /// [`Agent::moment`] without keeping what the hooks did, for a caller that adds its own message.
    pub(super) fn moment_quiet(&mut self, event: &str, subject: &str, mut fields: Value) -> HookResponse {
        let sid = self.hook_session();
        let mut info = self.hook_info();
        let hook_name = if matches!(event, "PermissionRequest" | "PermissionDenied") {
            self.registry.tools().iter().find(|t| t.spec().name == subject).map(|t| {
                info.mcp_tool = t.mcp_identity();
                t.hook_name()
            })
        } else {
            None
        };
        let subject = hook_name.as_deref().unwrap_or(subject);
        if hook_name.is_some() && fields.get("tool_name").is_some() {
            fields["tool_name"] = json!(subject);
        }
        let wd = self.workdir.clone();
        let ev = SessionEvent { session: &sid, cwd: &wd, info: &info };
        self.run_hooks(event, |h| h.moment(&ev, event, subject, &fields))
    }

    /// Tell `StopFailure` hooks the turn ended on a failed model call. A subagent's failure is its caller's tool error.
    pub(super) fn stop_failure(&mut self, error: &str, details: Option<String>, shown: &str) {
        if self.subagent.is_some() {
            return;
        }
        let details: Option<String> = details.map(|d| d.chars().take(2000).collect());
        self.moment(
            "StopFailure",
            error,
            json!({"error": error, "error_details": details, "last_assistant_message": shown}),
        );
    }

    /// Tell `Notification` hooks about something that waits on the person.
    pub(super) fn notify(&mut self, kind: &str, title: &str, message: &str) {
        if self.subagent.is_some() && kind != "permission_prompt" {
            return;
        }
        self.moment("Notification", kind, json!({"notification_type": kind, "title": title, "message": message}));
    }

    /// Run `call` on every hook at once, timing each for the turn's hook stats under `method` (one of
    /// [`crate::hooks::EVENTS`]), and merge what they say in the order the hooks were added. While they run, the
    /// `statusMessage` of a hook that started is shown (see [`Event::HookStatus`]).
    pub(super) fn run_hooks(&mut self, method: &str, call: impl Fn(&dyn Hook) -> HookResponse + Sync) -> HookResponse {
        let hooks = self.registry.named_hooks();
        let mut shown = false;
        // Every hook runs at the same time; meanwhile their status messages are shown as they come.
        let done: Vec<(HookResponse, Duration)> = std::thread::scope(|s| {
            let call = &call;
            let running: Vec<_> = hooks
                .iter()
                .map(|(_, h)| {
                    let done = DoneSignal(self.hook_status.0.clone());
                    s.spawn(move || {
                        let _done = done;
                        let t0 = Instant::now();
                        let r = call(h.as_ref());
                        (r, t0.elapsed())
                    })
                })
                .collect();
            let mut left = running.len();
            while left > 0 {
                match self.hook_status.1.recv() {
                    Ok(Some(text)) => {
                        shown |= text.is_some();
                        self.observe(Event::HookStatus { text });
                    }
                    Ok(None) => left -= 1,
                    Err(_) => break,
                }
            }
            running.into_iter().map(|r| r.join().unwrap_or_default()).collect()
        });
        if shown {
            self.observe(Event::HookStatus { text: None });
        }
        let mut out = HookResponse::default();
        for ((name, h), (r, took)) in hooks.iter().zip(done) {
            let blocked = r.block.is_some() || r.permission == Some(Permission::Deny);
            if h.handles(method) || blocked || !r.runs.is_empty() {
                self.hook_done(name, method, took, blocked);
            }
            out.merge(r);
        }
        out
    }

    /// Take in what hooks that ran in the background said since the last model call: each run is logged, and their
    /// context and messages go to the model with its next call.
    pub(super) fn background_hooks(&mut self) {
        let sid = self.hook_session();
        let mut out = HookResponse::default();
        for (_, h) in self.registry.named_hooks() {
            out.merge(h.background(&sid));
        }
        if out.runs.is_empty() && out.additional_context.is_empty() {
            return;
        }
        for c in std::mem::take(&mut out.additional_context) {
            self.notes.push(format!("[hook] {c}"));
        }
        self.hooks_said("background", &out, None);
    }

    /// Keep what the hooks for `event` did: each command's run goes to the session's hooks log (and the debug log
    /// when that is on), the person is shown their messages, and a request to end the turn is kept for the loop.
    pub(super) fn hooks_said(&mut self, event: &str, r: &HookResponse, extra: Option<String>) {
        for run in &r.runs {
            self.session.log_hook_run(run);
        }
        let mut messages = r.for_person();
        if let Some(why) = &r.stop_turn {
            messages.push(why.clone());
            if self.hook_stop.is_none() {
                self.hook_stop = Some(why.clone());
            }
        }
        messages.extend(extra);
        if !r.runs.is_empty() || !messages.is_empty() {
            self.session.journal("hooks", json!({"event": event, "runs": r.runs, "messages": messages}));
            self.observe(Event::Hook { event: event.into(), runs: r.runs.clone(), messages });
        }
    }

    /// Run the session's start hooks, once: their context goes to the model with the first message, and the
    /// variables they set through `LEEWAY_ENV_FILE` to every later command.
    pub(super) fn start_hooks(&mut self) {
        if std::mem::replace(&mut self.hooks_started, true) {
            return;
        }
        let env_file = crate::hooks::env_file(&self.session.dir);
        let _ = std::fs::remove_file(&env_file);
        let sid = self.hook_session();
        let info = self.hook_info();
        let wd = self.workdir.clone();
        let ev = SessionEvent { session: &sid, cwd: &wd, info: &info };
        let r = self.run_hooks("on_session_start", |h| h.session_start(&ev));
        self.hooks_said("SessionStart", &r, None);
        for c in &r.additional_context {
            self.notes.push(hook_context("SessionStart", c));
        }
        if let Some(sub) = self.subagent.clone() {
            let r = self.moment(
                "SubagentStart",
                &sub.agent_type,
                json!({"agent_id": sub.agent_id, "agent_type": sub.agent_type}),
            );
            for c in &r.additional_context {
                self.notes.push(hook_context("SubagentStart", c));
            }
        }
        self.hook_env = crate::hooks::read_env_file(&env_file);
        // A start hook can't end a turn that hasn't begun.
        self.hook_stop = None;
    }

    /// Tell the hooks the person sent `prompt`, before the model is called. Returns the context they add for the
    /// model, or why a hook dropped the message. A subagent tells them nothing, so its task and end aren't taken for
    /// the person's.
    pub(super) fn prompt_hooks(&mut self, prompt: &str) -> Result<Vec<String>, String> {
        // A subagent's task comes from the model, not the person, and its session lives inside the caller's.
        if self.trace.joined() {
            return Ok(vec![]);
        }
        self.hooks_live = true;
        let sid = self.hook_session();
        let info = self.hook_info();
        let wd = self.workdir.clone();
        let ev = SessionEvent { session: &sid, cwd: &wd, info: &info };
        let r = self.run_hooks("on_user_prompt", |h| h.user_prompt(&ev, prompt));
        let stop = r.stop_turn.clone();
        if let Some(why) = r.block.clone().or(stop) {
            let shown = format!("UserPromptSubmit hook blocked your message: {why}");
            self.hooks_said("UserPromptSubmit", &r, Some(shown.clone()));
            self.hook_stop = None;
            self.session.journal("prompt_blocked", json!({"reason": why}));
            return Err(shown);
        }
        self.hooks_said("UserPromptSubmit", &r, None);
        Ok(r.additional_context.iter().map(|c| hook_context("UserPromptSubmit", c)).collect())
    }

    /// A task's first turn (a thread's, see [`crate::thread`]): tell the `TaskCreated` hooks, whose context goes to the
    /// model with the task's message. Returns that context, or why a hook stopped the task.
    pub(super) fn task_created_hooks(&mut self, text: &str) -> Result<Vec<String>, String> {
        if self.meta.thread_of.is_none() || self.subagent.is_some() || !self.items.is_empty() {
            return Ok(vec![]);
        }
        let (source, mut fields) = crate::thread::hook_fields(&self.session, &self.meta);
        if !text.trim().is_empty() {
            fields["task_description"] = json!(text);
        }
        let r = self.moment_quiet("TaskCreated", &source, fields);
        if let Some(why) = r.block.clone().or(r.stop_turn.clone()) {
            let shown = format!("A TaskCreated hook stopped this task: {why}");
            self.hooks_said("TaskCreated", &r, Some(shown.clone()));
            self.hook_stop = None;
            return Err(shown);
        }
        self.hooks_said("TaskCreated", &r, None);
        Ok(r.additional_context.iter().map(|c| hook_context("TaskCreated", c)).collect())
    }

    /// A `TaskCreated` hook stopped the task before it did any work: keep its message and why, and tell the session
    /// that started it, as a stopped task.
    pub(super) fn task_refused(&mut self, text: &str, why: &str) -> anyhow::Result<(RunStatus, String)> {
        self.begin(text, vec![])?;
        self.items.push(Item::note(why.to_string()));
        self.save_transcript(true)?;
        self.meta.status = RunStatus::StoppedByHook.as_str().into();
        self.meta.replied = Some(now());
        self.meta.finish_summary = Some(why.to_string());
        if let Err(e) = crate::thread::record_channel_report(
            &self.session,
            &self.meta,
            text,
            crate::thread::State::Stopped,
            why,
            false,
        ) {
            self.session.journal("channel_report_error", json!({"error": format!("{e:#}")}));
        }
        let woke = crate::thread::report(&self.session, &mut self.meta, crate::thread::State::Stopped, why);
        self.save_meta();
        if let (Some(parent), Some(host)) = (woke, self.registry.thread_host()) {
            host.wake(&parent);
        }
        Ok((RunStatus::StoppedByHook, why.to_string()))
    }

    /// A task's turn ended with a reply, so it waits for the person's review: tell the `TaskReadyForReview` hooks. Like
    /// `Stop`, a block keeps the task working with the reason as its next instruction.
    pub(super) fn task_review_hooks(&mut self, reply: &str) -> HookResponse {
        if self.meta.thread_of.is_none() || self.subagent.is_some() {
            return HookResponse::default();
        }
        let (source, mut fields) = crate::thread::hook_fields(&self.session, &self.meta);
        fields["last_assistant_message"] = json!(reply);
        fields["stop_hook_active"] = json!(self.stop_continuations > 0);
        self.moment_quiet("TaskReadyForReview", &source, fields)
    }

    /// Tell `UserPromptExpansion` hooks the person's `/command args` is about to become a prompt. Returns the context
    /// they add for the model, or why a hook stopped the command.
    pub(super) fn expansion_hooks(&mut self, typed: &str) -> Result<Vec<String>, String> {
        let rest = typed.trim().trim_start_matches('/');
        let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let fields = json!({
            "expansion_type": "slash_command",
            "command_name": name,
            "command_args": args.trim(),
            "command_source": if name.contains(':') { "plugin" } else { "skill" },
            "prompt": typed,
        });
        let r = self.moment_quiet("UserPromptExpansion", name, fields);
        if let Some(why) = r.block.clone().or(r.stop_turn.clone()) {
            let shown = format!("UserPromptExpansion hook blocked /{name}: {why}");
            self.hooks_said("UserPromptExpansion", &r, Some(shown.clone()));
            self.hook_stop = None;
            self.session.journal("prompt_blocked", json!({"reason": why, "command": name}));
            return Err(shown);
        }
        self.hooks_said("UserPromptExpansion", &r, None);
        Ok(r.additional_context.iter().map(|c| hook_context("UserPromptExpansion", c)).collect())
    }

    /// End the session for the hooks, for `reason` (`clear`, `logout`, `prompt_input_exit` or `other`). Runs once,
    /// and only when the person sent this agent a message; an agent dropped without it ends with `other`.
    pub fn end_session(&mut self, reason: &str) {
        if !self.hooks_live {
            return;
        }
        self.hooks_live = false;
        let sid = self.hook_session();
        let info = self.hook_info();
        let wd = self.workdir.clone();
        let ev = SessionEvent { session: &sid, cwd: &wd, info: &info };
        let r = self.run_hooks("on_session_end", |h| h.session_end(&ev, reason));
        self.hooks_said("SessionEnd", &r, None);
        self.hook_stop = None;
    }
}
