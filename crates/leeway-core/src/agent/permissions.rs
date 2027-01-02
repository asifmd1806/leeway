//! Whether a tool call may run: the permission mode, asking the person, the hooks' say, and keeping a call inside the
//! working folder.

use super::*;
use crate::item::ToolStatus;

impl Agent {
    /// Follow the registry's permission gate for one tool call (see [`crate::permission`]). Returns why the call
    /// may not run, or None to run it. Only destructive calls wait on the person in the Auto mode: a harmless call, a
    /// command that only reads or builds runs at once, a command that plainly destroys something asks, and anything
    /// else gets a short model check (its cost is counted) that asks only about destructive or one-way steps.
    pub(super) fn permission(
        &mut self,
        call: &mut Asking<'_>,
        harmless: bool,
        asks_first: Option<String>,
    ) -> Option<(ToolStatus, String)> {
        use crate::permission::Mode;
        use crate::shell_check::Kind;
        let (name, args) = (call.name, call.args.clone());
        let args = &args;
        let gate = self.registry.gate()?;
        let mode = gate.mode();
        if mode == Mode::Bypass {
            return None;
        }
        // A bash command, as its words show it (None for every other tool).
        let command = (name == "bash")
            .then(|| args.get("command").and_then(Value::as_str).unwrap_or(""))
            .map(crate::shell_check::classify);
        let reason = match (&asks_first, &command) {
            (Some(why), _) => Some(why.clone()),
            (None, Some(Kind::Destructive(why))) => Some(why.clone()),
            _ if harmless => return None,
            (None, Some(Kind::Reads)) => return None,
            (None, Some(Kind::Routine)) if mode == Mode::Auto => return None,
            _ if mode == Mode::Ask => None,
            _ => match self.check(name, args) {
                Ok(verdict) if verdict.safe => return None,
                Ok(verdict) => {
                    call.flagged = true;
                    Some(verdict.reason)
                }
                // The check couldn't judge the call. A command whose words show nothing destructive runs; another
                // tool, whose effects can't be read from its arguments, is put to the person.
                Err(_) if command.is_some() => return None,
                Err(why) => {
                    call.flagged = true;
                    Some(why)
                }
            },
        };
        self.ask_person(call, reason.as_deref())
    }

    /// Put a tool call to the person. `PermissionRequest` hooks answer first when they can (and
    /// may change the call's arguments); otherwise `Notification` hooks hear of it and the person is asked. When the
    /// Auto mode check had flagged the call and it ends refused, `PermissionDenied` hooks run, and may tell the model
    /// it may try again. Returns why the call may not run, or None to run it.
    pub(super) fn ask_person(&mut self, call: &mut Asking<'_>, reason: Option<&str>) -> Option<(ToolStatus, String)> {
        let name = call.name;
        let fields = json!({"tool_name": name, "tool_input": call.args, "permission_suggestions": []});
        let r = self.moment("PermissionRequest", name, fields);
        match r.permission {
            Some(Permission::Allow) => {
                if let Some(new) = r.updated_input {
                    if let Some(problem) = invalid_arguments(call.spec, &new) {
                        return Some((
                            ToolStatus::Blocked,
                            format!(
                            "a PermissionRequest hook changed the arguments to ones the tool can't take ({problem})"
                        ),
                        ));
                    }
                    let logged: Value =
                        serde_json::from_str(&crate::trace::redact(&new.to_string())).unwrap_or_else(|_| new.clone());
                    self.session.journal("tool_input_changed", json!({"tool": name, "args": logged}));
                    *call.args = new;
                }
                self.session.journal("tool_allowed_by_hook", json!({"tool": name}));
                return None;
            }
            Some(Permission::Deny) => {
                let why = r.permission_reason.unwrap_or_default();
                if r.stop_turn.is_some() {
                    self.stop_cause = Some("permission_denied");
                }
                return Some((
                    ToolStatus::Blocked,
                    format!("{} {why}", r.permission_source.as_deref().unwrap_or("[hook]")),
                ));
            }
            _ => {}
        }
        let Some(gate) = self.registry.gate() else {
            return Some((ToolStatus::Blocked, "nobody can be asked here".into()));
        };
        self.notify("permission_prompt", "Permission needed", &format!("Leeway needs your permission to use {name}"));
        let t0 = now();
        let answer = gate.ask_call_status(name, call.args, reason, Some(call.call_id));
        self.trace.done("permission.wait", t0, now(), json!({"leeway.allowed": answer.is_none()}));
        let (status, refused) = answer?;
        if !call.flagged {
            return Some((status, refused));
        }
        let reason = reason.unwrap_or_default();
        let fields = json!({"tool_name": name, "tool_input": call.args, "tool_use_id": call.call_id, "reason": reason});
        let r = self.moment("PermissionDenied", name, fields);
        if r.retry && !reason.starts_with(crate::permission::COULDNT_CHECK) {
            return Some((
                status,
                format!("{refused}\n\nA PermissionDenied hook says you may try this tool call again."),
            ));
        }
        Some((status, refused))
    }

    /// The Auto mode's model check of one call: its verdict, or why it couldn't judge the call (starting with
    /// [`crate::permission::COULDNT_CHECK`]).
    pub(super) fn check(&mut self, name: &str, args: &Value) -> Result<crate::permission::Verdict, String> {
        let judged = crate::permission::judge(
            self.provider.as_ref(),
            &self.config,
            &self.items,
            &self.workdir,
            name,
            args,
            &self.meta.session_id,
        );
        let verdict = match judged {
            Ok((v, usage)) => {
                let pricing = self.pricing.clone();
                self.charge(crate::meter::kind::CHECKS, &usage, pricing.as_ref());
                v
            }
            Err(e) => crate::permission::Verdict {
                safe: false,
                reason: format!(
                    "{}the model call failed ({})",
                    crate::permission::COULDNT_CHECK,
                    e.to_string().chars().take(200).collect::<String>()
                ),
            },
        };
        self.session.journal("tool_checked", json!({"tool": name, "safe": verdict.safe, "reason": verdict.reason}));
        match verdict.reason.starts_with(crate::permission::COULDNT_CHECK) {
            true => Err(verdict.reason),
            false => Ok(verdict),
        }
    }

    /// The sandbox for one call of a tool that runs commands (see [`crate::sandbox`]), and whether the person was
    /// already asked about the call (their yes stands in for the permission check). An error says why the call may not
    /// run.
    ///
    /// * The sandbox is off: no sandbox.
    /// * The model asks to leave it (`outside_sandbox: true`): the person decides, whatever the permission mode, unless
    ///   the policy says never, the mode is Bypass, or nobody is there to ask; then the call is refused.
    /// * It can't start here: the person is asked once whether to run commands without it for the rest of the
    ///   session; with the policy set to refuse, in Bypass, or with nobody there, the call is refused.
    pub(super) fn confine(
        &mut self,
        call_id: &str,
        name: &str,
        args: &Value,
        env: &crate::tool::ToolEnv,
    ) -> Result<(Option<crate::sandbox::Confine>, bool), (ToolStatus, String)> {
        use crate::permission::Mode;
        use crate::sandbox::sb;
        let policy = crate::sandbox::effective(&self.config, self.registry.net_limits());
        if !policy.enabled {
            return Ok((None, false));
        }
        let gate = self.registry.gate();
        let can_ask = gate.as_ref().is_some_and(|g| g.mode() != Mode::Bypass);
        if args.get(OUTSIDE_SANDBOX).and_then(Value::as_bool) == Some(true) {
            if policy.escape == sb::Escape::Never {
                return Err((ToolStatus::Blocked, "the sandbox settings don't let commands run outside it".into()));
            }
            let Some(gate) = gate.filter(|_| can_ask) else {
                return Err((
                    ToolStatus::Blocked,
                    "commands can't leave the sandbox without the person's yes, and nobody can be asked here".into(),
                ));
            };
            let why = "It asks to run outside the sandbox, with no limits on files or network.";
            self.notify(
                "permission_prompt",
                "Permission needed",
                &format!("Leeway needs your permission to run {name} outside the sandbox"),
            );
            if let Some(denial) = gate.ask_call_status(name, args, Some(why), Some(call_id)) {
                return Err(denial);
            }
            self.session.journal("sandbox_escape", json!({"tool": name, "args": args}));
            return Ok((None, true));
        }
        if self.sandbox_waived {
            return Ok((None, false));
        }
        match sb::backend() {
            Ok(backend) => {
                let vars = crate::sandbox::vars(&self.config, &self.workdir, &self.session.dir, env);
                let resolved = vars.resolve(&policy);
                Ok((
                    Some(
                        crate::sandbox::Confine::start(resolved, backend.clone())
                            .map_err(|e| (ToolStatus::Blocked, e))?,
                    ),
                    false,
                ))
            }
            Err(problem) => {
                let gate = gate.filter(|_| can_ask && policy.if_unavailable == sb::Unavailable::Ask);
                let Some(gate) = gate else {
                    let fix = problem.fix.as_deref().map(|f| format!(" {f}")).unwrap_or_default();
                    return Err((
                        ToolStatus::Blocked,
                        format!("the sandbox can't start here ({}).{fix}", problem.reason),
                    ));
                };
                let why = format!(
                    "The sandbox can't start here ({}). Run commands without it for the rest of this session?",
                    problem.reason
                );
                self.notify(
                    "permission_prompt",
                    "Permission needed",
                    &format!("Leeway needs your permission to run {name} without the sandbox"),
                );
                if let Some(denial) = gate.ask_call_status(name, args, Some(&why), Some(call_id)) {
                    return Err(denial);
                }
                self.sandbox_waived = true;
                self.session.journal("sandbox_waived", json!({"reason": problem.reason}));
                Ok((None, true))
            }
        }
    }
}
