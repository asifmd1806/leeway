//! Running one tool call the model made, with its trace.

use super::*;

impl Agent {
    pub(super) fn run_tool(&mut self, k: usize, call_id: &str, name: &str, arguments: &str) -> String {
        let depth = self.trace.depth();
        self.trace.open(format!("execute_tool {name}"), crate::trace::INTERNAL);
        self.trace.set("gen_ai.operation.name", "execute_tool");
        self.trace.set("gen_ai.tool.name", name);
        self.trace.set("leeway.turn", self.meta.meter.turn);
        let args: String = crate::trace::redact(arguments).chars().take(crate::trace::ARGS_MAX).collect();
        self.trace.set("gen_ai.tool.call.arguments", args);
        let out = self.run_tool_steps(k, call_id, name, arguments);
        self.trace.close_to(depth + 1);
        self.trace.set("leeway.output_chars", out.chars().count());
        self.trace.close_to(depth);
        out
    }

    pub(super) fn run_tool_steps(&mut self, k: usize, call_id: &str, name: &str, arguments: &str) -> String {
        self.meta.meter.tool_calls += 1;
        let args: Value = match serde_json::from_str(if arguments.trim().is_empty() { "{}" } else { arguments }) {
            Ok(v) => v,
            Err(e) => {
                self.trace.fail("bad_request", "arguments are not valid JSON");
                return format!("{name}: arguments are not valid JSON ({e})");
            }
        };
        // The journal keeps what the model asked for, with secrets taken out.
        let logged: Value =
            serde_json::from_str(&crate::trace::redact(&args.to_string())).unwrap_or_else(|_| args.clone());
        self.session.journal("tool_call", json!({"tool": name, "args": logged}));
        let Some(tool) = self.registry.tools().iter().find(|t| t.spec().name == name).cloned() else {
            self.trace.fail("bad_request", "unknown tool");
            return format!("unknown tool {name}");
        };
        if !tool.offered() {
            self.trace.fail("bad_request", "tool turned off");
            return format!("{name} is turned off now; nothing was run");
        }
        if let Some(problem) = invalid_arguments(&tool.spec(), &args) {
            self.trace.fail("bad_request", &problem);
            return problem;
        }
        let output_path = self.session.outputs_dir().join(format!("t{:03}_c{k}.txt", self.meta.meter.turn));
        self.session.mark_doing(&crate::session::Doing::tool(name, &logged));
        self.observe(Event::ToolStart { name: name.into(), args: args.clone(), output_path: output_path.clone() });
        let sid = self.hook_session();
        let wd = self.workdir.clone();
        let info = self.hook_info();
        let ev =
            ToolEvent { session: &sid, cwd: &wd, tool: name, args: &args, tool_use_id: Some(call_id), info: &info };
        let said = self.run_hooks("pre_tool", |h| h.before_tool(&ev));
        self.hooks_said("PreToolUse", &said, None);
        let mut context: Vec<String> =
            said.additional_context.iter().map(|c| format!("PreToolUse hook additional context:\n{c}")).collect();
        let denied =
            (said.permission == Some(Permission::Deny)).then(|| said.permission_reason.clone().unwrap_or_default());
        if let Some(reason) = said.block.clone().or(denied) {
            let mut out = format!("{name}: blocked by hook: {reason}");
            for c in &context {
                out.push_str(&format!("\n\n{c}"));
            }
            self.trace.fail("tool_blocked", &reason);
            self.session.journal("tool_blocked", json!({"tool": name, "reason": reason}));
            self.observe(Event::ToolEnd { name: name.into(), ok: false, output: out.clone() });
            return out;
        }
        let mut args = args;
        let spec = tool.spec();
        if let Some(new) = said.updated_input.clone() {
            if let Some(problem) = invalid_arguments(&tool.spec(), &new) {
                let out =
                    format!("{name}: blocked: a hook changed the arguments to ones the tool can't take ({problem})");
                self.trace.fail("tool_blocked", &out);
                self.observe(Event::ToolEnd { name: name.into(), ok: false, output: out.clone() });
                return out;
            }
            let logged: Value =
                serde_json::from_str(&crate::trace::redact(&new.to_string())).unwrap_or_else(|_| new.clone());
            self.session.journal("tool_input_changed", json!({"tool": name, "args": logged}));
            args = new;
        }
        let mut env = crate::tool::ToolEnv::default();
        for e in self.registry.environments() {
            env.extend(e.tool_env());
        }
        env.vars.extend(self.hook_env.iter().cloned());
        let (sandbox, asked) = if tool.runs_commands() {
            match self.confine(name, &args, &env) {
                Ok(c) => c,
                Err(reason) => {
                    let out = format!("{name}: not run: {reason}");
                    self.trace.fail("declined", &reason);
                    self.session.journal("tool_declined", json!({"tool": name, "reason": reason}));
                    self.observe(Event::ToolEnd { name: name.into(), ok: false, output: out.clone() });
                    return out;
                }
            }
        } else {
            (None, false)
        };
        let decided = match said.permission {
            // A hook's allow stands in for the approval step; its ask puts the call to the person in any mode.
            _ if asked => None,
            Some(Permission::Allow) => None,
            Some(Permission::Ask) => {
                let why = format!(
                    "{} {}",
                    said.permission_source.as_deref().unwrap_or("[hook]"),
                    said.permission_reason.as_deref().unwrap_or("A hook asks for your approval.")
                );
                match self.registry.gate() {
                    Some(_) => self.ask_person(
                        &mut Asking { name, args: &mut args, spec: &spec, call_id, flagged: false },
                        Some(&why),
                    ),
                    None => Some(format!("a hook asks for the person's approval and nobody can be asked here: {why}")),
                }
            }
            _ => {
                let (harmless, asks_first) = (tool.harmless(&args), tool.asks_first(&args, &self.workdir));
                self.permission(
                    &mut Asking { name, args: &mut args, spec: &spec, call_id, flagged: false },
                    harmless,
                    asks_first,
                )
            }
        };
        if let Some(reason) = decided {
            let out = format!("{name}: not run: {reason}");
            self.trace.fail("declined", &reason);
            self.session.journal("tool_declined", json!({"tool": name, "reason": reason}));
            self.observe(Event::ToolEnd { name: name.into(), ok: false, output: out.clone() });
            return out;
        }
        if self.meta.requires_worktree {
            let writes = match name {
                "bash" => args.get("command").and_then(Value::as_str).is_some_and(crate::shell_check::needs_worktree),
                "git_commit" | "git_create_branch" | "git_push" => true,
                _ => false,
            };
            let parent = self.subagent.as_ref().map(|s| s.parent_session.as_str());
            let own = self
                .config
                .worktree
                .as_ref()
                .is_some_and(|w| w.permits_write(&self.workdir, &self.meta.session_id, parent));
            if writes && !own && crate::worktree::can_isolate(&self.workdir) {
                // A session may have initialized its first Git repository after starting. Make the
                // action available now if it wasn't offered when the session started.
                if !self.registry.tools().iter().any(|t| t.spec().name == crate::worktree::CREATE_TOOL) {
                    self.registry.add_tool(Arc::new(crate::worktree::CreateWorktree));
                }
                let reason = if self.subagent.is_some() {
                    "This helper cannot edit the shared checkout. Ask the parent to establish its own worktree, or call git_create_worktree for independent work and report the resulting branch and path."
                } else {
                    "This task does not own a worktree. Call git_create_worktree first (omit from for the fresh remote default), wait for the next model call, then inspect and retry in that checkout."
                };
                let out = format!("{name}: not run: {reason}");
                self.trace.fail("tool_blocked", reason);
                self.session.journal("tool_blocked", json!({"tool": name, "reason": reason}));
                self.observe(Event::ToolEnd { name: name.into(), ok: false, output: out.clone() });
                return out;
            }
        }
        // A tool that commits goes through the commit hooks, as the git panel's commits do.
        let commit = self.pending_commit(tool.as_ref(), &args);
        if let Some(c) = &commit {
            let r = self.moment("PreCommit", crate::git::commit_hooks::FROM_AGENT, c.fields.clone());
            if let Some(reason) = r.block.clone().or_else(|| r.stop_turn.clone()) {
                let out = format!("{name}: not run: a PreCommit hook stopped the commit: {reason}");
                self.trace.fail("tool_blocked", &reason);
                self.session.journal("tool_blocked", json!({"tool": name, "reason": reason, "event": "PreCommit"}));
                self.observe(Event::ToolEnd { name: name.into(), ok: false, output: out.clone() });
                return out;
            }
            context.extend(r.additional_context.iter().map(|c| format!("PreCommit hook additional context:\n{c}")));
        }
        let memory = self.config.memory_folder();
        let memory_before = memory.as_deref().map(crate::memory::snapshot);
        let t0 = now();
        let result = {
            let budget = crate::tool::Budget {
                book: self.spend.clone(),
                session_spent: self.family_meter().cost_usd,
                spent: Default::default(),
            };
            let spent = budget.spent.clone();
            let ctx = ToolContext {
                workdir: &self.workdir,
                session_dir: &self.session.dir,
                output_path: output_path.clone(),
                config: &self.config,
                cancel: self.cancel.clone(),
                env,
                budget,
                sandbox,
            };
            // A subagent the tool starts writes its steps under this call.
            let r = self.trace.with_current(|| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tool.call(&args, &ctx)))
                    .unwrap_or_else(|_| Err(format!("{name}: the tool call failed (the tool panicked)")))
            });
            // What the tool's own agents spent (a subagent) is this session's spending too. Their calls are already
            // in the day's ledger.
            let children = std::mem::take(&mut *spent.lock().unwrap_or_else(|e| e.into_inner()));
            if !children.is_empty() {
                for m in &children {
                    self.meta.meter.add_subagent(m);
                }
                self.publish_spend();
            }
            r
        };
        let dur = now() - t0;
        if let (Some(dir), Some(before)) = (&memory, &memory_before) {
            let changes = crate::memory::diff(before, &crate::memory::snapshot(dir));
            if !changes.is_empty() {
                let turn = self.meta.meter.turn;
                crate::memory::record(&mut self.meta.memory, &changes, turn, now());
                self.session.journal("memory", json!({"changes": changes.iter().map(|(p, a)| json!({"path": p, "action": a})).collect::<Vec<_>>()}));
            }
        }
        let (ok, output) = match result {
            Ok(s) => (true, s),
            Err(s) => (false, s),
        };
        self.trace.set("leeway.output_path", output_path.display().to_string());
        if !ok {
            let first: String = output.lines().next().unwrap_or("").chars().take(300).collect();
            self.trace.fail(if self.cancel.load(Ordering::SeqCst) { "cancelled" } else { "tool_failed" }, &first);
        }
        // Tools other than bash may not write their output file: keep the full text there for the person.
        if !output_path.exists() {
            let _ = std::fs::write(&output_path, &output);
        }
        let wd = self.workdir.clone();
        let info = self.hook_info();
        let ev =
            ToolEvent { session: &sid, cwd: &wd, tool: name, args: &args, tool_use_id: Some(call_id), info: &info };
        let outcome = ToolOutcome { ok, output: &output, duration_s: dur };
        let after = self.run_hooks("post_tool", |h| h.after_tool(&ev, &outcome));
        self.hooks_said(if ok { "PostToolUse" } else { "PostToolUseFailure" }, &after, None);
        let event = if ok { "PostToolUse" } else { "PostToolUseFailure" };
        if let Some(reason) = &after.block {
            context.push(format!("{event} hook feedback:\n{reason}"));
        }
        context.extend(after.additional_context.iter().map(|c| format!("{event} hook additional context:\n{c}")));
        if let Some(c) = commit.filter(|c| c.made_one()) {
            let fields = c.repo(|r| r.post_commit_fields(crate::git::commit_hooks::FROM_AGENT, c.amend, None));
            let r = self.moment("PostCommit", crate::git::commit_hooks::FROM_AGENT, fields);
            context.extend(r.additional_context.iter().map(|c| format!("PostCommit hook additional context:\n{c}")));
        }
        self.session.journal(
            "tool_result",
            json!({"tool": name, "ok": ok, "duration_s": (dur * 10.0).round() / 10.0, "chars": output.chars().count(),
                   "output": output_path}),
        );
        if output.contains(crate::sandbox::sb::report::BLOCKED) {
            let lines: Vec<&str> =
                output.lines().filter(|l| l.starts_with(crate::sandbox::sb::report::BLOCKED)).collect();
            self.session.journal("sandbox_blocked", json!({"tool": name, "notes": lines}));
        }
        self.observe(Event::ToolEnd { name: name.into(), ok, output: output.clone() });
        // The model's copy starts with where the full output is kept, so the path survives any later shortening.
        let header = crate::util::output_header(&output_path);
        let mut shown = if output.is_empty() { header } else { format!("{header}\n{output}") };
        for c in &context {
            shown.push_str(&format!("\n\n{c}"));
        }
        shown
    }
}

/// A `git commit` a bash call is about to make (see [`crate::git::commit_hooks`]).
pub(super) struct PendingCommit {
    /// The folder git runs in.
    dir: PathBuf,
    /// `HEAD` before the call, to tell whether it made a commit.
    head: Option<String>,
    amend: bool,
    /// `PreCommit`'s input keys.
    fields: Value,
}

impl PendingCommit {
    fn repo<T>(&self, f: impl FnOnce(&crate::git::Repo<'_>) -> T) -> T {
        let (host, dir) = crate::git::host_for(&crate::project::Folder::local(&self.dir));
        f(&crate::git::Repo::new(host.as_ref(), dir))
    }

    /// Whether `HEAD` moved, so the call made (or amended) a commit.
    fn made_one(&self) -> bool {
        let now = self.repo(|r| r.head_commit());
        now.is_some() && now != self.head
    }
}

impl Agent {
    /// The commit a tool call makes, when the tool commits (see [`crate::tool::Tool::commits`]) in a repository and a hook
    /// listens for commits.
    fn pending_commit(&self, tool: &dyn crate::tool::Tool, args: &Value) -> Option<PendingCommit> {
        let call = tool.commits(args)?;
        if !self.registry.hooks().iter().any(|h| h.handles("PreCommit") || h.handles("PostCommit")) {
            return None;
        }
        let dir = match &call.dir {
            Some(d) => self.workdir.join(d),
            None => self.workdir.clone(),
        };
        let mut pending = PendingCommit { dir, head: None, amend: call.amend, fields: Value::Null };
        let (head, fields) = pending.repo(|r| {
            r.root().ok()?;
            let fields = r.pre_commit_fields(
                crate::git::commit_hooks::FROM_AGENT,
                call.message.as_deref(),
                call.amend,
                call.push,
            );
            Some((r.head_commit(), fields))
        })?;
        pending.head = head;
        pending.fields = fields;
        Some(pending)
    }
}
