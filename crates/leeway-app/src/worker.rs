//! One open session runs on its own thread, because a turn blocks while the model answers and tools run. The thread
//! owns the `Agent`; the window talks to it through a channel and hears back through events.
//!
//! The app also registers an [`AppHook`] into the session's registry, using the same `Hook` extension point any
//! plugin can, to report the meter after every model turn, and an [`AppGate`] as the registry's permission gate:
//! a tool call that needs the person (every change in the Ask mode, destructive ones in the Auto mode) waits until they
//! allow or decline it in the window.

use crate::history::Entry;
use leeway_core::hooks::{Hook, TurnEvent};
use leeway_core::permission::{Gate, Mode};
use leeway_core::plugin::Registry;
use leeway_core::session::Session;
use leeway_core::{Agent, Config, Event};
use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What the window is told while a session runs.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiEvent {
    ModelCall {
        turn: u64,
    },
    Delta {
        text: String,
        reasoning: bool,
    },
    Assistant {
        text: String,
    },
    /// The person's message, sent into the open session from somewhere other than its message box (the voice
    /// panel, a side panel, another window): the window shows it as theirs. `from` is the window it was typed in,
    /// whose own message box already shows it (see [`crate::pool::with_view`]).
    Sent {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        from: Option<String>,
    },
    ToolStart {
        call_id: String,
        name: String,
        args: Value,
        output_path: String,
    },
    ToolEnd {
        call_id: String,
        name: String,
        ok: bool,
        output: String,
        outcome: leeway_core::item::ToolStatus,
        duration_s: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        evidence: Option<crate::tool_view::Evidence>,
    },
    /// `verbose`: a note the harness wrote for the model, shown only in the Verbose view.
    Note {
        text: String,
        verbose: bool,
    },
    Retry {
        reason: String,
        wait_s: f64,
        attempt: u32,
    },
    TranscriptEdit {
        before: usize,
        after: usize,
    },
    Meter {
        line: String,
    },
    /// What the session has spent and where it stands against the spend limits (see [`leeway_core::spend`]).
    Spend {
        spend: leeway_core::spend::SpendReport,
    },
    /// Reports from the session's threads came in as a message (they start a turn when the session was idle): each
    /// a [`crate::history::Entry::Report`].
    Report {
        reports: Vec<crate::history::Entry>,
    },
    /// The session's plan changed (see [`leeway_core::plan`]); None: it has none now.
    Plan {
        plan: Option<leeway_core::plan::Plan>,
    },
    /// Files became the session's artifacts (see [`leeway_core::artifact`]).
    Artifacts {
        added: Vec<leeway_core::artifact::Entry>,
    },
    /// Hook handlers ran for one event: one row each (see [`leeway_core::hooks::HandlerRun`]), and what they said
    /// for the person (system messages, failure notices, why the turn stopped).
    Hook {
        event: String,
        runs: Vec<leeway_core::hooks::HandlerRun>,
        messages: Vec<String>,
    },
    /// A hook with a `statusMessage` is running: shown as the activity line until a `None`.
    HookStatus {
        text: Option<String>,
    },
    /// A tool call waits for the person. `reason` is the Auto mode's check (None in the Ask mode).
    Approval {
        approval_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        call_id: Option<String>,
        tool: String,
        args: Value,
        reason: Option<String>,
    },
    ApprovalDone {
        approval_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        call_id: Option<String>,
        allowed: bool,
    },
    Permission {
        mode: String,
        own: bool,
    },
    Session {
        id: String,
        title: Option<String>,
        dir: String,
        /// The branch of its own git worktree, when it works in one.
        #[serde(skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
    },
    /// The session moved into a git worktree of its own and works in `workdir` from now on.
    Worktree {
        workdir: String,
        branch: String,
    },
    /// The model the session uses now, after a switch from the message box.
    Model {
        provider: String,
        model: String,
    },
    /// The model named the session (once, after its first reply).
    Title {
        id: String,
        title: String,
    },
    TurnEnd {
        status: String,
        ok: bool,
        summary: String,
        meter: String,
    },
    /// A likely next message, offered in the message box when prompt suggestions are on.
    Suggestion {
        text: String,
        meter: String,
    },
    /// The whole chat again, after an undo changed it.
    History {
        entries: Vec<Entry>,
        meter: String,
    },
    /// An undo or compaction finished; the session is ready for the next message.
    Idle {
        meter: String,
    },
    /// What the activity panel shows: the session's instructions, memory, folders and context use (see
    /// [`leeway_core::activity`]). Sent when a session opens and after every turn, undo and compaction.
    Activity {
        activity: Value,
    },
    Error {
        message: String,
    },
}

impl From<&Event> for UiEvent {
    fn from(ev: &Event) -> UiEvent {
        match ev {
            Event::ModelCall { turn } => UiEvent::ModelCall { turn: *turn },
            Event::Delta { text, reasoning } => UiEvent::Delta { text: text.clone(), reasoning: *reasoning },
            Event::Assistant { text } => UiEvent::Assistant { text: text.clone() },
            Event::ToolStart { call_id, name, args, output_path } => UiEvent::ToolStart {
                call_id: call_id.clone(),
                name: name.clone(),
                args: crate::tool_view::args(name, args),
                output_path: output_path.display().to_string(),
            },
            Event::ToolEnd { call_id, name, ok, output, outcome, duration_s } => UiEvent::ToolEnd {
                call_id: call_id.clone(),
                name: name.clone(),
                ok: *ok,
                output: crate::tool_view::output(output),
                outcome: *outcome,
                duration_s: *duration_s,
                evidence: crate::tool_view::evidence(name, output, *outcome),
            },
            Event::Note { text } => {
                UiEvent::Note { text: leeway_log::redact::ui_text(text), verbose: crate::history::verbose_note(text) }
            }
            Event::Retry { reason, wait_s, attempt } => {
                UiEvent::Retry { reason: leeway_log::redact::ui_text(reason), wait_s: *wait_s, attempt: *attempt }
            }
            Event::TranscriptEdit { before, after, .. } => UiEvent::TranscriptEdit { before: *before, after: *after },
            Event::Spend { report } => UiEvent::Spend { spend: report.clone() },
            Event::Report { text } => UiEvent::Report { reports: crate::history::reports(text) },
            Event::Plan { plan } => UiEvent::Plan { plan: plan.clone() },
            Event::Artifacts { added } => UiEvent::Artifacts { added: added.clone() },
            Event::Hook { event, runs, messages } => UiEvent::Hook {
                event: event.clone(),
                runs: runs.iter().map(crate::tool_view::hook_run).collect(),
                messages: messages.iter().map(|m| leeway_log::redact::ui_text(m)).collect(),
            },
            Event::HookStatus { text } => {
                UiEvent::HookStatus { text: text.as_deref().map(leeway_log::redact::ui_text) }
            }
            Event::Worktree { workdir, branch, .. } => {
                UiEvent::Worktree { workdir: workdir.display().to_string(), branch: branch.clone() }
            }
        }
    }
}

pub type Emit = Arc<dyn Fn(UiEvent) + Send + Sync>;

/// State shared between the window's commands and the session thread.
pub struct Shared {
    /// The running agent's cancel flag, once the agent exists.
    pub cancel: Mutex<Option<Arc<AtomicBool>>>,
    /// The running agent's hand-over flag, once the agent exists (see [`Shared::hand_over`]).
    pub hand_over: Mutex<Option<Arc<AtomicBool>>>,
    /// The turn is being handed to another program: a wait for the person's yes ends, to be asked there.
    pub handing_over: AtomicBool,
    /// The answer channel of a tool call waiting for approval.
    pub pending: Mutex<Option<PendingApproval>>,
    /// The permission mode in Settings ([`Mode::as_u8`]), followed mid-session too, until the session picks its own.
    pub approve: Arc<AtomicU8>,
    /// Explicit session policy and its underlying default, serialized with creation of a new chat.
    pub(crate) permissions: Mutex<crate::session_permissions::State>,
    /// Suggest the next message after each turn (follows the setting).
    pub suggest: Arc<AtomicBool>,
    /// Have the model name the session after its first reply (follows the setting).
    pub titles: Arc<AtomicBool>,
    /// A turn is running.
    pub busy: AtomicBool,
    /// Voice mode is on in this session: its worker stays while the conversation goes on (see [`VoiceCmd`]).
    pub voice: AtomicBool,
    /// A saved session's agent is starting (see [`Start::Open`]): its activity report comes once it has.
    pub starting: AtomicBool,
    /// The session's thread has finished: its agent has started (or failed to) and been let go.
    pub ended: AtomicBool,
    /// The latest activity report of the session, for the panel (see [`UiEvent::Activity`]).
    pub activity: Mutex<Option<Value>>,
    /// The session's id, once it has one (a new session gets it with its first message).
    pub session_id: Mutex<Option<String>>,
    /// The worktree the session moved into while open (see [`leeway_core::worktree::ask_move`]): its working folder
    /// there, and the folders its panels show then. None: where it was opened.
    pub moved: Mutex<Option<Moved>>,
    /// The tool call waiting for approval, as the window's approval prompt shows it, for a window that opens the
    /// session while it waits.
    pub asking: Mutex<Option<Value>>,
    /// The running agent's steering queue: a message sent while a turn runs is added before its next model call,
    /// and kept with the session until then (see [`leeway_core::session::Session::sent`]).
    pub steer: Mutex<Option<leeway_core::agent::Sender>>,
    /// Called on the session's thread after each command, once the session is idle (the thread pool lets a
    /// background session go then).
    pub after: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    pub emit: Emit,
}

/// The identity and answer channel are one lock-protected pending request. A stale card cannot
/// answer a different request merely because it belongs to the same worker.
pub struct PendingApproval {
    approval_id: String,
    call_id: Option<String>,
    sender: Sender<bool>,
}

/// Where a session moved to while open (see [`Shared::moved`]).
#[derive(Clone, Debug)]
pub struct Moved {
    /// Its working folder in its worktree.
    pub dir: PathBuf,
    /// The folders its panels show besides ([`crate::worktrees::folders`]).
    pub folders: Vec<PathBuf>,
    /// The worktree's branch.
    pub branch: String,
}

impl Shared {
    fn global_mode(&self) -> Mode {
        Mode::from_u8(self.approve.load(Ordering::SeqCst))
    }

    /// This session's permission mode: its own valid pick, else the current policy.
    pub fn mode(&self) -> Mode {
        self.permission_state().0
    }

    pub fn permission_state(&self) -> (Mode, bool) {
        self.permissions.lock().unwrap_or_else(|e| e.into_inner()).mode(self.global_mode())
    }

    pub(crate) fn bind_permissions(&self, project: Option<&str>, session: Option<&Session>, inherited: Option<Mode>) -> anyhow::Result<()> {
        self.permissions.lock().unwrap_or_else(|e| e.into_inner()).bind(project, session, self.global_mode(), inherited)
    }

    /// Serialize a pick with the first saved session identity, so it cannot be lost when the worker starts.
    pub fn choose_permission(&self, mode: Mode) -> anyhow::Result<()> {
        let mut permissions = self.permissions.lock().unwrap_or_else(|e| e.into_inner());
        let id = self.session_id.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let session = match id {
            Some(id) => Some(Session::find_exact(&Session::root(), &id).ok_or_else(|| anyhow::anyhow!("the conversation no longer exists"))?),
            None => None,
        };
        permissions.choose(session.as_ref(), mode, self.global_mode())?;
        drop(permissions);
        self.emit_permission();
        Ok(())
    }

    fn materialize_permission(&self, session: &Session, id: &str) -> anyhow::Result<()> {
        let mut permissions = self.permissions.lock().unwrap_or_else(|e| e.into_inner());
        permissions.materialize(session, self.global_mode())?;
        *self.session_id.lock().unwrap_or_else(|e| e.into_inner()) = Some(id.to_string());
        Ok(())
    }

    pub(crate) fn refresh_permission_policy(&self) {
        self.permissions.lock().unwrap_or_else(|e| e.into_inner()).policy_changed(self.global_mode());
        self.emit_permission();
    }

    pub(crate) fn restore_permission_after_open(&self) {
        self.permissions.lock().unwrap_or_else(|e| e.into_inner()).restore_after_open(self.global_mode());
    }

    pub(crate) fn emit_permission(&self) {
        let (mode, own) = self.permission_state();
        (self.emit)(UiEvent::Permission { mode: mode.as_str().into(), own });
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|c| c.load(Ordering::SeqCst))
    }

    /// End the running turn before its next model call, so that the program that takes over carries it on: the
    /// tools running finish first, and a wait for the person's yes ends.
    pub fn hand_over(&self) {
        self.handing_over.store(true, Ordering::SeqCst);
        if let Some(h) = self.hand_over.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            h.store(true, Ordering::SeqCst);
        }
    }

    pub fn interrupt(&self) {
        if let Some(c) = self.cancel.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            c.store(true, Ordering::SeqCst);
        }
    }

    /// Add `text` to the running turn: it reaches the model before its next call. False when no turn can take it.
    pub fn steer(&self, text: &str) -> bool {
        match self.steer.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            Some(q) => {
                q.send(text);
                true
            }
            None => false,
        }
    }

    /// The session's folder, once it has one.
    pub fn session(&self) -> Option<Session> {
        let id = self.session_id.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
        Session::find_exact(&Session::root(), &id)
    }

    /// Answer the tool call waiting for approval. Returns whether one was waiting.
    pub fn answer(&self, allow: bool) -> bool {
        self.answer_call(allow, None)
    }

    /// An ID-aware client must answer exactly the request it saw. Compare the identity and take
    /// the sender under the same lock; legacy callers and internal cancellation may omit it.
    pub fn answer_call(&self, allow: bool, expected: Option<&str>) -> bool {
        self.answer_request(allow, expected, None)
    }

    // Provider call ids are scoped to their model response. An approval id is unique per actual gate request,
    // so a stale card cannot authorize a different invocation even when a provider reuses call_0.
    pub fn answer_request(&self, allow: bool, expected_call: Option<&str>, expected_approval: Option<&str>) -> bool {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(id) = expected_call {
            if pending.as_ref().and_then(|p| p.call_id.as_deref()) != Some(id) {
                return false;
            }
        }
        if let Some(id) = expected_approval {
            if pending.as_ref().map(|p| p.approval_id.as_str()) != Some(id) {
                return false;
            }
        }
        match pending.take() {
            Some(p) => p.sender.send(allow).is_ok(),
            None => false,
        }
    }
}

pub struct AppHook {
    pub shared: Arc<Shared>,
}

impl Hook for AppHook {
    fn name(&self) -> String {
        "Leeway app (meter)".into()
    }

    /// Nothing that holds a turn up, so it stays out of hook stats: the meter after each model turn is the app's own
    /// (tool calls go through the [`AppGate`]).
    fn handles(&self, _event: &str) -> bool {
        false
    }

    fn post_turn(&self, ev: &TurnEvent<'_>) {
        (self.shared.emit)(UiEvent::Meter { line: ev.status_line.to_string() });
    }
}

/// The session's permission gate: follows the session's mode, and holds a tool call that needs the person until they
/// allow or decline it in the window.
pub struct AppGate {
    pub shared: Arc<Shared>,
}

impl Gate for AppGate {
    fn mode(&self) -> Mode {
        self.shared.mode()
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
        self.ask_call_status(tool, args, reason, None)
    }

    fn ask_call_status(
        &self,
        tool: &str,
        args: &Value,
        reason: Option<&str>,
        call_id: Option<&str>,
    ) -> Option<(leeway_core::item::ToolStatus, String)> {
        use leeway_core::item::ToolStatus;
        static NEXT_APPROVAL: AtomicU64 = AtomicU64::new(1);
        let approval_id =
            format!("{}-{}", leeway_core::util::new_session_id(), NEXT_APPROVAL.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = mpsc::channel();
        *self.shared.pending.lock().unwrap_or_else(|e| e.into_inner()) = Some(PendingApproval {
            approval_id: approval_id.clone(),
            call_id: call_id.map(str::to_string),
            sender: tx,
        });
        // Said in the session's folder too, so every window can count what waits on the person.
        let session = self.shared.session();
        if let Some(s) = &session {
            let what = args.get("description").or_else(|| args.get("command")).and_then(Value::as_str).unwrap_or("");
            s.mark_waiting(&leeway_core::session::Waiting {
                tool: tool.to_string(),
                what: leeway_log::redact::ui_text(what).chars().take(160).collect(),
                reason: reason.map(leeway_log::redact::ui_text),
                since: leeway_core::util::now(),
            });
        }
        let ev = UiEvent::Approval {
            approval_id: approval_id.clone(),
            call_id: call_id.map(str::to_string),
            tool: tool.to_string(),
            args: crate::tool_view::args(tool, args),
            reason: reason.map(leeway_log::redact::ui_text),
        };
        *self.shared.asking.lock().unwrap_or_else(|e| e.into_inner()) = serde_json::to_value(&ev).ok();
        (self.shared.emit)(ev);
        let answer = loop {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(a) => break Some(a),
                Err(RecvTimeoutError::Timeout)
                    if !self.shared.cancelled() && !self.shared.handing_over.load(Ordering::SeqCst) =>
                {
                    continue;
                }
                Err(_) => break None,
            }
        };
        self.shared.pending.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.shared.asking.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(s) = &session {
            s.clear_waiting();
        }
        (self.shared.emit)(UiEvent::ApprovalDone {
            approval_id,
            call_id: call_id.map(str::to_string),
            allowed: answer == Some(true),
        });
        match answer {
            Some(true) => None,
            Some(false) => Some((ToolStatus::Declined, "the person declined this tool call in the app".into())),
            None if self.shared.handing_over.load(Ordering::SeqCst) => Some((
                ToolStatus::NotRun,
                "Leeway was updated while this waited for the person's yes; it was not run. Call it again to ask \
                 again."
                    .into(),
            )),
            None => {
                Some((ToolStatus::Cancelled, "the person interrupted the turn before approving this tool call".into()))
            }
        }
    }
}

/// How a session thread starts.
pub enum Start {
    /// A new session in `workdir`. Its directory is created when the first message is sent.
    New { config: Box<Config>, workdir: PathBuf, project: Option<String> },
    /// An existing session, already opened.
    Resume(Box<Agent>),
    /// An existing session the window shows from its saved transcript while its agent starts here, on the session's
    /// own thread: its tools, MCP servers and model can take seconds, and the window shouldn't wait for them.
    /// `shown` is how many items the window was given; when starting the agent changes them (calls left without a
    /// result, messages a stopped program never took in), the window gets the new history.
    Open { session: Session, config: Box<Config>, shown: usize },
}

pub enum Cmd {
    Send(String),
    /// A message the person said out loud in talking mode (see [`leeway_core::agent::Agent::submit_spoken`]).
    Say(String),
    /// Take in the reports the session's threads sent, in a turn of their own (nothing when none is waiting).
    Wake,
    /// Start a bot's chat with its greeting (see [`leeway_core::bot::intro`]); nothing once the chat has started.
    Introduce,
    /// Carry on a turn the program running it stopped in the middle of (see [`leeway_core::Agent::carry_on`]).
    CarryOn,
    /// Take back the last message: the transcript, and the files the agent changed in that turn.
    Undo,
    /// Send the person's message number `message` (from 0; `text` is the message as the window shows it, see
    /// [`crate::history::message_point`]) again as `new_text`, in place: first go back to just before it, the
    /// transcript and the files as undo does, dropping it and everything after it.
    Edit {
        message: usize,
        text: String,
        new_text: String,
    },
    /// Summarize the older part of the context now.
    Compact,
    /// Use another model from the next model call on.
    SetModel(Switch),
    /// Voice mode on a speech-to-speech model.
    Voice(VoiceCmd),
}

/// Voice mode: a speech-to-speech model hears the person and answers out loud over its own live connection, and the
/// session keeps the record, as for any chat (see [`leeway_core::Agent::record_heard`]).
pub enum VoiceCmd {
    /// Voice mode starts: the session switches to the speech-to-speech model `model`, and `reply` gets what the live
    /// connection needs.
    Start { model: Switch, reply: Sender<Result<VoiceStart, String>> },
    /// What the person said.
    Heard(String),
    /// What the person typed while talking; `show`: the window hasn't shown it yet.
    Typed { text: String, show: bool },
    /// What the model said back.
    Said(String),
    /// Run a tool the model called: its result goes back on `reply`. Tasks and subagents it starts run on `text`, the
    /// model the session used before voice mode, since the speech model only talks.
    Tool { call_id: String, name: String, arguments: String, text: Switch, reply: Sender<String> },
    /// Voice mode ends: the session goes back to model `back`, the one it used before.
    End { back: Option<Switch> },
}

/// What a speech-to-speech model starts with: the session's instructions for talking, the conversation so far (each
/// message's words, and whether the person wrote it), the tools, and the model the session used before.
pub struct VoiceStart {
    pub instructions: String,
    pub history: Vec<(bool, String)>,
    pub tools: Vec<leeway_core::tool::ToolSpec>,
    pub before: Switch,
}

/// A switch to another model. Connection overrides are used only when the provider changes: they belong to
/// the destination provider, never the provider being left.
#[derive(Clone, Debug)]
pub struct Switch {
    pub provider: String,
    pub model: String,
    pub api_base: Option<String>,
    pub api_key_env: Option<String>,
    pub headers: std::collections::BTreeMap<String, String>,
    pub request_extra: Option<Value>,
    pub pricing_per_token: Option<leeway_core::meter::Pricing>,
    pub context_window: Option<u64>,
    fresh: Option<FreshProvider>,
    space_revision: Option<u64>,
}

#[derive(Clone)]
struct FreshProvider {
    factory: Arc<dyn leeway_core::provider::ProviderFactory>,
    entry: Option<Value>,
}

impl std::fmt::Debug for FreshProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FreshProvider")
    }
}

impl Switch {
    /// Use settings only if they belong to the destination provider.
    pub fn for_model(config: &Config, provider: &str, model: &str) -> Self {
        let same_model = config.provider == provider && config.model == model;
        let mut c = config.clone();
        c.select_provider(provider);
        Self {
            provider: provider.into(),
            model: model.into(),
            api_base: c.api_base,
            api_key_env: c.api_key_env,
            headers: c.headers,
            request_extra: c.request_extra,
            pricing_per_token: if same_model { c.pricing_per_token } else { None },
            context_window: if same_model { c.context_window } else { None },
            fresh: None,
            space_revision: config.space.as_ref().map(|_| config.space_resource_version),
        }
    }

    /// An explicit picker switch uses the selected provider's latest factory and model definitions.
    pub(crate) fn with_provider(
        mut self,
        factory: Arc<dyn leeway_core::provider::ProviderFactory>,
        entry: Option<Value>,
    ) -> Self {
        self.fresh = Some(FreshProvider { factory, entry });
        self
    }
}

/// `config` with `switch` applied.
pub fn switched(config: &Config, switch: &Switch) -> Config {
    let mut c = config.clone();
    if c.provider != switch.provider {
        c.select_provider(&switch.provider);
        c.api_base = switch.api_base.clone();
        c.api_key_env = switch.api_key_env.clone();
        c.headers = switch.headers.clone();
        c.request_extra = switch.request_extra.clone();
        c.pricing_per_token = switch.pricing_per_token.clone();
        c.context_window = switch.context_window;
    }
    if let Some(fresh) = &switch.fresh {
        if let Some(entry) = &fresh.entry {
            c.providers.insert(switch.provider.clone(), entry.clone());
        } else {
            c.providers.remove(&switch.provider);
        }
    }
    c.model = switch.model.clone();
    c
}

/// Builds the registry for a session: core parts, providers, enabled plugins and the app's hook.
pub type RegistryFn = Arc<dyn Fn(&Config, &std::path::Path) -> anyhow::Result<Registry> + Send + Sync>;

pub fn spawn(start: Start, shared: Arc<Shared>, make_registry: RegistryFn) -> Sender<Cmd> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("leeway-session".into())
        .spawn(move || {
            let done = shared.clone();
            run(start, rx, shared, make_registry);
            done.ended.store(true, Ordering::SeqCst);
        })
        .expect("spawn the session thread");
    tx
}

/// Open an existing session as the CLI's `--resume` does: the person's config.json, then the session's own.
pub fn open_agent(session: Session, make_registry: &RegistryFn) -> anyhow::Result<Agent> {
    let owner = session.load_meta()?.space;
    let _claim = owner.as_deref().map(|id| space_claim(id, false)).transpose()?;
    let (config, workdir) = resume_config(&session)?;
    crate::worktrees::restore(&config)?;
    let registry = make_registry(&config, &workdir)?;
    Agent::new(config, session, registry)
}

/// The settings an existing session opens with, and the folder it works in: the person's config.json, then the
/// session's own, then its project's MCP servers and plugins as they are now (so a change to them reaches its
/// sessions). Reads files only; nothing is started.
pub fn resume_config(session: &Session) -> anyhow::Result<(Config, PathBuf)> {
    let home = Config::read_layer(&leeway_core::config::home().join("config.json"))?;
    let own = Config::read_layer(&session.config_path())?;
    let mut config = Config::layered(&[home, own])?;
    let meta = session.load_meta()?;
    use leeway_core::config::WorkspaceOwner;
    let selected_model = match meta.workspace_owner()? {
        WorkspaceOwner::Standalone => None,
        WorkspaceOwner::Project(id) => {
            let store = leeway_core::project::Projects::load(&leeway_core::project::default_path())?;
            let p = store.get(id).ok_or_else(|| anyhow::anyhow!("the session's Project no longer exists"))?;
            p.apply(&mut config);
            p.model.clone()
        }
        WorkspaceOwner::Space(id) => {
            let store = leeway_core::space::Spaces::load(&leeway_core::space::default_path())?;
            let space = store.get(id).ok_or_else(|| anyhow::anyhow!("the session's Space no longer exists"))?;
            space.apply(&mut config)?;
            space.model.clone()
        }
    };
    // A session left on a speech-to-speech model opens on its owner's text model.
    if leeway_voice::is_speech_model(&config.model) {
        config = switched(&config, &text_model_value(selected_model.as_deref())?);
    }
    let workdir = config.workdir.clone().unwrap_or(meta.cwd);
    Ok((config, workdir))
}

/// The model a chat in `project` uses for text: the project's own, else the one in the person's settings.
pub fn text_model(project: Option<&leeway_core::project::Project>) -> anyhow::Result<Switch> {
    text_model_value(project.and_then(|p| p.model.as_deref()))
}

pub(crate) fn text_model_value(model: Option<&str>) -> anyhow::Result<Switch> {
    let home = leeway_core::config::home();
    let settings = crate::settings::DesktopSettings::load(&home);
    let cfg = Config::layered(&[Config::read_layer(&home.join("config.json"))?, settings.layer()])?;
    let own = model.and_then(|v| v.split_once('/'));
    if let Some((provider, model)) = own.map(|(p, m)| (p.trim(), m.trim())) {
        if !provider.is_empty() && !model.is_empty() && !leeway_voice::is_speech_model(model) {
            return Ok(Switch::for_model(&cfg, provider, model));
        }
    }
    Ok(Switch::for_model(&cfg, &cfg.provider, &cfg.model))
}

/// Whether a session belongs to a live Space, a Bot, or is genuinely standalone.
pub(crate) fn active_owner(
    m: &leeway_core::session::Meta,
    projects: &leeway_core::project::Projects,
    spaces: &leeway_core::space::Spaces,
) -> bool {
    use leeway_core::config::WorkspaceOwner;
    match m.workspace_owner() {
        Ok(WorkspaceOwner::Standalone) => true,
        Ok(WorkspaceOwner::Project(id)) => projects.get(id).is_some_and(|p| p.is_bot()),
        Ok(WorkspaceOwner::Space(id)) => spaces.get(id).is_some_and(|s| s.workdir.is_local()),
        Err(_) => false,
    }
}

pub(crate) fn require_active_owner(m: &leeway_core::session::Meta) -> anyhow::Result<()> {
    use leeway_core::config::WorkspaceOwner;
    match m.workspace_owner()? {
        WorkspaceOwner::Standalone => Ok(()),
        WorkspaceOwner::Project(id) => {
            let store = leeway_core::project::Projects::load(&leeway_core::project::default_path())?;
            anyhow::ensure!(store.get(id).is_some(), "the session's Project no longer exists");
            Ok(())
        }
        WorkspaceOwner::Space(id) => {
            let store = leeway_core::space::Spaces::load(&leeway_core::space::default_path())?;
            anyhow::ensure!(store.get(id).is_some_and(|s| s.workdir.is_local()), "the session's Space is missing or belongs to another computer");
            Ok(())
        }
    }
}

/// A retained worker and Space removal share a cross-process claim. Check
/// ownership *after* acquiring it: a remove racing a queued turn either wins
/// before any work starts, or is refused while that turn owns a shared claim.
pub(crate) fn space_claim(id: &str, removing: bool) -> anyhow::Result<std::fs::File> {
    leeway_core::space::claim(id, removing)
}


/// Start the agent of a session the window already shows (see [`Start::Open`]): the window hears of a history the
/// start changed, and of a start that failed. The session is kept for another try when the next message comes.
fn open_shown(session: &Session, shown: usize, shared: &Arc<Shared>, make_registry: &RegistryFn) -> Option<Agent> {
    match open_agent(session.clone(), make_registry) {
        Ok(mut a) => {
            attach(&mut a, shared);
            if a.items.len() != shown {
                let (entries, meter) = snapshot(&a);
                (shared.emit)(UiEvent::History { entries, meter });
            }
            publish_activity(&a, shared);
            Some(a)
        }
        Err(e) => {
            (shared.emit)(UiEvent::Error { message: format!("could not open the session: {e:#}") });
            None
        }
    }
}

/// What the chat shows for an opened agent: its entries and its meter.
pub fn snapshot(agent: &Agent) -> (Vec<Entry>, String) {
    let (entries, last) = crate::history::entries(&agent.items);
    let meter = last.unwrap_or_else(|| agent.meta.meter.status_line(agent.context_limit(), agent.meta.meter.elapsed_s));
    (entries, meter)
}

/// Work out the activity report, keep it for the panel's next ask, and send it to the window.
pub fn publish_activity(agent: &Agent, shared: &Shared) {
    let mut activity = serde_json::to_value(leeway_core::activity::report(agent)).unwrap_or(Value::Null);
    // A new session has no saved copy until its first message, so it has no id or folder yet.
    let saved = !agent.items.is_empty();
    add_session_info(
        &mut activity,
        saved.then_some(agent.meta.session_id.as_str()),
        saved.then_some(agent.session.dir.as_path()),
        saved.then_some(agent.meta.created),
        agent.meta.project.as_deref(),
        agent.meta.space.as_deref(),
        agent.meta.forked_from.as_deref(),
    );
    *shared.activity.lock().unwrap_or_else(|e| e.into_inner()) = Some(activity.clone());
    (shared.emit)(UiEvent::Activity { activity });
}

/// Add the details the activity panel shows about the session itself under `session`: its id, folder, when it
/// started, the session it was forked from, and its project (id and name).
pub fn add_session_info(
    activity: &mut Value,
    id: Option<&str>,
    dir: Option<&std::path::Path>,
    created: Option<f64>,
    project: Option<&str>,
    space: Option<&str>,
    forked_from: Option<&str>,
) {
    let Some(obj) = activity.as_object_mut() else { return };
    let project = project.map(|id| {
        let name = leeway_core::project::Projects::load(&leeway_core::project::default_path())
            .ok()
            .and_then(|ps| ps.find(id).ok().map(|p| p.name.clone()));
        serde_json::json!({"id": id, "name": name})
    });
    let space = space.map(|id| {
        let name = leeway_core::space::Spaces::load(&leeway_core::space::default_path())
            .ok()
            .and_then(|all| all.get(id).map(|s| s.name.clone()));
        serde_json::json!({"id": id, "name": name})
    });
    obj.insert(
        "session".into(),
        serde_json::json!({
            "id": id,
            "dir": dir.map(|d| d.display().to_string()),
            "created": created,
            "forked_from": forked_from,
            "project": project,
            "space": space,
        }),
    );
}

fn attach(agent: &mut Agent, shared: &Arc<Shared>) {
    let emit = shared.emit.clone();
    agent.set_spend_book(leeway_core::spend::SpendBook::default_book());
    let moved = shared.clone();
    agent.set_observer(move |ev| {
        // A session that moved into its own worktree: the panels follow it there (see Shared::moved).
        if let Event::Worktree { workdir, branch, folders } = ev {
            *moved.moved.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(Moved { dir: workdir.clone(), folders: folders.clone(), branch: branch.clone() });
        }
        emit(UiEvent::from(ev))
    });
    *shared.cancel.lock().unwrap_or_else(|e| e.into_inner()) = Some(agent.cancel_handle());
    *shared.hand_over.lock().unwrap_or_else(|e| e.into_inner()) = Some(agent.hand_over_handle());
    *shared.steer.lock().unwrap_or_else(|e| e.into_inner()) = Some(agent.sender());
    (shared.emit)(UiEvent::Spend { spend: agent.spend_report() });
}

fn run(start: Start, rx: Receiver<Cmd>, shared: Arc<Shared>, make_registry: RegistryFn) {
    let emit = shared.emit.clone();
    // A session shown before its agent started, whose start failed: tried again with the next message.
    let mut reopen: Option<(Session, usize)> = None;
    let (mut agent, mut pending) = match start {
        Start::Resume(mut a) => {
            attach(&mut a, &shared);
            publish_activity(&a, &shared);
            (Some(*a), None)
        }
        Start::Open { session, shown, .. } => {
            let a = open_shown(&session, shown, &shared, &make_registry);
            shared.starting.store(false, Ordering::SeqCst);
            if a.is_none() {
                reopen = Some((session, shown));
            }
            (a, None)
        }
        Start::New { config, workdir, project } => (None, Some((*config, workdir, project))),
    };
    // A new session starts its tools (MCP servers above all, which can take seconds) while the person types, so the
    // first message doesn't wait for them. The model can still change before then; the tools don't depend on it.
    // Keep explicit model-pick factories that arrived after the new session snapshot.
    // Standalone/Bot warming is unchanged. Space resources can change while a chat is
    // empty, so do not start a Space MCP/registry until its first claimed command.
    let mut warm_providers = std::collections::BTreeMap::new();
    let mut warm = pending.as_ref().filter(|(config, _, _)| config.space.is_none()).map(|(config, workdir, _)| {
        let (make, config, workdir) = (make_registry.clone(), config.clone(), workdir.clone());
        std::thread::Builder::new().name("leeway-session-tools".into()).spawn(move || make(&config, &workdir))
    });
    for cmd in rx {
        // Keep the shared claim alive through the entire command, including queued
        // follow-up turns and post-turn model calls, not just the initial check.
        let owner = agent
            .as_ref()
            .and_then(|a| a.meta.space.clone())
            .or_else(|| pending.as_ref().and_then(|(config, _, _)| config.space.clone()));
        let owner = match (owner, &reopen) {
            (None, Some((session, _))) => match session.load_meta() {
                Ok(meta) => Ok(meta.space),
                Err(e) => Err(e),
            },
            (owner, _) => Ok(owner),
        };
        let _space_claim = match owner.and_then(|id| id.as_deref().map(|id| space_claim(id, false)).transpose()) {
            Ok(claim) => claim,
            Err(e) => {
                emit(UiEvent::Error { message: format!("{e:#}") });
                shared.busy.store(false, Ordering::SeqCst);
                after(&shared);
                continue;
            }
        };
        // Refresh retained idle workers and pending chats under the same claim as execution.
        // A failed rebind is a failed command, never a fallback to stale tools.
        let refresh = (|| -> anyhow::Result<()> {
            if let Some(a) = agent.as_mut() {
                if let Some(id) = a.config.space.as_deref() {
                    let store = leeway_core::space::Spaces::load(&leeway_core::space::default_path())?;
                    let space = store.get(id).ok_or_else(|| anyhow::anyhow!("the Space no longer exists"))?;
                    if space.resource_version != a.config.space_resource_version {
                        let mut cfg = a.config.clone();
                        space.apply(&mut cfg)?;
                        let reg = make_registry(&cfg, a.workdir())?;
                        a.rebind_space_resources(cfg, reg)?;
                        publish_activity(a, &shared);
                    }
                }
            }
            if let Some((cfg, _, _)) = pending.as_mut() {
                if let Some(id) = cfg.space.as_deref() {
                    let store = leeway_core::space::Spaces::load(&leeway_core::space::default_path())?;
                    let space = store.get(id).ok_or_else(|| anyhow::anyhow!("the Space no longer exists"))?;
                    if cfg.space_resource_version != space.resource_version {
                        warm_providers.clear();
                    }
                    space.apply(cfg)?;
                }
            }
            Ok(())
        })();
        if let Err(e) = refresh {
            emit(UiEvent::Error { message: format!("could not refresh Space resources: {e:#}") });
            shared.busy.store(false, Ordering::SeqCst);
            after(&shared);
            continue;
        }
        if agent.is_none() {
            if let Some((session, shown)) = reopen.take() {
                agent = open_shown(&session, shown, &shared, &make_registry);
                if agent.is_none() {
                    reopen = Some((session, shown));
                    shared.busy.store(false, Ordering::SeqCst);
                    after(&shared);
                    continue;
                }
            }
        }
        let cmd = match cmd {
            Cmd::Voice(v) => {
                voice(agent.as_mut(), &shared, v);
                after(&shared);
                continue;
            }
            cmd => cmd,
        };
        let (text, spoken) = match cmd {
            Cmd::Voice(_) => continue,
            Cmd::Send(text) => (text, false),
            Cmd::Say(text) => (text, true),
            Cmd::Wake | Cmd::Introduce | Cmd::CarryOn => {
                if let Some(a) = agent.as_mut() {
                    shared.busy.store(true, Ordering::SeqCst);
                    let ran = match cmd {
                        Cmd::Introduce => a.introduce(),
                        Cmd::CarryOn => a.carry_on(),
                        _ => a.wake(),
                    };
                    match ran {
                        Ok(Some((status, summary))) => {
                            let handed = status == leeway_core::RunStatus::HandedOver;
                            ended(a, &shared, status, summary);
                            if !handed {
                                follow_up(a, &shared);
                            }
                        }
                        Ok(None) => {}
                        Err(e) => {
                            emit(UiEvent::Error { message: format!("{e:#}") });
                            publish_activity(a, &shared);
                        }
                    }
                }
                idle(&agent, &shared);
                after(&shared);
                continue;
            }
            Cmd::Undo => {
                match agent.as_mut() {
                    None => emit(UiEvent::Note { text: "Nothing to undo yet.".into(), verbose: false }),
                    Some(a) => match a.undo() {
                        Ok(Some(u)) => {
                            let (entries, meter) = snapshot(a);
                            emit(UiEvent::History { entries, meter });
                            let files = match (&u.files, &u.files_note) {
                                (Some(f), _) if f.is_empty() => " No files had changed.".to_string(),
                                (Some(f), _) => format!(" {} file(s) restored.", f.len()),
                                (None, Some(n)) => format!(" Note: {n}."),
                                (None, None) => String::new(),
                            };
                            let said: String = u.text.chars().take(80).collect();
                            emit(UiEvent::Note { text: format!("Undid \"{said}\".{files}"), verbose: false });
                        }
                        Ok(None) => emit(UiEvent::Note { text: "Nothing to undo.".into(), verbose: false }),
                        Err(e) => emit(UiEvent::Error { message: format!("undo failed: {e:#}") }),
                    },
                }
                idle(&agent, &shared);
                after(&shared);
                continue;
            }
            Cmd::Edit { message, text, new_text } => {
                let back = match agent.as_mut() {
                    None => Err(anyhow::anyhow!("there is no conversation to go back in yet")),
                    Some(a) => crate::history::message_point(&a.items, message, &text)
                        .ok_or_else(|| anyhow::anyhow!("that message isn't in the conversation the model sees any more (compaction folded it into a summary)"))
                        .and_then(|point| a.rewind(point)),
                };
                match back {
                    // The window has already cut its copy of the chat and shows the new message; the turn follows.
                    Ok(u) => {
                        if let (None, Some(n)) = (&u.files, &u.files_note) {
                            emit(UiEvent::Note {
                                text: format!("Went back to before your message. Note: {n}."),
                                verbose: false,
                            });
                        }
                        (new_text, false)
                    }
                    Err(e) => {
                        if let Some(a) = agent.as_ref() {
                            let (entries, meter) = snapshot(a);
                            emit(UiEvent::History { entries, meter });
                        }
                        emit(UiEvent::Error { message: format!("could not edit the message: {e:#}") });
                        idle(&agent, &shared);
                        after(&shared);
                        continue;
                    }
                }
            }
            Cmd::SetModel(switch) => {
                let revision = agent.as_ref().map(|a| &a.config).or_else(|| pending.as_ref().map(|(cfg,_,_)| cfg))
                    .and_then(|c| c.space.as_ref().map(|_| c.space_resource_version));
                if switch.space_revision != revision {
                    emit(UiEvent::Error { message: "Space resources changed; select the model again.".into() });
                    idle(&agent, &shared);
                    after(&shared);
                    continue;
                }
                match (agent.as_mut(), pending.as_mut()) {
                    (Some(a), _) => {
                        let cfg = switched(&a.config, &switch);
                        let provider = match &switch.fresh {
                            Some(fresh) => fresh.factory.create(&cfg),
                            None => a.registry.provider(&cfg),
                        };
                        let result = provider.and_then(|p| {
                            // The next subagent/tool snapshot also needs the newly added factory. Roll it
                            // back if reconfigure (including PreModelSwitch hooks) rejects the change.
                            let previous = a.registry.provider_factory(&switch.provider).cloned();
                            if let Some(fresh) = &switch.fresh {
                                a.registry.add_provider(&switch.provider, fresh.factory.clone());
                            }
                            let result = a.reconfigure(cfg, p);
                            if result.is_err() && switch.fresh.is_some() {
                                if let Some(factory) = previous {
                                    a.registry.add_provider(&switch.provider, factory);
                                } else {
                                    a.registry.remove_provider(&switch.provider);
                                }
                            }
                            result
                        });
                        match result {
                            Ok(()) => publish_activity(a, &shared),
                            Err(e) => {
                                emit(UiEvent::Error { message: format!("could not switch to {}: {e:#}", switch.model) })
                            }
                        }
                        emit(UiEvent::Model { provider: a.config.provider.clone(), model: a.config.model.clone() });
                    }
                    (None, Some((config, _, _))) => {
                        if let Some(fresh) = &switch.fresh {
                            warm_providers.insert(switch.provider.clone(), fresh.factory.clone());
                        }
                        *config = switched(config, &switch);
                        emit(UiEvent::Model { provider: config.provider.clone(), model: config.model.clone() });
                    }
                    (None, None) => {}
                }
                idle(&agent, &shared);
                after(&shared);
                continue;
            }
            Cmd::Compact => {
                match agent.as_mut() {
                    None => emit(UiEvent::Note { text: "Nothing to compact yet.".into(), verbose: false }),
                    Some(a) => match a.compact() {
                        Ok(Some((before, after))) => emit(UiEvent::TranscriptEdit { before, after }),
                        Ok(None) => emit(UiEvent::Note { text: "Nothing to compact yet.".into(), verbose: false }),
                        Err(e) => emit(UiEvent::Error { message: format!("{e:#}") }),
                    },
                }
                idle(&agent, &shared);
                after(&shared);
                continue;
            }
        };
        if agent.is_none() {
            let Some((config, workdir, project)) = pending.as_ref() else { break };
            let made = (|| {
                if let Some(id) = config.space.as_deref() {
                    let store = leeway_core::space::Spaces::load(&leeway_core::space::default_path())?;
                    anyhow::ensure!(store.get(id).is_some_and(|s| s.workdir.is_local()), "the Space no longer exists");
                }
                let session = Session::create_with(&Session::root(), workdir, config, true)?;
                if project.is_some() {
                    let meta = session.load_meta()?;
                    session.save_meta(&leeway_core::session::Meta { project: project.clone(), ..meta })?;
                }
                let started = warm.take().and_then(|h| h.ok()).and_then(|h| h.join().ok()).and_then(Result::ok);
                let mut registry = match started {
                    Some(r) => r,
                    None => make_registry(config, workdir)?,
                };
                // A provider added while this unsent conversation was warming may be absent from its registry.
                // Apply only the selected factories; keep the prewarmed tools and session policy intact.
                for (name, factory) in std::mem::take(&mut warm_providers) {
                    registry.add_provider(name, factory);
                }
                Agent::new(config.clone(), session, registry)
            })();
            match made {
                Ok(mut a) => {
                    if let Err(e) = shared.materialize_permission(&a.session, &a.meta.session_id) {
                        emit(UiEvent::Error { message: format!("could not save session permission: {e:#}") });
                        shared.busy.store(false, Ordering::SeqCst);
                        after(&shared);
                        continue;
                    }
                    attach(&mut a, &shared);
                    emit(UiEvent::Session {
                        id: a.meta.session_id.clone(),
                        title: Some(leeway_core::title::fallback(&text)),
                        dir: a.session.dir.display().to_string(),
                        branch: a.config.worktree.as_ref().map(|w| w.branch.clone()),
                    });
                    agent = Some(a);
                }
                Err(e) => {
                    emit(UiEvent::Error { message: format!("could not start the session: {e:#}") });
                    shared.busy.store(false, Ordering::SeqCst);
                    after(&shared);
                    continue;
                }
            }
        }
        let a = agent.as_mut().expect("agent exists");
        shared.busy.store(true, Ordering::SeqCst);
        match if spoken { a.submit_spoken(&text) } else { a.submit(&text, vec![]) } {
            Ok((status, summary)) => {
                let handed = status == leeway_core::RunStatus::HandedOver;
                ended(a, &shared, status, summary);
                if !handed {
                    follow_up(a, &shared);
                }
            }
            Err(e) => {
                emit(UiEvent::Error { message: format!("{e:#}") });
                publish_activity(a, &shared);
            }
        }
        shared.busy.store(false, Ordering::SeqCst);
        after(&shared);
    }
}

/// A voice mode command (see [`VoiceCmd`]).
fn voice(agent: Option<&mut Agent>, shared: &Shared, cmd: VoiceCmd) {
    let emit = &shared.emit;
    let Some(a) = agent else {
        if let VoiceCmd::Start { reply, .. } = cmd {
            let _ = reply.send(Err("the conversation couldn't be opened".into()));
        }
        shared.voice.store(false, Ordering::SeqCst);
        return;
    };
    match cmd {
        VoiceCmd::Start { model, reply } => {
            shared.voice.store(true, Ordering::SeqCst);
            let before = Switch::for_model(&a.config, &a.config.provider, &a.config.model);
            let cfg = switched(&a.config, &model);
            if let Err(e) = a.registry.provider(&cfg).and_then(|p| a.reconfigure(cfg, p)) {
                shared.voice.store(false, Ordering::SeqCst);
                let _ = reply.send(Err(format!("could not switch to {}: {e:#}", model.model)));
                return;
            }
            emit(UiEvent::Model { provider: a.config.provider.clone(), model: a.config.model.clone() });
            publish_activity(a, shared);
            let start = VoiceStart {
                instructions: a.voice_instructions(),
                history: a.voice_history(),
                tools: a.tool_specs(),
                before,
            };
            let _ = reply.send(Ok(start));
        }
        VoiceCmd::Heard(_) | VoiceCmd::Typed { .. } => {
            let (text, show) = match cmd {
                VoiceCmd::Heard(text) => (text, true),
                VoiceCmd::Typed { text, show } => (text, show),
                _ => return,
            };
            let first = a.items.is_empty();
            match a.record_heard(&text) {
                Ok(()) => {
                    if show {
                        emit(UiEvent::Sent { text: text.trim().to_string(), from: None });
                    }
                    if first {
                        emit(UiEvent::Session {
                            id: a.meta.session_id.clone(),
                            title: a.meta.title.clone(),
                            dir: a.session.dir.display().to_string(),
                            branch: a.config.worktree.as_ref().map(|w| w.branch.clone()),
                        });
                    }
                }
                Err(e) => emit(UiEvent::Error { message: format!("{e:#}") }),
            }
        }
        VoiceCmd::Said(text) => {
            if let Err(e) = a.record_said(&text) {
                emit(UiEvent::Error { message: format!("{e:#}") });
            }
        }
        VoiceCmd::Tool { call_id, name, arguments, text, reply } => {
            shared.busy.store(true, Ordering::SeqCst);
            let speech = a.config.clone();
            a.config = switched(&speech, &text);
            let output = a.run_voice_tool(&call_id, &name, &arguments);
            a.config = speech;
            shared.busy.store(false, Ordering::SeqCst);
            let _ = reply.send(output);
        }
        VoiceCmd::End { back } => {
            shared.voice.store(false, Ordering::SeqCst);
            if let Some(back) = back.filter(|b| b.provider != a.config.provider || b.model != a.config.model) {
                let cfg = switched(&a.config, &back);
                match a.registry.provider(&cfg).and_then(|p| a.reconfigure(cfg, p)) {
                    Ok(()) => {}
                    Err(e) => {
                        emit(UiEvent::Error { message: format!("could not switch back to {}: {e:#}", back.model) })
                    }
                }
                emit(UiEvent::Model { provider: a.config.provider.clone(), model: a.config.model.clone() });
            }
            let meter = a.meta.meter.status_line(a.context_limit(), a.meta.meter.elapsed_s);
            publish_activity(a, shared);
            emit(UiEvent::Idle { meter });
        }
    }
}

/// Tell the window a turn ended, and do what follows a turn: the title, a suggested next message.
fn ended(a: &mut Agent, shared: &Shared, status: leeway_core::RunStatus, summary: String) {
    let meter = a.meta.meter.status_line(a.context_limit(), a.meta.meter.elapsed_s);
    // Free first: whoever hears the turn end may fork or delete the session straight away.
    shared.busy.store(false, Ordering::SeqCst);
    (shared.emit)(UiEvent::TurnEnd { status: status.as_str().into(), ok: status.ok(), summary, meter });
    publish_activity(a, shared);
    if status.ok() && shared.titles.load(Ordering::SeqCst) {
        name(a, shared);
    }
    // A thread runs in the background: a suggested next message is for a session the person is typing in.
    if status.ok() && shared.suggest.load(Ordering::SeqCst) && a.meta.thread_of.is_none() {
        suggest(a, shared);
    }
}

/// Messages added to a turn just as it ended (by the person, or by the session that started a thread) start the
/// next turn, and reports that came in since wake the session, so nothing sent is left waiting.
fn follow_up(a: &mut Agent, shared: &Shared) {
    for _ in 0..20 {
        // One message per turn, each as it was sent: the rest are taken in before that turn's first model call.
        let ran = if let Some(text) = a.next_sent() {
            shared.busy.store(true, Ordering::SeqCst);
            a.submit(&text, vec![]).map(Some)
        } else {
            // Merely checking the inbox after TurnEnd is not a new running turn. The window can fork immediately
            // after a completed reply; only real pending reports should make that action busy again.
            a.wake_with(|| shared.busy.store(true, Ordering::SeqCst))
        };
        match ran {
            Ok(Some((status, summary))) => {
                let handed = status == leeway_core::RunStatus::HandedOver;
                ended(a, shared, status, summary);
                if handed {
                    break;
                }
            }
            Ok(None) => {
                // A message sent just as the last check found none is taken now, not left for the next turn.
                shared.busy.store(false, Ordering::SeqCst);
                if a.steer_handle().lock().map(|q| q.is_empty()).unwrap_or(true) {
                    break;
                }
            }
            Err(e) => {
                (shared.emit)(UiEvent::Error { message: format!("{e:#}") });
                publish_activity(a, shared);
                break;
            }
        }
    }
    shared.busy.store(false, Ordering::SeqCst);
}

/// Run the callback the pool set for after each command (see [`Shared::after`]).
fn after(shared: &Shared) {
    if let Some(f) = shared.after.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        f();
    }
}

/// Have the model name the session, once: only while it still has the stand-in title. A failure keeps the
/// stand-in; the next turn tries again.
fn name(a: &mut Agent, shared: &Shared) {
    if !a.meta.title_by.is_task() {
        return;
    }
    if let Ok(Some(title)) = a.name_session() {
        (shared.emit)(UiEvent::Title { id: a.meta.session_id.clone(), title });
    }
}

/// Ask for a likely next message. A failure only skips the suggestion: it is a nicety, not part of the turn.
fn suggest(a: &mut Agent, shared: &Shared) {
    if let Ok(Some(text)) = a.suggest_next() {
        let meter = a.meta.meter.status_line(a.context_limit(), a.meta.meter.elapsed_s);
        (shared.emit)(UiEvent::Suggestion { text, meter });
    }
}

fn idle(agent: &Option<Agent>, shared: &Shared) {
    if let Some(a) = agent {
        publish_activity(a, shared);
        (shared.emit)(UiEvent::Spend { spend: a.spend_report() });
    }
    let meter =
        agent.as_ref().map(|a| a.meta.meter.status_line(a.context_limit(), a.meta.meter.elapsed_s)).unwrap_or_default();
    shared.busy.store(false, Ordering::SeqCst);
    (shared.emit)(UiEvent::Idle { meter });
}
