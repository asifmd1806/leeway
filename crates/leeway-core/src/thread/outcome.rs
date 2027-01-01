//! Durable task outcomes, independent of the scheduler's bounded run history.
//!
//! A turn ending successfully is only execution evidence. The runtime declares an explicit outcome after
//! validating the requested result and any required authorization. The task's own ledger records that outcome
//! against the active attempt; an old callback or new instruction must not complete a different attempt.

use super::{complete_path, durable_write, thread_session, Links, State};
use crate::session::{Meta, Session};
use crate::util::{new_session_id, now};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskEvidenceKind {
    Reply,
    ToolOutput,
}

/// Stable, harness-resolved evidence references. The runtime, not a model's assertion, validates these references.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskEvidence {
    pub kind: TaskEvidenceKind,
    pub reference: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TaskOutcome {
    Verified {
        summary: String,
        evidence: Vec<TaskEvidence>,
    },
    /// A finished deliverable needs a requested human decision. If further action is required, accepting the
    /// deliverable does not complete the requested task, and does not grant tool permission.
    Review {
        reason: String,
        #[serde(default)]
        requires_action: bool,
    },
    Input {
        reason: String,
    },
    Blocked {
        reason: String,
    },
}

impl TaskOutcome {
    fn validate(&self) -> anyhow::Result<()> {
        match self {
            Self::Verified { summary, evidence } => {
                bounded(summary, 1000, "verification summary")?;
                // Runtime declarations are bounded by the distinct successful outputs actually
                // recorded for this attempt, not an arbitrary fixed number of tool calls.
                anyhow::ensure!(!evidence.is_empty(), "verified evidence is required");
                let mut seen = BTreeSet::new();
                for e in evidence {
                    bounded(&e.reference, 512, "evidence reference")?;
                    anyhow::ensure!(seen.insert(&e.reference), "duplicate evidence reference");
                }
            }
            Self::Review { reason, .. } | Self::Input { reason } | Self::Blocked { reason } => {
                bounded(reason, 1000, "reason")?;
            }
        }
        Ok(())
    }
}

fn bounded(s: &str, limit: usize, name: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !s.trim().is_empty() && s.chars().count() <= limit,
        "{name} must be nonempty and at most {limit} characters"
    );
    anyhow::ensure!(!s.contains('\0'), "{name} contains a null character");
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TaskAttempt {
    pub id: String,
    pub task_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub started_at: f64,
    /// The reply in the meta before work began. A successful receipt requires a *new* terminal reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous_reply: Option<f64>,
}

/// A small, independently persisted receipt. Older receipts remain inspectable after reruns or reopening.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TaskReceipt {
    pub task_id: String,
    pub attempt_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub at: f64,
    pub outcome: TaskOutcome,
    /// Human acceptance is a distinct resolution source, never a tool-approval receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<f64>,
    /// A manual completion hook that vetoed this exact review. Preserve the reason for inspection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replied_at: Option<f64>,
    // A reference is not a claim that a mutable file remains unchanged. Capture its size and a bounded
    // content fingerprint at resolution time; large files retain size only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fingerprints: Vec<EvidenceFingerprint>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct EvidenceFingerprint {
    reference: String,
    size_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
}

fn fingerprint(s: &Session, attempt: &TaskAttempt, e: &TaskEvidence) -> anyhow::Result<EvidenceFingerprint> {
    let path = match e.kind {
        TaskEvidenceKind::Reply => {
            anyhow::ensure!(
                e.reference == format!("transcript.json#attempt={}", attempt.id),
                "reply evidence must name this attempt"
            );
            s.transcript_path()
        }
        TaskEvidenceKind::ToolOutput => {
            let name = e
                .reference
                .strip_prefix("log/outputs/")
                .ok_or_else(|| anyhow::anyhow!("tool evidence must be task-local"))?;
            anyhow::ensure!(
                !name.is_empty()
                    && !name.contains(['/', '\\', ':'])
                    && name != "."
                    && name != ".."
                    && Path::new(name).file_name().is_some_and(|n| n == name),
                "invalid tool output evidence reference"
            );
            s.outputs_dir().join(name)
        }
    };
    let original = std::fs::symlink_metadata(&path)?;
    anyhow::ensure!(original.is_file(), "evidence must be a regular task-local file");
    let canonical = path.canonicalize()?;
    anyhow::ensure!(canonical.starts_with(s.dir.canonicalize()?), "evidence escapes the task");
    let mut file = std::fs::File::open(canonical)?;
    let meta = file.metadata()?;
    anyhow::ensure!(
        meta.is_file() && (e.kind == TaskEvidenceKind::ToolOutput || meta.len() > 0),
        "evidence file is empty or invalid"
    );
    const LIMIT: u64 = 1024 * 1024;
    let sha256 = if meta.len() <= LIMIT {
        let mut raw = Vec::new();
        file.by_ref().take(LIMIT + 1).read_to_end(&mut raw)?;
        anyhow::ensure!(raw.len() as u64 == meta.len(), "evidence changed while recording");
        Some(crate::util::sha256_hex(&raw))
    } else {
        None
    };
    Ok(EvidenceFingerprint { reference: e.reference.clone(), size_bytes: meta.len(), sha256 })
}

/// The human reviews the delivered final reply, not arbitrary mutable files linked from it. Hash only
/// the last Assistant text, so harmless saved notes or unrelated metadata do not invalidate its version.
fn review_reference(attempt_id: &str) -> String {
    format!("transcript.json#attempt={attempt_id}&part=final_assistant")
}

fn review_fingerprint(s: &Session, attempt_id: &str) -> anyhow::Result<EvidenceFingerprint> {
    let path = s.transcript_path();
    anyhow::ensure!(std::fs::symlink_metadata(&path)?.is_file(), "review must have a regular task transcript");
    let canonical = path.canonicalize()?;
    anyhow::ensure!(canonical.starts_with(s.dir.canonicalize()?), "review transcript escapes the task");
    let items = crate::agent::parse_transcript(&std::fs::read(canonical)?)
        .map_err(|e| anyhow::anyhow!("invalid review transcript: {e}"))?;
    let Some(crate::Item::Assistant { text }) =
        items.iter().rev().find(|i| !matches!(i, crate::Item::Note { .. } | crate::Item::Reasoning { .. }))
    else {
        anyhow::bail!("the review has no final assistant reply");
    };
    anyhow::ensure!(!text.trim().is_empty(), "the final review reply is empty");
    Ok(EvidenceFingerprint {
        reference: review_reference(attempt_id),
        size_bytes: text.len() as u64,
        sha256: Some(crate::util::sha256_hex(text.as_bytes())),
    })
}

impl TaskReceipt {
    pub fn verified(&self) -> bool {
        matches!(self.outcome, TaskOutcome::Verified { .. })
    }

    fn resolves(&self) -> bool {
        self.verified()
            || (matches!(self.outcome, TaskOutcome::Review { requires_action: false, .. })
                && self.accepted_at.is_some())
    }

    fn matches_terminal(&self, meta: &Meta) -> bool {
        self.task_id == meta.session_id && self.replied_at == meta.replied
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Ledger {
    active: Option<TaskAttempt>,
    receipts: Vec<TaskReceipt>,
    /// Reopening does not create an execution attempt and must not expose the old receipt as current.
    reopened: bool,
    /// Persist *before* executing TaskCompleted, because a hook may have external effects. An interrupted
    /// reservation cannot be safely replayed on the same attempt.
    completion_claim: Option<String>,
}

impl Ledger {
    fn read(s: &Session) -> anyhow::Result<Self> {
        let path = ledger_path(s);
        match std::fs::symlink_metadata(&path) {
            Ok(m) => {
                anyhow::ensure!(m.is_file(), "task outcome ledger is not a regular file");
                Ok(serde_json::from_slice(&std::fs::read(path)?)?)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&self, s: &Session) -> anyhow::Result<()> {
        durable_write(&ledger_path(s), &serde_json::to_vec(self)?)
    }

    fn active_receipt(&self, meta: &Meta) -> Option<&TaskReceipt> {
        if self.reopened {
            return None;
        }
        let attempt = self.active.as_ref().filter(|a| a.task_id == meta.session_id)?;
        self.receipts.iter().rev().find(|r| r.task_id == meta.session_id && r.attempt_id == attempt.id)
    }

    fn visible_receipt(&self, meta: &Meta) -> Option<TaskReceipt> {
        let mut receipt = self.active_receipt(meta).filter(|r| r.matches_terminal(meta))?.clone();
        if matches!(receipt.outcome, TaskOutcome::Review { requires_action: false, .. })
            && receipt.accepted_at.is_none()
            && receipt.completion_error.is_none()
            && self.completion_claim.as_deref() == Some(receipt.attempt_id.as_str())
        {
            receipt.completion_error = Some(
                "The completion hook was reserved but not confirmed. Inspect before starting another attempt.".into(),
            );
        }
        Some(receipt)
    }

    fn active_receipt_mut(&mut self, meta: &Meta) -> Option<&mut TaskReceipt> {
        if self.reopened {
            return None;
        }
        let attempt = self.active.as_ref().filter(|a| a.task_id == meta.session_id)?;
        self.receipts.iter_mut().rev().find(|r| r.task_id == meta.session_id && r.attempt_id == attempt.id)
    }
}

fn ledger_path(s: &Session) -> PathBuf {
    s.state_dir().join("task-outcome.json")
}

fn lock(s: &Session) -> anyhow::Result<std::fs::File> {
    std::fs::create_dir_all(s.state_dir())?;
    Ok(crate::persistence::lock(&s.state_dir().join("task-outcome.lock"))?)
}

fn task_meta(s: &Session) -> anyhow::Result<Meta> {
    let meta = s.load_meta()?;
    anyhow::ensure!(meta.thread_of.is_some() && !meta.channel_interaction, "only a visible task has an outcome");
    Ok(meta)
}

fn check_run_id(id: Option<&str>) -> anyhow::Result<()> {
    if let Some(id) = id {
        bounded(id, 128, "run ID")?;
    }
    Ok(())
}

fn remove_manual_mark(s: &Session) -> anyhow::Result<()> {
    match std::fs::remove_file(complete_path(s)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Start a new attempt while the actual task runner owns its running mark. A failure must prevent execution; it
/// must not silently reuse an earlier verified receipt. A true continuation can inspect the current attempt.
pub fn begin_task_attempt(s: &Session, run_id: Option<&str>) -> anyhow::Result<TaskAttempt> {
    check_run_id(run_id)?;
    let _held = lock(s)?;
    let meta = task_meta(s)?;
    anyhow::ensure!(s.is_running(), "the task must own a running mark before starting an attempt");
    let mut ledger = Ledger::read(s)?;
    let attempt = TaskAttempt {
        id: new_session_id(),
        task_id: meta.session_id,
        run_id: run_id.map(str::to_string),
        started_at: now(),
        previous_reply: meta.replied,
    };
    ledger.active = Some(attempt.clone());
    ledger.reopened = false;
    ledger.completion_claim = None;
    ledger.save(s)?;
    // A pre-contract manual completion cannot become a new attempt's success.
    remove_manual_mark(s)?;
    Ok(attempt)
}

pub fn current_task_attempt(s: &Session) -> anyhow::Result<Option<TaskAttempt>> {
    let meta = task_meta(s)?;
    let ledger = Ledger::read(s)?;
    Ok((!ledger.reopened).then_some(ledger.active).flatten().filter(|a| a.task_id == meta.session_id))
}

/// Distinguish a new lifecycle (including a damaged or reopened ledger) from genuinely legacy data.
/// Read/access errors fail closed rather than recreating the old question/review heuristic.
pub fn task_lifecycle_known(s: &Session) -> bool {
    match std::fs::symlink_metadata(ledger_path(s)) {
        Ok(_) => true,
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// An actual undo/rewind or transcript edit invalidates the active receipt, even when Meta.replied did not
/// change. Preserve its history; a genuinely legacy task acquires no new ledger here.
pub fn invalidate_task_outcome(s: &Session) -> anyhow::Result<()> {
    if !task_lifecycle_known(s) {
        return Ok(());
    }
    let _held = lock(s)?;
    let meta = task_meta(s)?;
    let mut ledger = Ledger::read(s)?;
    if ledger.active.as_ref().is_some_and(|a| a.task_id == meta.session_id) && !ledger.reopened {
        ledger.reopened = true;
        remove_manual_mark(s)?;
        ledger.save(s)?;
    }
    Ok(())
}

/// Bind a schedule's run identity to an in-progress attempt once, never overwrite a different ID or settled receipt.
pub fn set_task_run_id(s: &Session, attempt_id: &str, run_id: &str) -> anyhow::Result<()> {
    check_run_id(Some(run_id))?;
    let _held = lock(s)?;
    let meta = task_meta(s)?;
    let mut ledger = Ledger::read(s)?;
    anyhow::ensure!(!ledger.reopened, "stale task attempt");
    let attempt = ledger
        .active
        .as_mut()
        .filter(|a| a.task_id == meta.session_id && a.id == attempt_id)
        .ok_or_else(|| anyhow::anyhow!("stale task attempt"))?;
    if let Some(old) = &attempt.run_id {
        anyhow::ensure!(old == run_id, "the task attempt already belongs to another run");
        return Ok(());
    }
    anyhow::ensure!(
        !ledger.receipts.iter().any(|r| r.attempt_id == attempt_id),
        "cannot change a settled task attempt"
    );
    attempt.run_id = Some(run_id.to_string());
    ledger.save(s)
}

fn success(meta: &Meta) -> bool {
    matches!(meta.status.as_str(), "idle" | "done" | "replied")
}

fn gate_free(s: &Session) -> bool {
    // A corrupt live wait mark also fails closed, while a stale mark left by a dead worker is not a live gate.
    if (s.is_running() && s.waiting_path().try_exists().unwrap_or(true)) || !s.sent().is_empty() {
        return false;
    }
    // A parent cannot resolve while a child is still executing, waiting to start, or has an unknown session.
    Links::read(&s.dir).is_ok_and(|links| {
        links.threads.iter().all(|link| {
            thread_session(&s.dir, &link.id).is_some_and(|(child, meta)| {
                !matches!(State::of(&child, &meta), State::Starting | State::Working | State::Waiting)
                    && child.sent().is_empty()
            })
        })
    })
}

fn current_success(s: &Session, meta: &Meta, receipt: &TaskReceipt) -> bool {
    success(meta) && receipt.matches_terminal(meta) && gate_free(s)
}

/// Reserve the TaskCompleted hook for automatic completion *before* invoking it. A previously reserved but
/// unresolved attempt may have already executed the hook: report a blocker, never try the hook again.
pub fn reserve_task_completion(s: &Session, attempt_id: &str) -> anyhow::Result<()> {
    let _held = lock(s)?;
    let meta = task_meta(s)?;
    let mut ledger = Ledger::read(s)?;
    anyhow::ensure!(s.is_running() && !ledger.reopened, "stale task completion");
    let attempt = ledger
        .active
        .as_ref()
        .filter(|a| a.task_id == meta.session_id && a.id == attempt_id)
        .ok_or_else(|| anyhow::anyhow!("stale task attempt"))?;
    anyhow::ensure!(
        ledger.active_receipt(&meta).is_none()
            && ledger.completion_claim.is_none()
            && success(&meta)
            && meta.replied.is_some_and(|at| at >= attempt.started_at && Some(at) != attempt.previous_reply)
            && gate_free(s),
        "task completion is not ready or was already reserved"
    );
    ledger.completion_claim = Some(attempt_id.to_string());
    ledger.save(s)
}

/// Record a validated terminal outcome while the runner still holds its mark. A retry of the identical settled
/// outcome is idempotent; a different outcome or stale callback cannot replace an attempt's receipt.
pub fn record_task_outcome(s: &Session, attempt_id: &str, outcome: TaskOutcome) -> anyhow::Result<TaskReceipt> {
    outcome.validate()?;
    let _held = lock(s)?;
    let meta = task_meta(s)?;
    let mut ledger = Ledger::read(s)?;
    anyhow::ensure!(!ledger.reopened, "stale task attempt");
    let attempt = ledger
        .active
        .as_ref()
        .filter(|a| a.task_id == meta.session_id && a.id == attempt_id)
        .ok_or_else(|| anyhow::anyhow!("stale task attempt"))?;
    if let Some(existing) = ledger.active_receipt(&meta) {
        anyhow::ensure!(
            existing.outcome == outcome && existing.matches_terminal(&meta),
            "task attempt already has a different or no-longer-current outcome"
        );
        return Ok(existing.clone());
    }
    anyhow::ensure!(s.is_running(), "record the outcome before releasing the task's running mark");
    anyhow::ensure!(
        !matches!(meta.status.as_str(), "new" | "running" | "handed_over"),
        "a task outcome needs terminal execution"
    );
    if matches!(outcome, TaskOutcome::Verified { .. } | TaskOutcome::Review { .. } | TaskOutcome::Input { .. }) {
        anyhow::ensure!(
            success(&meta)
                && meta.replied.is_some_and(|at| at >= attempt.started_at && Some(at) != attempt.previous_reply)
                && gate_free(s),
            "task outcome needs fresh successful execution without pending gates or work"
        );
    }
    let fingerprints = match &outcome {
        TaskOutcome::Verified { evidence, .. } => {
            anyhow::ensure!(
                ledger.completion_claim.as_deref() == Some(attempt_id),
                "task completion hook was not reserved"
            );
            evidence.iter().map(|e| fingerprint(s, attempt, e)).collect::<anyhow::Result<Vec<_>>>()?
        }
        TaskOutcome::Review { .. } => vec![review_fingerprint(s, &attempt.id)?],
        _ => Vec::new(),
    };
    let receipt = TaskReceipt {
        task_id: meta.session_id,
        attempt_id: attempt.id.clone(),
        run_id: attempt.run_id.clone(),
        at: now(),
        outcome,
        accepted_at: None,
        completion_error: None,
        replied_at: meta.replied,
        fingerprints,
    };
    ledger.receipts.push(receipt.clone());
    ledger.save(s)?;
    Ok(receipt)
}

pub fn current_task_outcome(s: &Session) -> anyhow::Result<Option<TaskReceipt>> {
    let meta = task_meta(s)?;
    Ok(Ledger::read(s)?.visible_receipt(&meta))
}

pub fn task_receipts(s: &Session) -> anyhow::Result<Vec<TaskReceipt>> {
    let meta = task_meta(s)?;
    Ok(Ledger::read(s)?.receipts.into_iter().filter(|r| r.task_id == meta.session_id).collect())
}

fn legacy_complete(s: &Session, meta: &Meta) -> bool {
    let Ok(raw) = std::fs::read(complete_path(s)) else { return false };
    let at = serde_json::from_slice::<serde_json::Value>(&raw).ok().and_then(|v| v["at"].as_f64()).unwrap_or(0.0);
    at >= meta.updated
}

fn complete_under(s: &Session, m: &Meta, ledger: &Ledger) -> bool {
    if s.is_running() {
        return false;
    }
    match &ledger.active {
        Some(_) => ledger.active_receipt(m).is_some_and(|r| r.resolves() && current_success(s, m, r)),
        None => legacy_complete(s, m),
    }
}

/// One atomic ledger read for the task's visible resolution and receipt. A malformed ledger cannot close a task.
pub(super) fn completion_view(s: &Session, meta: &Meta) -> (bool, Option<TaskReceipt>, Option<String>, bool) {
    let Ok(ledger) = Ledger::read(s) else { return (false, None, None, true) };
    (
        complete_under(s, meta, &ledger),
        ledger.visible_receipt(meta),
        ledger.active.as_ref().filter(|a| a.task_id == meta.session_id).map(|a| a.id.clone()),
        task_lifecycle_known(s),
    )
}

/// Verify the immutable review fingerprint against its current final reply. A missing or changed
/// version cannot be accepted; keep the blocker visible without reserving a completion hook.
fn check_review_or_block(s: &Session, meta: &Meta, ledger: &mut Ledger) -> anyhow::Result<()> {
    let receipt = ledger.active_receipt(meta).ok_or_else(|| anyhow::anyhow!("the review is no longer current"))?;
    let reference = review_reference(&receipt.attempt_id);
    let expected = receipt.fingerprints.iter().find(|f| f.reference == reference && f.sha256.is_some());
    let error = match expected {
        None => Some("This review has no recorded reply fingerprint. Request a fresh review before accepting."),
        Some(expected) => match review_fingerprint(s, &receipt.attempt_id) {
            Ok(actual) if actual == *expected => None,
            Ok(_) => Some(
                "The delivered review text changed after it was presented. Request a fresh review before accepting.",
            ),
            Err(_) => Some(
                "The delivered review text could not be read and confirmed. Request a fresh review before accepting.",
            ),
        },
    };
    if let Some(error) = error {
        if let Some(receipt) = ledger.active_receipt_mut(meta) {
            receipt.completion_error = Some(error.to_string());
            ledger.save(s)?;
        }
        anyhow::bail!("{error}");
    }
    Ok(())
}

/// Explicit review acceptance is bound to its exact attempt. A review before further work needs a task reply,
/// not Mark Complete. Other explicit unresolved outcomes cannot be silently converted to successful resolution.
/// Legacy tasks retain their existing manual behavior.
pub fn set_complete_with_hook<F>(
    s: &Session,
    complete: bool,
    expected_attempt: Option<&str>,
    hook: F,
) -> anyhow::Result<()>
where
    F: FnOnce(&Meta) -> anyhow::Result<()>,
{
    let _held = lock(s)?;
    let meta = task_meta(s)?;
    let mut ledger = Ledger::read(s)?;
    if let Some(expected) = expected_attempt {
        anyhow::ensure!(
            ledger.active.as_ref().is_some_and(|a| a.id == expected && a.task_id == meta.session_id),
            "this task attempt has changed; refresh it before deciding"
        );
    }
    if !complete {
        // Reopening a completed receipt preserves its evidence and removes only the active resolution.
        // It must not clear a live pending reason or an in-progress attempt.
        if ledger.active_receipt(&meta).is_some_and(TaskReceipt::resolves) {
            ledger.reopened = true;
            remove_manual_mark(s)?;
            ledger.save(s)?;
        } else {
            remove_manual_mark(s)?;
        }
        return Ok(());
    }
    anyhow::ensure!(!s.is_running(), "the task is still running: stop it or let it finish first");
    if complete_under(s, &meta, &ledger) {
        return Ok(());
    }
    // Explicit review acceptance must exclude a new runner *before* the potentially side-effectful hook.
    // We already hold the ledger lock; mark_running uses try_lock, so the runner's running → ledger lock order
    // cannot deadlock this ledger → try-running order. Legacy manual completion keeps its old behavior.
    let acceptance_guard = if ledger.active.is_some() {
        let receipt =
            ledger.active_receipt(&meta).cloned().ok_or_else(|| anyhow::anyhow!("this task has no settled outcome"))?;
        match &receipt.outcome {
            TaskOutcome::Review { requires_action: false, .. } => {
                anyhow::ensure!(
                    expected_attempt == Some(receipt.attempt_id.as_str()),
                    "refresh and accept the current review attempt"
                );
            }
            TaskOutcome::Review { requires_action: true, .. } => {
                anyhow::bail!("give your decision in the task so it can finish the requested action");
            }
            TaskOutcome::Input { .. } => anyhow::bail!("the task still needs input; reply in the task"),
            TaskOutcome::Blocked { .. } => anyhow::bail!("the task is blocked; resolve the blocker or stop the task"),
            TaskOutcome::Verified { .. } => anyhow::bail!("the task's verification is no longer current"),
        }
        anyhow::ensure!(current_success(s, &meta, &receipt), "the current review is no longer ready to accept");
        anyhow::ensure!(receipt.completion_error.is_none(), "the review is blocked; request a fresh review");
        check_review_or_block(s, &meta, &mut ledger)?;
        anyhow::ensure!(
            ledger.completion_claim.is_none(),
            "the completion hook was already reserved; inspect the review before another attempt"
        );
        let id = receipt.attempt_id.clone();
        let guard =
            s.mark_running().ok_or_else(|| anyhow::anyhow!("another task turn has started; refresh the review"))?;
        let current = task_meta(s)?;
        anyhow::ensure!(
            current_success(s, &current, &receipt) && current.status == meta.status,
            "the current review changed before acceptance"
        );
        check_review_or_block(s, &current, &mut ledger)?;
        ledger.completion_claim = Some(id);
        ledger.save(s)?;
        Some(guard)
    } else {
        None
    };
    // Serialize completion attempts and reserve new review acceptance before the hook. A crash after invoking
    // it may leave an unconfirmed side effect; never execute it again for that same explicit attempt.
    if let Err(e) = hook(&meta) {
        if let Some(receipt) = ledger.active_receipt_mut(&meta) {
            receipt.completion_error = Some(format!("{e:#}").chars().take(1000).collect());
            ledger.save(s)?;
        }
        return Err(e);
    }
    let current = task_meta(s)?;
    anyhow::ensure!(
        (acceptance_guard.is_some() || !s.is_running())
            && current.session_id == meta.session_id
            && current.replied == meta.replied
            && current.status == meta.status,
        "the task changed while completion was being checked"
    );
    if ledger.active_receipt(&current).is_some() {
        check_review_or_block(s, &current, &mut ledger)?;
        let receipt =
            ledger.active_receipt_mut(&current).ok_or_else(|| anyhow::anyhow!("the review is no longer current"))?;
        anyhow::ensure!(current_success(s, &current, receipt), "the current review is no longer ready to accept");
        receipt.accepted_at = Some(now());
        receipt.completion_error = None;
        ledger.save(s)?;
    } else {
        // Keep backward-compatible manual marks for legacy threads, with the same updated timestamp rule.
        anyhow::ensure!(ledger.active.is_none(), "the task has no current outcome");
        durable_write(&complete_path(s), &serde_json::to_vec(&serde_json::json!({"at": now().max(current.updated)}))?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Waiting;
    use std::cell::Cell;

    fn fixture() -> (tempfile::TempDir, Session, Session) {
        let root = tempfile::tempdir().unwrap();
        let parent = Session::create(root.path(), root.path(), &crate::Config::default()).unwrap();
        let task = Session::create(root.path(), root.path(), &crate::Config::default()).unwrap();
        super::super::adopt(
            &parent.dir,
            &parent.load_meta().unwrap(),
            &task,
            "Check data",
            crate::title::TitleSource::Task,
        )
        .unwrap();
        (root, parent, task)
    }

    fn finish(s: &Session, status: &str) -> Meta {
        let mut meta = s.load_meta().unwrap();
        meta.status = status.into();
        meta.replied = Some(now());
        // A real agent saves its transcript before declaring a terminal outcome.
        std::fs::write(s.transcript_path(), "synthetic saved reply").unwrap();
        s.save_meta(&meta).unwrap();
        s.load_meta().unwrap()
    }

    fn reply(attempt: &TaskAttempt) -> TaskOutcome {
        TaskOutcome::Verified {
            summary: "Verified reply delivered.".into(),
            evidence: vec![TaskEvidence {
                kind: TaskEvidenceKind::Reply,
                reference: format!("transcript.json#attempt={}", attempt.id),
            }],
        }
    }

    #[test]
    fn legacy_done_remains_unresolved_unless_manually_completed() {
        let (_root, parent, task) = fixture();
        let meta = finish(&task, "idle");
        let info = super::super::list(&parent.dir).pop().unwrap();
        assert_eq!(info.state, State::Done);
        assert!(!info.complete && !info.lifecycle_known);
        assert!(info.outcome.is_none() && info.attempt_id.is_none());
        let calls = Cell::new(0);
        set_complete_with_hook(&task, true, None, |_| {
            calls.set(calls.get() + 1);
            Ok(())
        })
        .unwrap();
        assert!(completion_view(&task, &meta).0);
        set_complete_with_hook(&task, true, None, |_| {
            calls.set(calls.get() + 1);
            Ok(())
        })
        .unwrap();
        assert_eq!(calls.get(), 1);
        assert!(!task_lifecycle_known(&task));
        set_complete_with_hook(&task, false, None, |_| panic!("reopen has no hook")).unwrap();
        assert!(!completion_view(&task, &meta).0);
    }

    #[test]
    fn verified_receipt_remains_complete_unread_and_survives_restart() {
        let (_root, parent, task) = fixture();
        let running = task.mark_running().unwrap();
        let attempt = begin_task_attempt(&task, Some("run-1")).unwrap();
        let meta = finish(&task, "idle");
        assert!(record_task_outcome(&task, &attempt.id, reply(&attempt)).is_err(), "completion hook must be reserved");
        reserve_task_completion(&task, &attempt.id).unwrap();
        assert!(reserve_task_completion(&task, &attempt.id).is_err());
        let receipt = record_task_outcome(&task, &attempt.id, reply(&attempt)).unwrap();
        assert_eq!(receipt.run_id.as_deref(), Some("run-1"));
        assert_eq!(receipt.fingerprints.len(), 1);
        assert_eq!(
            receipt.fingerprints[0].sha256.as_deref(),
            Some(crate::util::sha256_hex(b"synthetic saved reply").as_str())
        );
        assert!(!completion_view(&task, &meta).0, "running guard takes precedence");
        drop(running);
        assert!(task.unseen(&meta));
        let restarted = Session::open(&task.dir).unwrap();
        let info = super::super::list(&parent.dir).pop().unwrap();
        assert!(info.complete && info.lifecycle_known);
        assert_eq!(info.attempt_id.as_deref(), Some(attempt.id.as_str()));
        assert_eq!(info.outcome, Some(receipt.clone()));
        assert_eq!(current_task_outcome(&restarted).unwrap(), Some(receipt.clone()));
        assert_eq!(record_task_outcome(&restarted, &attempt.id, reply(&attempt)).unwrap(), receipt);
        assert!(
            record_task_outcome(&restarted, &attempt.id, TaskOutcome::Blocked { reason: "conflict".into() }).is_err()
        );
        assert_eq!(task_receipts(&restarted).unwrap().len(), 1);
        assert!(super::super::status_note(&parent.dir).unwrap().contains("verified complete"));
        // Metadata unrelated to the delivered reply (e.g. rename) must not lose verified completion.
        let mut renamed = restarted.load_meta().unwrap();
        renamed.title = Some("Renamed".into());
        restarted.save_meta(&renamed).unwrap();
        assert!(super::super::is_complete(&restarted, &restarted.load_meta().unwrap()));
    }

    #[test]
    fn reopen_hides_resolution_without_deleting_evidence_or_reviving_legacy_review() {
        let (_root, parent, task) = fixture();
        let running = task.mark_running().unwrap();
        let old = begin_task_attempt(&task, None).unwrap();
        finish(&task, "idle");
        reserve_task_completion(&task, &old.id).unwrap();
        let receipt = record_task_outcome(&task, &old.id, reply(&old)).unwrap();
        drop(running);
        set_complete_with_hook(&task, false, Some(&old.id), |_| panic!("no hook on reopen")).unwrap();
        let row = super::super::list(&parent.dir).pop().unwrap();
        assert!(!row.complete && row.lifecycle_known && row.outcome.is_none());
        assert_eq!(row.attempt_id.as_deref(), Some(old.id.as_str()));
        assert!(current_task_attempt(&task).unwrap().is_none());
        assert_eq!(task_receipts(&task).unwrap(), vec![receipt.clone()]);
        assert!(super::super::status_note(&parent.dir).unwrap().contains("outcome unverified"));
        assert!(record_task_outcome(&task, &old.id, reply(&old)).is_err());
        let running = task.mark_running().unwrap();
        let new = begin_task_attempt(&task, None).unwrap();
        assert_ne!(old.id, new.id);
        finish(&task, "idle");
        assert!(record_task_outcome(&task, &old.id, reply(&old)).is_err());
        reserve_task_completion(&task, &new.id).unwrap();
        record_task_outcome(&task, &new.id, reply(&new)).unwrap();
        drop(running);
        assert_eq!(task_receipts(&task).unwrap().len(), 2);
        assert_eq!(task_receipts(&task).unwrap()[0], receipt);
    }

    #[test]
    fn genuine_undo_invalidates_explicit_resolution_but_not_historical_receipt() {
        let (_root, _parent, task) = fixture();
        invalidate_task_outcome(&task).unwrap();
        assert!(!task_lifecycle_known(&task));
        let running = task.mark_running().unwrap();
        let attempt = begin_task_attempt(&task, None).unwrap();
        finish(&task, "idle");
        reserve_task_completion(&task, &attempt.id).unwrap();
        let receipt = record_task_outcome(&task, &attempt.id, reply(&attempt)).unwrap();
        drop(running);
        assert!(super::super::is_complete(&task, &task.load_meta().unwrap()));
        // The actual undo caller invalidates even if replied_at did not change.
        invalidate_task_outcome(&task).unwrap();
        assert!(task_lifecycle_known(&task));
        assert!(current_task_outcome(&task).unwrap().is_none());
        assert_eq!(task_receipts(&task).unwrap(), vec![receipt]);
        assert!(!super::super::is_complete(&task, &task.load_meta().unwrap()));
    }

    #[test]
    fn successful_turn_without_receipt_and_corrupt_ledger_fail_closed() {
        let (_root, parent, task) = fixture();
        let running = task.mark_running().unwrap();
        let attempt = begin_task_attempt(&task, None).unwrap();
        finish(&task, "idle");
        drop(running);
        let row = super::super::list(&parent.dir).pop().unwrap();
        assert!(row.lifecycle_known && !row.complete && row.outcome.is_none());
        assert_eq!(row.attempt_id.as_deref(), Some(attempt.id.as_str()));
        // A damaged record must not be overwritten or treated as an old unread review.
        std::fs::write(ledger_path(&task), b"{bad").unwrap();
        let row = super::super::list(&parent.dir).pop().unwrap();
        assert!(row.lifecycle_known && !row.complete && row.outcome.is_none() && row.attempt_id.is_none());
        let running = task.mark_running().unwrap();
        assert!(begin_task_attempt(&task, None).is_err());
        drop(running);
        assert_eq!(std::fs::read(ledger_path(&task)).unwrap(), b"{bad");
    }

    #[test]
    fn verified_resolution_refuses_failed_execution_stale_reply_gates_and_unsafe_evidence() {
        let (_root, _parent, task) = fixture();
        let running = task.mark_running().unwrap();
        let attempt = begin_task_attempt(&task, None).unwrap();
        assert!(reserve_task_completion(&task, &attempt.id).is_err(), "no new terminal reply");
        finish(&task, "error");
        assert!(reserve_task_completion(&task, &attempt.id).is_err(), "failed execution cannot resolve");
        finish(&task, "idle");
        task.mark_waiting(&Waiting { what: "Send message".into(), ..Waiting::default() });
        assert!(reserve_task_completion(&task, &attempt.id).is_err());
        task.clear_waiting();
        task.save_sent(&["one more requirement".into()]);
        assert!(reserve_task_completion(&task, &attempt.id).is_err());
        task.save_sent(&[]);
        reserve_task_completion(&task, &attempt.id).unwrap();
        let bad = TaskOutcome::Verified {
            summary: "invalid".into(),
            evidence: vec![TaskEvidence {
                kind: TaskEvidenceKind::ToolOutput,
                reference: "log/outputs/../../task.md".into(),
            }],
        };
        assert!(record_task_outcome(&task, &attempt.id, bad).is_err());
        let empty = TaskOutcome::Verified { summary: "no proof".into(), evidence: Vec::new() };
        assert!(record_task_outcome(&task, &attempt.id, empty).is_err());
        task.mark_waiting(&Waiting { what: "Approve".into(), ..Waiting::default() });
        assert!(record_task_outcome(&task, &attempt.id, reply(&attempt)).is_err());
        task.clear_waiting();
        let receipt =
            record_task_outcome(&task, &attempt.id, TaskOutcome::Blocked { reason: "outcome unknown".into() }).unwrap();
        drop(running);
        assert!(matches!(receipt.outcome, TaskOutcome::Blocked { .. }));
        assert!(!super::super::is_complete(&task, &task.load_meta().unwrap()));
    }

    fn write_review_text(s: &Session, text: &str, note: Option<&str>) {
        let mut items = vec![crate::Item::Assistant { text: text.into() }];
        if let Some(note) = note {
            items.push(crate::Item::note(note));
        }
        std::fs::write(s.transcript_path(), serde_json::to_vec(&serde_json::json!({"items": items})).unwrap()).unwrap();
    }

    fn review(s: &Session, requires_action: bool) -> TaskReceipt {
        let running = s.mark_running().unwrap();
        let attempt = begin_task_attempt(s, None).unwrap();
        finish(s, "idle");
        write_review_text(s, "Original review version", None);
        let receipt = record_task_outcome(
            s,
            &attempt.id,
            TaskOutcome::Review { reason: "Review this version".into(), requires_action },
        )
        .unwrap();
        drop(running);
        receipt
    }

    #[test]
    fn review_only_accepts_exact_attempt_and_hook_once() {
        let (_root, _parent, task) = fixture();
        let receipt = review(&task, false);
        assert!(set_complete_with_hook(&task, true, None, |_| panic!("missing version must not fire hook")).is_err());
        assert!(
            set_complete_with_hook(&task, true, Some("stale"), |_| panic!("stale version must not fire hook")).is_err()
        );
        let running = task.mark_running().unwrap();
        assert!(set_complete_with_hook(&task, true, Some(&receipt.attempt_id), |_| panic!(
            "running must not fire hook"
        ))
        .is_err());
        drop(running);
        let calls = Cell::new(0);
        set_complete_with_hook(&task, true, Some(&receipt.attempt_id), |_| {
            calls.set(calls.get() + 1);
            assert!(task.is_running());
            assert!(task.mark_running().is_none(), "acceptance excludes another runner");
            Ok(())
        })
        .unwrap();
        set_complete_with_hook(&task, true, Some(&receipt.attempt_id), |_| {
            calls.set(calls.get() + 1);
            Ok(())
        })
        .unwrap();
        assert_eq!(calls.get(), 1);
        let current = current_task_outcome(&task).unwrap().unwrap();
        assert!(current.accepted_at.is_some());
        assert!(!current.verified());
        assert!(super::super::is_complete(&task, &task.load_meta().unwrap()));
    }

    #[test]
    fn review_direct_edit_or_missing_fingerprint_rejects_before_completion_hook() {
        let (_root, _parent, task) = fixture();
        let receipt = review(&task, false);
        assert!(receipt.fingerprints[0].sha256.is_some());
        let before = task.load_meta().unwrap().replied;
        // An external editor can change the final reply without updating Meta.replied.
        write_review_text(&task, "A different reviewed version", None);
        assert_eq!(task.load_meta().unwrap().replied, before);
        assert!(set_complete_with_hook(&task, true, Some(&receipt.attempt_id), |_| panic!(
            "changed review must not run hook"
        ))
        .is_err());
        assert!(current_task_outcome(&task).unwrap().unwrap().completion_error.unwrap().contains("changed"));
        assert!(!super::super::is_complete(&task, &task.load_meta().unwrap()));
        let receipt = review(&task, false);
        let mut ledger = Ledger::read(&task).unwrap();
        ledger.receipts.last_mut().unwrap().fingerprints.clear();
        ledger.save(&task).unwrap();
        assert!(set_complete_with_hook(&task, true, Some(&receipt.attempt_id), |_| panic!(
            "missing fingerprint must not run hook"
        ))
        .is_err());
        assert!(current_task_outcome(&task).unwrap().unwrap().completion_error.unwrap().contains("no recorded"));
    }

    #[test]
    fn review_rechecks_version_after_hook_and_ignores_harmless_notes() {
        let (_root, _parent, task) = fixture();
        let receipt = review(&task, false);
        let calls = Cell::new(0);
        assert!(set_complete_with_hook(&task, true, Some(&receipt.attempt_id), |_| {
            calls.set(calls.get() + 1);
            write_review_text(&task, "Changed during hook", None);
            Ok(())
        })
        .is_err());
        let pending = current_task_outcome(&task).unwrap().unwrap();
        assert!(pending.accepted_at.is_none() && pending.completion_error.unwrap().contains("changed"));
        assert_eq!(calls.get(), 1);
        assert!(!super::super::is_complete(&task, &task.load_meta().unwrap()));
        assert!(set_complete_with_hook(&task, true, Some(&receipt.attempt_id), |_| panic!(
            "reserved hook must not repeat"
        ))
        .is_err());
        let receipt = review(&task, false);
        write_review_text(&task, "Original review version", Some("non-deliverable harness note"));
        set_complete_with_hook(&task, true, Some(&receipt.attempt_id), |_| Ok(())).unwrap();
        assert!(super::super::is_complete(&task, &task.load_meta().unwrap()));
    }

    #[test]
    fn manual_approval_does_not_bypass_pending_action_or_uncertain_hook() {
        let (_root, _parent, task) = fixture();
        let receipt = review(&task, true);
        assert!(set_complete_with_hook(&task, true, Some(&receipt.attempt_id), |_| panic!(
            "sign-off before publication is not completion"
        ))
        .is_err());
        let review_only = review(&task, false);
        let calls = Cell::new(0);
        assert!(set_complete_with_hook(&task, true, Some(&review_only.attempt_id), |_| {
            calls.set(calls.get() + 1);
            anyhow::bail!("review veto")
        })
        .is_err());
        let restarted = Session::open(&task.dir).unwrap();
        assert_eq!(current_task_outcome(&restarted).unwrap().unwrap().completion_error.as_deref(), Some("review veto"));
        assert!(set_complete_with_hook(&restarted, true, Some(&review_only.attempt_id), |_| panic!(
            "uncertain/vetoed hook must not repeat"
        ))
        .is_err());
        assert_eq!(calls.get(), 1);
        assert!(!super::super::is_complete(&restarted, &restarted.load_meta().unwrap()));
        // Emulate a crash after the durable reservation, before the hook outcome was saved.
        let new = review(&task, false);
        let mut ledger = Ledger::read(&task).unwrap();
        ledger.completion_claim = Some(new.attempt_id.clone());
        ledger.save(&task).unwrap();
        let restarted = Session::open(&task.dir).unwrap();
        let visible = current_task_outcome(&restarted).unwrap().unwrap();
        assert!(visible.completion_error.as_deref().is_some_and(|e| e.contains("not confirmed")));
        assert!(set_complete_with_hook(&restarted, true, Some(&new.attempt_id), |_| panic!(
            "reserved hook cannot be replayed"
        ))
        .is_err());
    }
}
