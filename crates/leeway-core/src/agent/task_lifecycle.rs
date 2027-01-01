//! The task outcome contract is bookkeeping only, never an authorization or a new action.
use super::*;
use crate::thread::{TaskAttempt, TaskEvidence, TaskEvidenceKind, TaskOutcome};
use crate::tool::Tool;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const TOOL: &str = "task_outcome";

#[derive(Clone, Debug)]
struct CallEvidence {
    path: PathBuf,
    /// A call that can change something outside the task's own bookkeeping.
    consequential: bool,
    substantive: bool,
    identity: OutputIdentity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OutputIdentity {
    size: u64,
    digest: Option<String>,
    // Large outputs are not hashed in the turn loop. Their metadata must still match, and a
    // separate small substantive verification result is required for a verified tool outcome.
    modified: Option<std::time::SystemTime>,
}

#[derive(Clone, Debug)]
enum Declaration {
    Verified { summary: String, refs: Vec<String> },
    Review { reason: String, requires_action: bool },
    Input { reason: String },
    Blocked { reason: String },
}

#[derive(Default)]
pub(super) struct TaskTurn {
    attempt: Option<TaskAttempt>,
    declaration: Option<Declaration>,
    calls: BTreeMap<String, CallEvidence>,
    pending_call: bool,
    failed: bool,
}

impl TaskTurn {
    fn clear_declaration(&mut self) {
        self.declaration = None;
    }
}

pub(super) type TaskTurnHandle = Arc<Mutex<TaskTurn>>;

pub(super) struct TaskOutcomeTool(pub(super) TaskTurnHandle);

impl Tool for TaskOutcomeTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: TOOL.into(),
            description: "Declare the status of the requested task's outcome, before your final report. This records an outcome, never executes an action or grants permission. Verified is the default when the requested result is delivered, verified, and no required step remains. The harness checks the cited evidence and runtime constraints; you must assess the actual requested outcome. Cite actual successful tool outputs by their exact tNNN_cK.txt filenames from this attempt, every consequential action, and/or reply when your final delivered answer is the requested result. For large or silent output, cite a small substantive confirmation/readback as well. A draft alone is not verified publication. Review only for explicit requested review or necessary human sign-off; set requires_action if additional requested work follows that decision. An unread or optional follow-up does not require review or input. Input requires a concrete missing answer; blocked covers unavailable dependencies or unknown effects. Do not declare success for denied, failed, or unknown outcomes; never retry an uncertain submission without reconciliation. Make this call after all work, then reply to report the result. Any further work invalidates the declaration.".into(),
            parameters: json!({
                "type":"object",
                "properties":{
                    "kind":{"type":"string","enum":["verified","review","input","blocked"]},
                    "summary":{"type":"string","description":"What was verified (verified only)"},
                    "evidence":{"type":"array","items":{"type":"string"},"description":"Exact successful output filenames from this attempt; reply may name the final actual delivered answer"},
                    "reason":{"type":"string","description":"Concrete decision, missing input, or blocker (only for unfinished outcomes)"},
                    "requires_action":{"type":"boolean","description":"For review only: true when further requested work requires this decision"}
                },
                "required":["kind"],
                "additionalProperties":false
            }),
        }
    }

    fn offered(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).attempt.is_some()
    }

    fn harmless(&self, _args: &Value) -> bool {
        true
    }

    fn call(&self, args: &Value, _ctx: &ToolContext<'_>) -> Result<String, String> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.attempt.is_none() {
            return Err("No active task outcome attempt.".into());
        }
        let field = |name: &str| -> Result<String, String> {
            args.get(name)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.contains('\0') && s.chars().count() <= 1000)
                .map(str::to_string)
                .ok_or_else(|| format!("Provide a nonempty {name} (at most 1000 characters)."))
        };
        let declaration = match args.get("kind").and_then(Value::as_str) {
            Some("verified") => {
                let summary = field("summary")?;
                let refs = args
                    .get("evidence")
                    .and_then(Value::as_array)
                    .filter(|a| !a.is_empty() && a.len() <= state.calls.len().saturating_add(1))
                    .ok_or("Provide one or more actual evidence references.")?
                    .iter()
                    .map(|v| v.as_str().map(str::to_string).ok_or("Evidence references must be strings."))
                    .collect::<Result<Vec<_>, _>>()?;
                if refs.iter().collect::<BTreeSet<_>>().len() != refs.len() {
                    return Err("Each evidence reference must be distinct.".into());
                }
                if state.failed || state.pending_call {
                    return Err("This attempt has a failed, denied, or unconfirmed tool call. Record the unresolved blocker, not verified success.".into());
                }
                if refs.iter().any(|r| r != "reply" && !state.calls.contains_key(r)) {
                    return Err(
                        "Evidence must refer to reply or a successful output filename from this attempt.".into()
                    );
                }
                if state.calls.iter().any(|(name, c)| c.consequential && !refs.contains(name)) {
                    return Err("Cite the actual successful output for every consequential tool call; reply alone cannot verify an external effect.".into());
                }
                if !state.calls.is_empty() && !refs.iter().any(|r| state.calls.get(r).is_some_and(|c| c.substantive)) {
                    return Err("Cite substantive confirmation from the tools used; a narrative reply or empty successful execution alone is not proof of tool-dependent work.".into());
                }
                Declaration::Verified { summary, refs }
            }
            Some("review") => Declaration::Review {
                reason: field("reason")?,
                requires_action: args
                    .get("requires_action")
                    .and_then(Value::as_bool)
                    .ok_or("Set requires_action explicitly for review.")?,
            },
            Some("input") => Declaration::Input { reason: field("reason")? },
            Some("blocked") => Declaration::Blocked { reason: field("reason")? },
            _ => return Err("kind must be verified, review, input, or blocked.".into()),
        };
        state.declaration = Some(declaration);
        Ok("Outcome declared provisionally. It is recorded only after this attempt ends safely; now deliver the final reply.".into())
    }
}

impl Agent {
    pub(super) fn task_eligible(&self) -> bool {
        self.meta.thread_of.is_some() && !self.meta.channel_interaction && self.subagent.is_none()
    }

    /// The scheduler binds the run's immutable ID before submitting its task.
    pub fn set_task_run_id(&mut self, run_id: &str) {
        self.task_run_id = Some(run_id.to_string());
    }

    pub(super) fn start_task_outcome(&mut self, continue_attempt: bool, has_lock: bool) -> anyhow::Result<()> {
        let mut turn = self.task_turn.lock().unwrap_or_else(|e| e.into_inner());
        *turn = TaskTurn::default();
        if !self.task_eligible() {
            return Ok(());
        }
        anyhow::ensure!(has_lock, "task is already running or its running guard could not be acquired");
        // The exclusive running guard proves no previous worker still owns an old wait.
        if !continue_attempt {
            self.session.clear_waiting();
        }
        let result = if continue_attempt {
            crate::thread::current_task_attempt(&self.session).and_then(|existing| match existing {
                Some(a) if crate::thread::current_task_outcome(&self.session)?.is_none() => Ok(a),
                Some(_) => crate::thread::begin_task_attempt(&self.session, self.task_run_id.as_deref()),
                None => crate::thread::begin_task_attempt(&self.session, self.task_run_id.as_deref()),
            })
        } else {
            crate::thread::begin_task_attempt(&self.session, self.task_run_id.as_deref())
        };
        // No proof ledger survives an interrupted turn. It is unsafe to treat resumed effects as verified.
        turn.failed = continue_attempt;
        turn.attempt = Some(result?);
        self.task_run_id = None;
        Ok(())
    }

    pub(super) fn task_call_started(&mut self, name: &str) {
        let mut t = self.task_turn.lock().unwrap_or_else(|e| e.into_inner());
        if t.attempt.is_none() {
            return;
        }
        t.clear_declaration();
        if name != TOOL {
            t.pending_call = true;
        }
    }

    pub(super) fn task_call_result(&mut self, name: &str, ok: bool, path: &Path, consequential: bool, output: &str) {
        let mut t = self.task_turn.lock().unwrap_or_else(|e| e.into_inner());
        if t.attempt.is_none() {
            return;
        }
        if name == TOOL {
            if !ok {
                t.clear_declaration();
            }
            return;
        }
        t.pending_call = false;
        let Some(identity) = ok.then(|| output_identity(path, &self.session.dir)).flatten() else {
            t.failed = true;
            return;
        };
        if let Some(base) = path.file_name().and_then(|n| n.to_str()) {
            // Bash always includes an exit-status line even for silent writes. It is
            // a valid execution receipt, not substantive confirmation of effects.
            let substantive = identity.digest.is_some()
                && output.lines().any(|line| {
                    let line = line.trim();
                    !line.is_empty()
                        && !(name == "bash" && (line.starts_with("[exit ") || line.starts_with("[sandbox]")))
                });
            t.calls
                .insert(base.into(), CallEvidence { path: path.to_path_buf(), consequential, substantive, identity });
        } else {
            t.failed = true;
        }
    }

    pub(super) fn task_call_finished(&mut self, name: &str) {
        let mut t = self.task_turn.lock().unwrap_or_else(|e| e.into_inner());
        if name != TOOL && t.pending_call {
            t.failed = true; // an early return (invalid call, veto, missing permission, etc.)
            t.pending_call = false;
        }
    }

    pub(super) fn invalidate_task_outcome(&mut self) {
        self.task_turn.lock().unwrap_or_else(|e| e.into_inner()).clear_declaration();
    }

    /// A changed transcript is no longer the evidence the old outcome described. An ongoing attempt
    /// becomes unverified, while a previous settled attempt is reopened without deleting its receipt.
    pub(super) fn task_transcript_changed(&mut self) {
        if !self.task_eligible() {
            return;
        }
        let mut turn = self.task_turn.lock().unwrap_or_else(|e| e.into_inner());
        if turn.attempt.is_some() {
            turn.failed = true;
            turn.clear_declaration();
        } else if let Err(e) = crate::thread::invalidate_task_outcome(&self.session) {
            self.session.journal("task_invalidate_error", json!({"error": format!("{e:#}")}));
        }
    }

    /// Only an explicitly declared review (or a legacy, non-contract turn) runs review hooks.
    pub(super) fn task_review_required(&self) -> bool {
        let t = self.task_turn.lock().unwrap_or_else(|e| e.into_inner());
        t.attempt.is_none()
            || (!t.failed && !t.pending_call && matches!(t.declaration.as_ref(), Some(Declaration::Review { .. })))
    }

    /// A prompt hook can refuse the new instruction before the model receives it. Its new attempt already
    /// invalidated a prior completion, and its execution is stopped rather than silently remaining complete.
    pub(super) fn refused_task_instruction(&mut self, why: String) -> anyhow::Result<(RunStatus, String)> {
        if self.task_eligible() {
            self.meta.status = RunStatus::StoppedByHook.as_str().into();
            self.meta.finish_summary = Some(why.clone());
            self.session.save_meta(&self.meta)?;
        }
        Ok((RunStatus::StoppedByHook, why))
    }

    /// Successfully stopped and persisted terminal metadata/transcript are prerequisites, not proof by themselves.
    /// Called under the session running lock, before its parent is woken.
    pub(super) fn finish_task_outcome(&mut self, status: RunStatus, reply: &str) {
        let turn = std::mem::take(&mut *self.task_turn.lock().unwrap_or_else(|e| e.into_inner()));
        let Some(attempt) = turn.attempt else {
            return;
        };
        if !status.ok() {
            // Preserve uncertainty independently of the execution status if a task stopped/failed
            // after an unresolved call. Ordinary cancellations are still ordinary stops.
            let explicit = match &turn.declaration {
                Some(Declaration::Blocked { reason }) => Some(reason.clone()),
                _ => None,
            };
            if status != RunStatus::HandedOver && (turn.failed || turn.pending_call || explicit.is_some()) {
                let outcome = TaskOutcome::Blocked {
                    reason: explicit.unwrap_or_else(|| "The task stopped before a failed, declined, or unconfirmed tool result was resolved. Inspect its effect before retrying.".into()),
                };
                self.session.journal(
                    "task_outcome_verification",
                    json!({"attempt_id": attempt.id, "turn": self.meta.meter.turn, "outcome": outcome}),
                );
                if let Err(e) = crate::thread::record_task_outcome(&self.session, &attempt.id, outcome) {
                    self.session
                        .journal("task_outcome_error", json!({"attempt_id": attempt.id, "error": format!("{e:#}")}));
                }
            }
            return;
        }
        let unfinished = || TaskOutcome::Blocked {
            reason: "The requested outcome was not verified for this attempt; inspect its result before continuing."
                .into(),
        };
        // Validate the actual final assistant response in the persisted conversation, not just file existence.
        let persisted_reply = final_assistant_reply(&self.session, reply);
        let verified_reply = persisted_reply.is_some();
        let mut cited_calls = Vec::new();
        let active_child = crate::thread::list(&self.session.dir).iter().any(|r| {
            matches!(
                r.state,
                crate::thread::State::Starting | crate::thread::State::Working | crate::thread::State::Waiting
            ) || (!r.complete && r.updated >= attempt.started_at)
        });
        let queued = self.session.waiting().is_some()
            || !self.session.sent().is_empty()
            || !self.steer.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
            || !item::open_calls(&self.items).is_empty()
            || active_child;
        let plan_open = self.plan().is_some_and(|p| p.open() > 0);
        let mut outcome = if turn.pending_call || queued || !verified_reply {
            TaskOutcome::Blocked {
                reason: "A tool failed or was declined, required work is still pending, or its result was not confirmed. Inspect before repeating an action.".into(),
            }
        } else if turn.failed {
            match turn.declaration {
                Some(Declaration::Blocked { reason }) => TaskOutcome::Blocked { reason },
                Some(Declaration::Input { reason }) => TaskOutcome::Input { reason },
                _ => TaskOutcome::Blocked { reason: "A tool failed, was declined, or was not confirmed. Inspect its outcome before repeating an action.".into() },
            }
        } else {
            match turn.declaration {
                Some(Declaration::Verified { summary, refs }) if !plan_open => {
                    let evidence = refs
                        .iter()
                        .map(|r| {
                            if r == "reply" {
                                Some(TaskEvidence {
                                    kind: TaskEvidenceKind::Reply,
                                    reference: format!("transcript.json#attempt={}", attempt.id),
                                })
                            } else {
                                let call = turn.calls.get(r)?;
                                if output_identity(&call.path, &self.session.dir).as_ref() != Some(&call.identity) {
                                    return None;
                                }
                                let relative = call.path.strip_prefix(&self.session.dir).ok()?;
                                cited_calls.push(call);
                                Some(TaskEvidence {
                                    kind: TaskEvidenceKind::ToolOutput,
                                    reference: relative.to_string_lossy().replace('\\', "/"),
                                })
                            }
                        })
                        .collect::<Option<Vec<_>>>();
                    match evidence {
                        Some(evidence) if !evidence.is_empty() => TaskOutcome::Verified { summary, evidence },
                        _ => TaskOutcome::Blocked { reason: "A cited result changed or became unavailable after its tool returned. Inspect before relying on it.".into() },
                    }
                }
                Some(Declaration::Review { reason, requires_action }) => {
                    TaskOutcome::Review { reason, requires_action }
                }
                Some(Declaration::Input { reason }) => TaskOutcome::Input { reason },
                Some(Declaration::Blocked { reason }) => TaskOutcome::Blocked { reason },
                _ => unfinished(),
            }
        };
        if matches!(outcome, TaskOutcome::Verified { .. }) {
            // A durable reservation prevents a crash after a potentially side-effectful hook from silently
            // executing it twice for the same attempt. A missing resolution after reservation stays blocked.
            match crate::thread::reserve_task_completion(&self.session, &attempt.id) {
                Ok(()) => {
                    let (source, fields) = crate::thread::hook_fields(&self.session, &self.meta);
                    let r = self.moment("TaskCompleted", &source, fields);
                    if let Some(why) = r.block.or(r.stop_turn) {
                        self.hook_stop = None;
                        outcome = TaskOutcome::Blocked {
                            reason: format!("A TaskCompleted hook kept the task open: {why}")
                                .chars()
                                .filter(|c| *c != '\0')
                                .take(1000)
                                .collect(),
                        };
                    }
                }
                Err(_) => {
                    outcome = TaskOutcome::Blocked {
                        reason: "The completion hook was not confirmed for this attempt. Inspect before trying again."
                            .into(),
                    }
                }
            }
        }
        // A message can arrive while TaskCompleted runs; do not publish success over new, queued work.
        let steer = self.steer.lock().unwrap_or_else(|e| e.into_inner());
        // Completion hooks run arbitrary user-configured commands. They may change a cited output
        // or edit the final assistant response; never fingerprint different bytes as verified proof.
        if matches!(outcome, TaskOutcome::Verified { .. })
            && (final_assistant_reply(&self.session, reply) != persisted_reply
                || cited_calls
                    .iter()
                    .any(|call| output_identity(&call.path, &self.session.dir).as_ref() != Some(&call.identity)))
        {
            outcome = TaskOutcome::Blocked {
                reason: "A cited result or final reply changed or became unavailable during completion. Inspect before relying on it.".into(),
            };
        }
        if !steer.is_empty()
            || !self.session.sent().is_empty()
            || self.session.waiting().is_some()
            || self.cancel.load(Ordering::SeqCst)
        {
            outcome = TaskOutcome::Blocked { reason: "More work arrived before the outcome could settle.".into() };
        }
        self.session.journal(
            "task_outcome_verification",
            json!({"attempt_id": attempt.id, "turn": self.meta.meter.turn, "outcome": outcome}),
        );
        let recorded = crate::thread::record_task_outcome(&self.session, &attempt.id, outcome);
        drop(steer);
        match recorded {
            Err(e) => {
                self.session.journal("task_outcome_error", json!({"attempt_id": attempt.id, "error": format!("{e:#}")}))
            }
            Ok(r) => match r.outcome {
                TaskOutcome::Review { reason, .. } | TaskOutcome::Input { reason } => {
                    self.notify("idle_prompt", "Leeway", &reason)
                }
                _ => {}
            },
        }
    }
}

fn final_assistant_reply(session: &Session, reply: &str) -> Option<String> {
    if reply.trim().is_empty() {
        return None;
    }
    let items = session.items().ok()?;
    match items.into_iter().rev().find(|i| !matches!(i, Item::Note { .. } | Item::Reasoning { .. }))? {
        Item::Assistant { text } if !text.trim().is_empty() && reply.ends_with(text.as_str()) => Some(text),
        _ => None,
    }
}

fn output_identity(path: &Path, root: &Path) -> Option<OutputIdentity> {
    use std::io::Read;
    const LIMIT: u64 = 1024 * 1024;
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let canonical = path.canonicalize().ok()?;
    if !canonical.starts_with(root.canonicalize().ok()?) {
        return None;
    }
    let mut file = std::fs::File::open(canonical).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let size = meta.len();
    if size > LIMIT {
        return Some(OutputIdentity { size, digest: None, modified: Some(meta.modified().ok()?) });
    }
    let mut bytes = Vec::new();
    file.by_ref().take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 != size {
        return None;
    }
    Some(OutputIdentity { size, digest: Some(crate::util::sha256_hex(&bytes)), modified: None })
}
