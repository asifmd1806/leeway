//! The loop: send the transcript, run the tools the model calls, append the results and the meter, repeat until the
//! model replies without a tool call. The model decides everything else, including what stays in its context.

use crate::config::Config;
use crate::eval::{Evaluation, RunOutcome};
use crate::hooks::{Hook, HookInfo, HookResponse, HookStats, Permission, SessionEvent, ToolEvent, ToolOutcome, TurnEvent};
use crate::item::{self, Item, Part};
use crate::meter::{self, Meter, Pricing};
use crate::plugin::Registry;
use crate::provider::{Delta, Provider, ProviderError, Request, Response, StreamSink};
use crate::session::{Meta, Session};
use crate::tool::{invalid_arguments, ToolContext, ToolSpec};
use crate::util::now;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Result text for a tool call whose process stopped before it returned.
pub const NO_RESULT: &str = "[harness] this tool call has no result: the agent process stopped before it returned";
const INTERRUPTED: &str = "[interrupted by the user before this finished]";
/// How the note that reports a compaction starts, so a display can tell it apart from other notes.
pub const COMPACTED_NOTE: &str = "[harness] the earlier conversation was compacted";
/// Goes before messages the person sent while a turn ran (see [`Agent::steer_handle`]): they are waiting, so the
/// model answers them first, briefly, and then goes on with its work.
pub const STEERED_NOTE: &str = "[harness] the person sent the message below while you were working. Answer it first, \
in a sentence or two, then carry on with the work, changed as the message asks.";

/// Sends messages into a session's running turn and keeps each with the session until the agent takes it in (see
/// [`Agent::sender`]).
#[derive(Clone)]
pub struct Sender {
    queue: Arc<Mutex<Vec<String>>>,
    session: Session,
}

impl Sender {
    /// Add `text` to the running turn: the model reads it before its next call. Saved with the session at once.
    pub fn send(&self, text: &str) {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.push(text.to_string());
        self.session.save_sent(&q);
    }
}

/// How a run or turn ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunStatus {
    /// Headless: the model replied without a tool call.
    Done,
    /// Interactive: the model replied without a tool call and waits for the person.
    Replied,
    StoppedMaxTurns,
    StoppedMaxCost,
    ContextFull,
    Interrupted,
    Error,
    /// A hook ended the turn (`"continue": false`) or dropped the person's message; the summary says why.
    StoppedByHook,
}

impl RunStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunStatus::Done => "done",
            RunStatus::Replied => "replied",
            RunStatus::StoppedMaxTurns => "stopped_max_turns",
            RunStatus::StoppedMaxCost => "stopped_max_cost",
            RunStatus::ContextFull => "context_full",
            RunStatus::Interrupted => "interrupted",
            RunStatus::Error => "error",
            RunStatus::StoppedByHook => "stopped_by_hook",
        }
    }

    pub fn ok(&self) -> bool {
        matches!(self, RunStatus::Done | RunStatus::Replied)
    }
}

/// What the loop is doing, for a display.
#[derive(Clone, Debug)]
pub enum Event {
    ModelCall { turn: u64 },
    /// A piece of the reply while it streams. `reasoning` marks thinking text. The whole reply follows as
    /// [`Event::Assistant`]; a [`Event::Retry`] means the pieces so far are void.
    Delta { text: String, reasoning: bool },
    Assistant { text: String },
    ToolStart { name: String, args: Value, output_path: PathBuf },
    ToolEnd { name: String, ok: bool, output: String },
    Note { text: String },
    Retry { reason: String, wait_s: f64, attempt: u32 },
    TranscriptEdit { when: String, before: usize, after: usize },
    /// The session spent more: where it stands against the spend limits now. Only sent by an agent with a spend
    /// book ([`Agent::set_spend_book`]).
    Spend { report: crate::spend::SpendReport },
    /// Reports from the session's threads entered the transcript, as one message (see [`crate::thread`]).
    Report { text: String },
    /// The session's plan changed (see [`crate::plan`]); None: it has none now.
    Plan { plan: Option<crate::plan::Plan> },
    /// Files became artifacts of the session, saved by the model or picked up after its tool calls (see
    /// [`crate::artifact`]).
    Artifacts { added: Vec<crate::artifact::Entry> },
    /// Hooks ran for `event`: each command's run, and what the person should see (messages
    /// from hooks, hooks that failed, why a hook stopped the turn or dropped a message).
    Hook { event: String, runs: Vec<crate::hooks::HandlerRun>, messages: Vec<String> },
    /// A hook with a `statusMessage` is running: show `text` in place of the usual activity line until a `None`.
    HookStatus { text: Option<String> },
}

/// How many times in a row `Stop` hooks may keep the agent going before it stops anyway. A tool call starts the
/// count again.
pub const STOP_CONTINUATIONS_MAX: u32 = 8;

type Observer = Box<dyn FnMut(&Event) + Send>;

pub struct Agent {
    pub config: Config,
    pub session: Session,
    pub registry: Registry,
    provider: Box<dyn Provider>,
    pub items: Vec<Item>,
    pub meta: Meta,
    prompt: String,
    notes: Vec<String>,
    saved: Vec<u8>,
    saved_len: usize,
    edited_pending: bool,
    cancel: Arc<AtomicBool>,
    /// Messages the person sent while a turn was running, added before the next model call.
    steer: Arc<Mutex<Vec<String>>>,
    observer: Option<Observer>,
    pricing: Option<Pricing>,
    /// Where spending is recorded and limits are read (see [`crate::spend`]); None: no limits but `max_cost_usd`.
    spend: Option<crate::spend::SpendBook>,
    workdir: PathBuf,
    elapsed_base: f64,
    started: f64,
    /// Why working-directory snapshots are off, once known.
    snapshots_off: Option<String>,
    /// The hooks that ran in the current (or last) turn.
    hook_stats: HookStats,
    /// The person agreed to run commands without the sandbox for the rest of the session, because it can't start
    /// here.
    sandbox_waived: bool,
    /// Show the model its plan again before the next call: the transcript changed under it (compaction, an edit).
    plan_unseen: bool,
    /// Tool calls since the plan last changed, for the reminder to keep it current (see [`crate::plan::STALE_CALLS`]).
    plan_idle: u32,
    /// The documents in the working folder before the coming batch of tool calls, so the ones a batch creates become
    /// artifacts (see [`crate::artifact::capture`]). Looked at again at the start of each turn.
    docs_before: Option<std::collections::HashSet<std::path::PathBuf>>,
    /// The session's trace (see [`crate::trace`]): written only while traces are on.
    trace: crate::trace::Tracer,
    /// The transcript's size in characters when the last call's reply was added, so the next request's size can be
    /// estimated from the last one's (see [`Agent::context_estimate`]). 0: unknown (a new agent, or a compaction since).
    sent_chars: u64,
    /// The context was compacted for being too big before the last call, so a call still that big means compacting
    /// can't make it smaller.
    compacted_for_size: bool,
    /// Under a context cap, the most characters of each of the person's messages that requests carry, and the cap it
    /// was worked out for. A message bigger than that is shortened in what is sent; the chat keeps it whole.
    clip: Option<(u64, usize)>,
    /// The usage of the last model call, for hooks (see [`HookInfo`]).
    last_usage: Option<crate::provider::Usage>,
    /// The person has sent a message to this agent, so ending it runs the session-end hooks once.
    hooks_live: bool,
    /// Where hooks send their `statusMessage` while they run (`Some`), and say they are done (`None`), for
    /// [`Agent::run_hooks`].
    hook_status: (std::sync::mpsc::Sender<HookSignal>, std::sync::mpsc::Receiver<HookSignal>),
    /// The session's start hooks have run.
    hooks_started: bool,
    /// Variables `SessionStart` hooks set through `LEEWAY_ENV_FILE`, for later commands.
    hook_env: Vec<(String, String)>,
    /// A hook asked to end the turn (`"continue": false`), for this reason.
    hook_stop: Option<String>,
    /// How many times in a row `Stop` hooks kept the agent going.
    stop_continuations: u32,
    /// Set when this agent is a subagent: who it is to hooks, and the session that started it.
    subagent: Option<SubagentOf>,
    /// Why a hook ended the turn, for `Interrupt` hooks (`permission_denied`, or `other` when unset).
    stop_cause: Option<&'static str>,
}

/// A tool call on its way to the person (see [`Agent::ask_person`]).
struct Asking<'a> {
    name: &'a str,
    /// Its arguments, which a `PermissionRequest` hook may change.
    args: &'a mut Value,
    spec: &'a ToolSpec,
    call_id: &'a str,
    /// Whether the Auto mode check flagged it.
    flagged: bool,
}

/// A subagent as hooks know it (see [`Agent::as_subagent`]).
#[derive(Clone, Debug)]
pub struct SubagentOf {
    /// Its id: its session's id.
    pub agent_id: String,
    /// The agent it runs as, or `general-purpose`.
    pub agent_type: String,
    /// The session that started it, and its transcript: hooks see those as theirs.
    pub parent_session: String,
    pub parent_transcript: PathBuf,
}

/// What a running hook tells [`Agent::run_hooks`]: a status line to show (`Some`), or that it is done (`None`).
type HookSignal = Option<Option<String>>;

/// Tells [`Agent::run_hooks`] that a hook is done, when its thread ends, even by a panic.
struct DoneSignal(std::sync::mpsc::Sender<HookSignal>);

impl Drop for DoneSignal {
    fn drop(&mut self) {
        let _ = self.0.send(None);
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.end_session("other");
    }
}

/// What [`Agent::undo`] did.
#[derive(Clone, Debug)]
pub struct Undone {
    /// The message that was taken back, so a display can offer it for editing.
    pub text: String,
    /// Files put back, when the working directory was restored.
    pub files: Option<Vec<String>>,
    /// Why files were not restored, if they were not.
    pub files_note: Option<String>,
}

impl Agent {
    /// Build an agent for `session`, with the provider the config names.
    pub fn new(config: Config, session: Session, registry: Registry) -> anyhow::Result<Agent> {
        let provider = registry.provider(&config)?;
        Agent::with_provider(config, session, registry, provider)
    }

    /// Build an agent with an explicit provider (tests, embedding).
    pub fn with_provider(
        mut config: Config,
        session: Session,
        mut registry: Registry,
        provider: Box<dyn Provider>,
    ) -> anyhow::Result<Agent> {
        let meta = session.load_meta()?;
        let workdir = config.workdir.clone().unwrap_or_else(|| meta.cwd.clone());
        let pricing = model_details(&mut config);
        install_subagent(&mut registry, &config, &workdir);
        crate::thread::install(&mut registry, &config, &meta);
        crate::plan::install(&mut registry, &config);
        crate::artifact::install(&mut registry, &config, &session.dir);
        let raw_prompt = match std::fs::read_to_string(session.prompt_path()) {
            Ok(p) => p,
            Err(_) => {
                std::fs::write(session.prompt_path(), crate::DEFAULT_PROMPT)?;
                crate::DEFAULT_PROMPT.to_string()
            }
        };
        let tool_names: Vec<String> = registry.tools().iter().filter(|t| t.offered()).map(|t| t.spec().name).collect();
        let mut prompt = raw_prompt
            .replace("{transcript_path}", &session.transcript_path().display().to_string())
            .replace("{image_part}", crate::IMAGE_PART)
            .replace("{tool_names}", &tool_names.join(", "));
        // A bot's sessions are told who they work for; built afresh each time, so a changed purpose or a new bot shows.
        if let Some(bot) = &config.bot {
            prompt.push_str(&crate::bot::prompt_block(bot, meta.thread_of.is_some()));
        }
        let elapsed_base = meta.meter.elapsed_s;
        let mut trace = crate::trace::Tracer::for_session(&session.log_dir(), &meta.session_id, meta.created);
        // A subagent's steps go into the trace of the session whose tool call started it.
        if let Some(link) = crate::trace::current() {
            trace.join(link);
        }
        let mut agent = Agent {
            config,
            session,
            registry,
            provider,
            items: Vec::new(),
            meta,
            prompt,
            notes: Vec::new(),
            saved: Vec::new(),
            saved_len: 0,
            edited_pending: false,
            cancel: Arc::new(AtomicBool::new(false)),
            steer: Arc::new(Mutex::new(Vec::new())),
            observer: None,
            pricing,
            spend: None,
            workdir,
            elapsed_base,
            started: now(),
            snapshots_off: None,
            hook_stats: HookStats::default(),
            sandbox_waived: false,
            plan_unseen: false,
            plan_idle: 0,
            docs_before: None,
            trace,
            sent_chars: 0,
            compacted_for_size: false,
            clip: None,
            last_usage: None,
            hooks_live: false,
            hook_status: std::sync::mpsc::channel(),
            hooks_started: false,
            hook_env: vec![],
            hook_stop: None,
            stop_continuations: 0,
            subagent: None,
            stop_cause: None,
        };
        agent.load_transcript()?;
        if !agent.items.is_empty() {
            let added = item::pair_calls(&mut agent.items, NO_RESULT);
            if added > 0 {
                agent.notes.push(format!(
                    "[harness] {added} tool call(s) had no result because the agent process stopped before they \
                     returned; each got an error result. Re-run them if still needed."
                ));
                agent.session.journal("tool_result_repair", json!({"added": added}));
                agent.save_transcript(true)?;
            }
        }
        // Messages sent while a turn ran in a program that stopped before taking them in join the conversation now,
        // in the order they were sent, so none is lost. Left alone while a turn runs elsewhere: it takes them.
        let left = agent.session.sent();
        if !left.is_empty() && !agent.session.is_running() && item::open_calls(&agent.items).is_empty() {
            for text in left {
                agent.session.journal("steer", json!({"text": text}));
                agent.items.push(Item::user_text(text));
            }
            agent.save_transcript(true)?;
            agent.session.save_sent(&[]);
        }
        Ok(agent)
    }

    /// Receive loop events (for a display).
    pub fn set_observer(&mut self, f: impl FnMut(&Event) + Send + 'static) {
        self.observer = Some(Box::new(f));
    }

    /// Set to stop the current turn: running tools are killed and the turn ends after the current model call.
    pub fn cancel_handle(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }

    /// Push a message here while a turn runs and it is added to the transcript before the next model call, so the
    /// person can redirect the work without stopping it. Messages still queued when the turn ends wait for the next.
    pub fn steer_handle(&self) -> Arc<Mutex<Vec<String>>> {
        self.steer.clone()
    }

    /// Like [`Agent::steer_handle`], but each message is also kept with the session the moment it is sent (see
    /// [`Session::sent`]), so it shows in the conversation while it waits and survives the program stopping.
    pub fn sender(&self) -> Sender {
        Sender { queue: self.steer.clone(), session: self.session.clone() }
    }

    /// Take the oldest message sent while the last turn ran, for a turn of its own. None when none waits.
    pub fn next_sent(&self) -> Option<String> {
        let mut q = self.steer.lock().unwrap_or_else(|e| e.into_inner());
        if q.is_empty() {
            return None;
        }
        let text = q.remove(0);
        self.session.save_sent(&q);
        Some(text)
    }

    /// Tell the model something with the next call (as a harness note).
    pub fn add_note(&mut self, text: impl Into<String>) {
        self.notes.push(text.into());
    }

    /// Switch to another provider, model or other setting mid-session, from the app's model picker. The new
    /// settings are saved as the session's own, so a resumed session keeps them.
    pub fn reconfigure(&mut self, config: Config, provider: Box<dyn Provider>) -> anyhow::Result<()> {
        self.reconfigure_from(config, provider, "picker")
    }

    /// [`Agent::reconfigure`], for a switch asked for from `source` (`picker`, `command` or `sdk`, as hooks are
    /// told). When the model changes, `PreModelSwitch` hooks may refuse it (an error, and nothing changes) and
    /// `PostModelSwitch` hooks may add context for the next request.
    pub fn reconfigure_from(&mut self, mut config: Config, provider: Box<dyn Provider>, source: &str) -> anyhow::Result<()> {
        config.workdir = Some(self.workdir.clone());
        let (from, to) = (self.config.model.clone(), config.model.clone());
        let switching = from != to || self.provider.name() != provider.name();
        let mut fields = Value::Null;
        if switching {
            let mut next = config.clone();
            let pricing = model_details(&mut next);
            fields = self.switch_fields(&from, &to, source, &next, pricing.as_ref());
            let r = self.moment_quiet("PreModelSwitch", &to, fields.clone());
            let refused = match r.permission {
                Some(Permission::Deny) => Some(r.permission_reason.clone().unwrap_or_default()),
                // A switch can't wait on a question, so an ask is a refusal.
                Some(Permission::Ask) => Some(r.permission_reason.clone().unwrap_or_else(|| "a hook asks to confirm the switch".into())),
                _ => r.block.clone(),
            };
            if let Some(why) = refused {
                let shown = format!("PreModelSwitch hook blocked the switch to {to}: {why}");
                self.hooks_said("PreModelSwitch", &r, Some(shown.clone()));
                self.session.journal("model_switch_blocked", json!({"from": from, "to": to, "reason": why}));
                anyhow::bail!(shown);
            }
            self.hooks_said("PreModelSwitch", &r, None);
        }
        std::fs::write(self.session.config_path(), serde_json::to_string_pretty(&config)?)?;
        self.session.journal(
            "reconfigure",
            json!({"model": config.model, "provider": provider.name(), "reasoning_effort": config.reasoning_effort}),
        );
        self.pricing = model_details(&mut config);
        install_subagent(&mut self.registry, &config, &self.workdir);
        crate::thread::install(&mut self.registry, &config, &self.meta);
        crate::plan::install(&mut self.registry, &config);
        crate::artifact::install(&mut self.registry, &config, &self.session.dir);
        self.config = config;
        self.provider = provider;
        if switching {
            let r = self.moment("PostModelSwitch", &to, fields);
            for c in &r.additional_context {
                self.notes.push(format!("[hook] PostModelSwitch hook additional context:\n{c}"));
            }
        }
        Ok(())
    }

    /// What model switch hooks are told about a switch from `from` to `to`: the event's fields, with what sending
    /// the conversation to the new model costs worked out from its prices.
    fn switch_fields(&self, from: &str, to: &str, source: &str, next: &Config, pricing: Option<&Pricing>) -> Value {
        let tokens = self.meta.meter.last_context_tokens;
        // A prompt cache lasts about five minutes after the last request.
        let warm = tokens > 0 && self.meta.replied.is_some_and(|t| now() - t < 300.0);
        let (rate, how) = match pricing {
            Some(p) => (
                p.cache_write.unwrap_or(p.input * 1.25),
                if next.pricing_per_token.is_some() { "configured" } else { "catalog" },
            ),
            None => (3.75e-6, "default"),
        };
        json!({
            "from_model": from,
            "to_model": to,
            "requested_model": to,
            "source": source,
            "context_tokens": tokens,
            "prompt_cache_warm": warm,
            "cache_ttl": "5m",
            "estimated_cache_write_usd": ((tokens as f64 * rate) * 10_000.0).round() / 10_000.0,
            "pricing": how,
        })
    }

    /// Stop this agent with `cancel` (a subagent shares the flag of the session that started it).
    pub fn share_cancel(&mut self, cancel: Arc<AtomicBool>) {
        self.cancel = cancel;
    }

    /// Keep to the limits `book` holds (see [`crate::spend`]).
    pub fn set_spend_book(&mut self, book: crate::spend::SpendBook) {
        self.spend = Some(book);
    }

    pub fn spend_book(&self) -> Option<&crate::spend::SpendBook> {
        self.spend.as_ref()
    }

    /// Where the session stands against the spend limits (all off without a spend book).
    pub fn spend_report(&self) -> crate::spend::SpendReport {
        let meter = self.family_meter();
        match &self.spend {
            Some(book) => book.report(&meter),
            None => crate::spend::report(&crate::spend::Limits::default(), &meter),
        }
    }

    /// What counts against the session's spend limit: its own meter, with its threads' spending added; for a thread,
    /// the session that started it and all of its threads (one limit covers them all).
    pub fn family_meter(&self) -> Meter {
        family_meter(&self.session.dir, &self.meta)
    }

    /// The most context this session may grow to, in tokens (see [`crate::compaction::cap`]): the config's
    /// `max_context_tokens` and the person's limit in the spend book, never above the model's window. Subagents and
    /// threads have the same book, so the same cap.
    pub fn context_cap(&self) -> Option<u64> {
        let limit = self.spend.as_ref().and_then(|b| b.limits().context_tokens);
        crate::compaction::cap(&self.config, limit)
    }

    /// The size to show the session's context against: its cap, or the model's window without one.
    pub fn context_limit(&self) -> Option<u64> {
        self.context_cap().or(self.config.context_window)
    }

    /// Why no more model calls may be made, if a limit is reached: the spend book's limits, or the config's
    /// `max_cost_usd`.
    pub fn spend_stop(&self) -> Option<String> {
        if self.spend.is_some() {
            if let Some(m) = self.spend_report().stop_message() {
                return Some(m);
            }
        }
        let max = self.config.max_cost_usd?;
        (self.family_meter().cost_usd >= max).then(|| format!("max_cost_usd={max} reached"))
    }

    /// Count one model call on the meter, and send an [`Event::Spend`] for displays.
    fn charge(&mut self, what: &str, usage: &crate::provider::Usage, pricing: Option<&Pricing>) {
        let model = self.config.model.clone();
        self.charge_on(what, &model, usage, pricing);
    }

    /// [`Agent::charge`] for a call that ran on `model` rather than the session's own.
    fn charge_on(&mut self, what: &str, model: &str, usage: &crate::provider::Usage, pricing: Option<&Pricing>) {
        self.meta.meter.charge_on(what, model, usage, pricing);
        self.publish_spend();
    }

    fn publish_spend(&mut self) {
        if self.spend.is_some() && self.observer.is_some() {
            let report = self.spend_report();
            self.observe(Event::Spend { report });
        }
    }

    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    /// The tools offered to the model now (see [`crate::tool::Tool::offered`]). While the sandbox is off, or set so
    /// commands can never leave it, tools that run commands are offered without `outside_sandbox`, so the model has
    /// nothing to ask the person about and just runs the command.
    pub fn tool_specs(&self) -> Vec<ToolSpec> {
        let policy = crate::sandbox::effective(&self.config, self.registry.net_limits());
        let can_leave = policy.enabled && policy.escape == crate::sandbox::sb::Escape::Ask;
        self.registry
            .tools()
            .iter()
            .filter(|t| t.offered())
            .map(|t| {
                let mut spec = t.spec();
                if !can_leave && t.runs_commands() {
                    if let Some(props) = spec.parameters.get_mut("properties").and_then(Value::as_object_mut) {
                        props.remove(OUTSIDE_SANDBOX);
                    }
                }
                spec
            })
            .collect()
    }

    fn observe(&mut self, ev: Event) {
        if let Some(f) = self.observer.as_mut() {
            f(&ev);
        }
    }

    fn elapsed(&self) -> f64 {
        self.elapsed_base + (now() - self.started)
    }

    // ---- transcript ---------------------------------------------------------------------------------------------

    fn load_transcript(&mut self) -> anyhow::Result<()> {
        let p = self.session.transcript_path();
        match std::fs::read(&p) {
            Ok(raw) => {
                self.items = parse_transcript(&raw).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))?;
                self.saved = raw;
                self.saved_len = self.items.len();
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    /// Write transcript.json. `good`: the API accepted it (or it holds no unaccepted edit), so it can be restored.
    pub fn save_transcript(&mut self, good: bool) -> anyhow::Result<()> {
        let raw = serde_json::to_vec_pretty(&json!({"items": self.items}))?;
        std::fs::write(self.session.transcript_path(), &raw)?;
        self.saved = raw;
        self.saved_len = self.items.len();
        if good && !self.edited_pending {
            std::fs::copy(self.session.transcript_path(), self.session.last_good_path())?;
        }
        Ok(())
    }

    fn save_meta(&mut self) {
        self.adopt_renamed_title();
        self.meta.meter.elapsed_s = (self.elapsed() * 10.0).round() / 10.0;
        let _ = self.session.save_meta(&self.meta);
    }

    /// Adopt an edited transcript.json. Items appended since the file was written (this turn's output, when the edit
    /// happened through a tool during the turn) are kept after the edited items.
    pub fn load_transcript_if_edited(&mut self, when: &str) {
        let Ok(raw) = std::fs::read(self.session.transcript_path()) else { return };
        if raw == self.saved {
            return;
        }
        let tail: Vec<Item> = self.items[self.saved_len.min(self.items.len())..].to_vec();
        match parse_transcript(&raw) {
            Err(e) => {
                self.notes.push(format!(
                    "[harness] transcript.json was edited but could not be loaded ({e}); the previous transcript is used."
                ));
                self.saved = raw;
            }
            Ok(edited) => {
                let before = self.saved_len;
                let after = edited.len();
                self.items = edited;
                self.saved_len = self.items.len();
                let kept = if tail.is_empty() {
                    String::new()
                } else {
                    format!("; the {} items of the current turn were appended after them", tail.len())
                };
                self.items.extend(tail);
                self.saved = raw;
                self.edited_pending = true;
                self.meta.transcript_edits += 1;
                self.plan_unseen = true;
                self.notes.push(format!("[harness] loaded your edited transcript.json ({before} -> {after} items{kept})."));
                self.session.journal("transcript_edit", json!({"when": when, "items_before": before, "items_after": after}));
                self.observe(Event::TranscriptEdit { when: when.into(), before, after });
            }
        }
    }

    /// Tell the model when the sandbox setting changed since it was last told (in Settings, on the project page, or
    /// by a workbench), so a chat that saw commands blocked knows it may try them again, and one that just got a
    /// sandbox knows its limits. The setting itself is read before each command (see [`crate::sandbox::policy`]);
    /// this only keeps what the model believes in step with it.
    fn sandbox_note(&mut self) {
        let Some(told) = sandbox_told(&self.items) else { return };
        let now = sandbox_line(&self.config, &self.registry).unwrap_or_else(|| SANDBOX_OFF.to_string());
        if told == now {
            return;
        }
        let text = if now == SANDBOX_OFF {
            format!(
                "{SANDBOX_CHANGED}: commands no longer run in a sandbox, so what it blocked before can be tried again. \
                 Run commands as usual: don't ask the person about the sandbox or to run anything outside it.\nsandbox: {now}"
            )
        } else {
            format!("{SANDBOX_CHANGED}; from now on commands run under this, whatever was blocked or allowed before:\nsandbox: {now}")
        };
        self.session.journal("sandbox_changed", json!({"sandbox": now}));
        self.notes.push(text);
    }

    fn flush_notes(&mut self) {
        if !self.notes.is_empty() {
            let text = self.notes.join("\n");
            self.notes.clear();
            self.observe(Event::Note { text: text.clone() });
            self.items.push(Item::note(text));
        }
    }

    // ---- starting -------------------------------------------------------------------------------------------------

    /// The context sent once, as the start of the first message: the environment, the person's and the project's
    /// AGENTS.md, and where the skills are.
    pub fn context_block(&self) -> String {
        context_block(&self.config, &self.workdir, &self.registry)
    }

    /// Begin a new session with `task` as the first message: prepare environments, run start hooks.
    fn begin(&mut self, task: &str, images: Vec<Part>) -> anyhow::Result<()> {
        for e in self.registry.environments().to_vec() {
            e.prepare(&self.workdir).map_err(|err| anyhow::anyhow!("environment {}: {err}", e.name()))?;
        }
        self.start_hooks();
        std::fs::write(self.session.task_path(), task)?;
        if self.meta.title.is_none() {
            self.meta.title = Some(crate::title::fallback(task));
        }
        let mut content = vec![Part::Text { text: format!("{}{task}", self.context_block()) }];
        content.extend(images);
        self.items.push(Item::User { content });
        self.session.journal(
            "start",
            json!({"model": self.config.model, "provider": self.provider.name(), "workdir": self.workdir}),
        );
        self.save_transcript(true)
    }

    /// Headless: work on `task` until the model replies without a tool call or a stop condition is reached. A
    /// resumed session continues where it stopped (with `task` added as a message when it is not empty).
    pub fn run(&mut self, task: &str) -> anyhow::Result<(RunStatus, String)> {
        self.hook_stats = HookStats::default();
        if self.items.is_empty() {
            self.start_hooks();
        }
        let context = match task.trim().is_empty() {
            true => vec![],
            false => match self.prompt_hooks(task) {
                Ok(c) => c,
                Err(why) => return Ok((RunStatus::StoppedByHook, why)),
            },
        };
        if self.items.is_empty() {
            self.begin(task, vec![])?;
        } else if !task.trim().is_empty() {
            self.flush_notes();
            self.items.push(Item::user_text(task));
            self.save_transcript(true)?;
        }
        self.notes.extend(context);
        self.meta.status = "running".into();
        let _running = self.session.mark_running();
        let (status, summary) = self.run_turn(false)?;
        self.log_hook_stats(task);
        let evals = self.evaluate(task, status, &summary);
        self.finish(status, &summary, &evals)?;
        Ok((status, summary))
    }

    /// Interactive: add the person's message and run one turn.
    pub fn submit(&mut self, text: &str, images: Vec<Part>) -> anyhow::Result<(RunStatus, String)> {
        let typed = text;
        // `/skill args` (plugin commands included) becomes an ask to read and follow that skill.
        let expanded = if text.trim_start().starts_with('/') {
            crate::skills::slash_prompt(text, &self.registry.skills(&self.workdir))
        } else {
            None
        };
        let text = expanded.as_deref().unwrap_or(text);
        self.cancel.store(false, Ordering::SeqCst);
        self.hook_stats = HookStats::default();
        if !self.items.is_empty() {
            self.load_transcript_if_edited("between turns");
        }
        if self.items.is_empty() {
            self.start_hooks();
        }
        // A hook can drop the message before the model or the transcript sees it.
        let mut context = match self.prompt_hooks(typed) {
            Ok(c) => c,
            Err(why) => return Ok((RunStatus::StoppedByHook, why)),
        };
        if expanded.is_some() {
            match self.expansion_hooks(typed) {
                Ok(c) => context.extend(c),
                Err(why) => return Ok((RunStatus::StoppedByHook, why)),
            }
        }
        self.checkpoint(text);
        if self.items.is_empty() {
            self.begin(text, images)?;
        } else {
            // A thread tells the session that started it when the person writes to it.
            if self.meta.thread_of.is_some() && !crate::thread::from_a_session(text) {
                crate::thread::note_person_message(&self.session, &self.meta, text);
            }
            let reports = self.take_thread_news();
            self.plan_unseen = false;
            self.plan_note("");
            self.flush_notes();
            if let Some(r) = reports {
                self.add_reports(r);
            }
            let mut content = vec![Part::Text { text: text.into() }];
            content.extend(images);
            self.items.push(Item::User { content });
            self.session.journal("user", json!({"text": text}));
            self.save_transcript(true)?;
        }
        self.notes.extend(context);
        self.interactive_turn(text)
    }

    /// Like [`Agent::submit`], for a message the person said out loud: the agent is told to answer in a sentence or
    /// two of plain speech (see [`crate::spoken`]).
    pub fn submit_spoken(&mut self, text: &str) -> anyhow::Result<(RunStatus, String)> {
        self.notes.push(crate::spoken::note().to_string());
        self.submit(text, vec![])
    }

    // ---- voice mode ------------------------------------------------------------------------------------------------
    // In voice mode a speech-to-speech model hears the person and answers out loud itself, over its own live
    // connection. The session keeps the record: what was heard, what was said, and the tools it ran, as in any chat.

    /// The instructions a speech-to-speech model gets: the session's own, the context a session starts with (its
    /// environment, instructions files, memory and skills, read now), then how to speak. The context is cut to keep
    /// room in the model's smaller window for the conversation.
    pub fn voice_instructions(&self) -> String {
        const MOST: usize = 24_000;
        let mut context = self.context_block();
        if context.chars().count() > MOST {
            context = context.chars().take(MOST).collect::<String>() + "\n…[cut short]";
        }
        format!("{}\n\n{}\n\n{}", self.prompt, context.trim(), crate::spoken::voice_note())
    }

    /// The conversation so far as a speech-to-speech model carries it on: each message's words, and whether the
    /// person wrote it. Tool calls, notes and the harness's own lines are left out.
    pub fn voice_history(&self) -> Vec<(bool, String)> {
        let mut out = vec![];
        for item in &self.items {
            match item {
                Item::User { content } => {
                    let text: Vec<&str> = content
                        .iter()
                        .filter_map(|p| match p {
                            Part::Text { text } => Some(text.as_str()),
                            _ => None,
                        })
                        .collect();
                    let text = text.join("\n");
                    // The first message carries the context block before the person's words.
                    let text = text.rsplit("</context>").next().unwrap_or(&text).trim();
                    if !text.is_empty() && !text.starts_with("[harness]") && !text.starts_with(crate::bot::INTRO) {
                        out.push((true, text.to_string()));
                    }
                }
                Item::Assistant { text } if !text.trim().is_empty() => out.push((false, text.trim().to_string())),
                _ => {}
            }
        }
        out
    }

    /// What the person said in voice mode, as the speech-to-speech model heard it.
    pub fn record_heard(&mut self, text: &str) -> anyhow::Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        self.cancel.store(false, Ordering::SeqCst);
        if self.items.is_empty() {
            return self.begin(text, vec![]);
        }
        self.flush_notes();
        self.items.push(Item::user_text(text));
        self.session.journal("user", json!({"text": text, "spoken": true}));
        self.save_transcript(true)
    }

    /// What the speech-to-speech model said back.
    pub fn record_said(&mut self, text: &str) -> anyhow::Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        self.observe(Event::Assistant { text: text.to_string() });
        self.items.push(Item::Assistant { text: text.to_string() });
        self.session.journal("assistant", json!({"text": text, "spoken": true}));
        self.save_transcript(true)
    }

    /// Run a tool the speech-to-speech model called, as any turn runs one (the permission check, hooks, events),
    /// and keep the call and its result in the session. Returns what goes back to the model.
    pub fn run_voice_tool(&mut self, call_id: &str, name: &str, arguments: &str) -> String {
        self.cancel.store(false, Ordering::SeqCst);
        self.items.push(Item::ToolCall { call_id: call_id.to_string(), name: name.to_string(), arguments: arguments.to_string() });
        let k = self.items.len();
        let output = self.run_tool(k, call_id, name, arguments);
        self.items.push(Item::ToolResult { call_id: call_id.to_string(), output: output.clone() });
        if let Err(e) = self.save_transcript(true) {
            self.session.journal("error", json!({"error": format!("{e:#}")}));
        }
        output
    }

    /// Start a bot's chat before the person writes: [`crate::bot::INTRO`] is its first message, and the bot greets
    /// them. None when the chat has already started.
    pub fn introduce(&mut self) -> anyhow::Result<Option<(RunStatus, String)>> {
        if !self.items.is_empty() || self.config.bot.is_none() {
            return Ok(None);
        }
        self.cancel.store(false, Ordering::SeqCst);
        self.hook_stats = HookStats::default();
        self.begin(crate::bot::INTRO, vec![])?;
        self.interactive_turn(crate::bot::INTRO).map(Some)
    }

    /// Run a turn for the reports the session's threads sent (see [`crate::thread`]): they become its next message.
    /// None when no report is waiting (a turn already took them in).
    pub fn wake(&mut self) -> anyhow::Result<Option<(RunStatus, String)>> {
        if self.items.is_empty() || self.meta.thread_of.is_some() || !crate::thread::has_reports(&self.session.dir) {
            return Ok(None);
        }
        self.cancel.store(false, Ordering::SeqCst);
        self.hook_stats = HookStats::default();
        self.load_transcript_if_edited("between turns");
        let Some(reports) = self.take_thread_news() else { return Ok(None) };
        self.plan_unseen = false;
        self.plan_note("");
        self.flush_notes();
        self.add_reports(reports.clone());
        self.save_transcript(true)?;
        let first: String = reports.lines().next().unwrap_or("").to_string();
        self.interactive_turn(&first).map(Some)
    }

    /// Run the turn after a message (the person's, or reports) was added, and record how it ended.
    fn interactive_turn(&mut self, text: &str) -> anyhow::Result<(RunStatus, String)> {
        self.meta.status = "running".into();
        let _running = self.session.mark_running();
        let (status, summary) = self.run_turn(true)?;
        self.meta.status = if status.ok() { "idle".into() } else { status.as_str().into() };
        if status == RunStatus::Replied {
            self.notify("idle_prompt", "Leeway", "Leeway is waiting for your input");
        }
        if status != RunStatus::Interrupted {
            self.meta.replied = Some(now());
        }
        self.meta.finish_summary = if status.ok() { None } else { Some(summary.clone()) };
        // A thread's turn ends with a report to the session that started it, which wakes that session.
        let woke = if self.meta.thread_of.is_some() {
            let (state, reply) = match status {
                s if s.ok() => (crate::thread::State::Done, summary.clone()),
                RunStatus::Interrupted => (crate::thread::State::Stopped, "The person stopped this thread.".to_string()),
                RunStatus::StoppedMaxTurns | RunStatus::StoppedMaxCost => (crate::thread::State::Stopped, summary.clone()),
                _ => (crate::thread::State::Failed, summary.clone()),
            };
            crate::thread::report(&self.session, &mut self.meta, state, &reply)
        } else {
            None
        };
        self.save_meta();
        drop(_running);
        if let (Some(parent), Some(host)) = (woke, self.registry.thread_host()) {
            host.wake(&parent);
        }
        self.log_hook_stats(text);
        Ok((status, summary))
    }

    /// Take in what the session's threads sent: notes about what the person wrote to them become notes, the status
    /// note is added when their state changed, and the reports are returned as one message. Notes about media jobs
    /// that finished become notes too, in a thread as well.
    fn take_thread_news(&mut self) -> Option<String> {
        let dir = self.session.dir.clone();
        if self.meta.thread_of.is_some() {
            // A thread's inbox holds only notes about the media jobs it started.
            for d in crate::thread::take_inbox(&dir) {
                if d.kind == "media" {
                    self.notes.push(format!("[harness] {}", d.text));
                }
            }
            return None;
        }
        let mut reports = vec![];
        for d in crate::thread::take_inbox(&dir) {
            if d.kind == "media" {
                // A media job the session started finished (see the studio workbench's jobs).
                self.notes.push(format!("[harness] {}", d.text));
            } else if d.wakes() {
                reports.push(crate::thread::report_text(&d));
            } else if d.kind == "asked" {
                self.notes.push(format!(
                    "[harness] your thread \"{}\" ({}) did work another bot asked for, and answered it: {}",
                    d.title, d.thread, d.text
                ));
            } else {
                self.notes.push(format!(
                    "[harness] the person wrote in your thread \"{}\" ({}): {}",
                    d.title, d.thread, d.text
                ));
            }
        }
        if let Some(n) = crate::thread::status_note(&dir) {
            self.notes.push(n);
        }
        (!reports.is_empty()).then(|| reports.join("\n\n"))
    }

    /// The session's plan, if it has one (see [`crate::plan`]).
    pub fn plan(&self) -> Option<crate::plan::Plan> {
        crate::plan::Plan::load(&self.session.dir)
    }

    /// Show the model its plan with the next call, when steps are still open; `why` goes after "N of M done".
    fn plan_note(&mut self, why: &str) {
        if let Some(p) = self.plan().filter(|p| p.open() > 0) {
            self.notes.push(p.note(why));
        }
    }

    /// Remind the model to keep its plan current when steps stayed open through many tool calls without an update.
    fn remind_plan(&mut self) {
        if self.plan_idle < crate::plan::STALE_CALLS {
            return;
        }
        self.plan_idle = 0;
        if let Some(p) = self.plan().filter(|p| p.open() > 0) {
            self.notes.push(format!(
                "[harness] your plan hasn't changed in the last {} tool calls. If steps are done or the work changed, \
                 update it with {}; it is shown to the person.\n{}",
                crate::plan::STALE_CALLS,
                crate::plan::TOOL,
                p.render()
            ));
        }
    }

    /// The session's artifacts now, each as its id and hash, so a canvas that changed counts as new.
    fn artifact_ids(&self) -> std::collections::HashSet<String> {
        if !self.config.artifacts {
            return Default::default();
        }
        crate::artifact::Index::load(&self.session.dir).artifacts.into_iter().map(|a| format!("{}:{}", a.id, a.hash)).collect()
    }

    /// Whether a batch of tool calls could make files to pick up as artifacts: picking up is on and the batch has a
    /// call other than the plan, artifact and canvas tools.
    fn picks_up(&self, calls: &[(String, String, String)]) -> bool {
        self.config.artifacts
            && self.config.artifacts_auto
            && calls.iter().any(|(_, n, _)| {
                n != crate::plan::TOOL && !crate::artifact::TOOLS.contains(&n.as_str()) && !crate::canvas::TOOLS.contains(&n.as_str())
            })
    }

    /// Where files that become artifacts on their own are looked for: the working folder and the session's `tmp/`.
    fn artifact_roots(&self) -> Vec<std::path::PathBuf> {
        vec![self.workdir.clone(), crate::artifact::scratch_dir(&self.session.dir)]
    }

    /// After a batch of tool calls: keep the media it made and the documents it created as artifacts (when that is
    /// on) and tell the window about new artifacts.
    fn keep_artifacts(&mut self, calls: &[(String, String, String)], since: std::time::SystemTime, before: &std::collections::HashSet<String>) {
        use crate::artifact;
        if !self.config.artifacts {
            return;
        }
        if self.picks_up(calls) {
            let opts = artifact::Add {
                title: None,
                kind: None,
                how: artifact::How::Auto,
                made_by: artifact::MadeBy { session: self.meta.session_id.clone(), thread_of: self.meta.thread_of.clone() },
                turn: self.meta.meter.turn,
                copy_max: artifact::copy_max(&self.config),
            };
            let docs_before = self.docs_before.take().unwrap_or_default();
            let (got, docs_now) = artifact::capture(&self.session.dir, &self.artifact_roots(), since, &docs_before, &opts);
            self.docs_before = Some(docs_now);
            if !got.is_empty() {
                let lines: Vec<String> = got.iter().map(|e| format!("- {}", e.line())).collect();
                self.session.journal("artifacts", json!({"auto": got.iter().map(|e| &e.id).collect::<Vec<_>>()}));
                self.notes.push(format!(
                    "{} the person can see (rename one with {} and a title):\n{}",
                    artifact::KEPT_NOTE,
                    artifact::SAVE,
                    lines.join("\n")
                ));
            }
        }
        let added: Vec<artifact::Entry> =
            artifact::Index::load(&self.session.dir).artifacts.into_iter().filter(|a| !before.contains(&format!("{}:{}", a.id, a.hash))).collect();
        if !added.is_empty() {
            self.observe(Event::Artifacts { added });
        }
    }

    /// After a batch of tool calls: show the model the images its tools asked to show it (`artifact_read`, a
    /// browser screenshot), in a message of their own.
    fn show_images(&mut self) {
        use crate::artifact;
        let images = artifact::take_attachments(&self.session.dir);
        if !images.is_empty() {
            self.flush_notes();
            let mut content = vec![Part::Text { text: format!("{}:", artifact::IMAGES_NOTE) }];
            content.extend(images.into_iter().map(|p| Part::Image { path: Some(p), data: None, mime: None }));
            self.items.push(Item::User { content });
        }
    }

    /// Add threads' reports to the transcript as a message, and show them.
    fn add_reports(&mut self, text: String) {
        self.session.journal("thread_report", json!({"text": text}));
        self.items.push(Item::user_text(text.clone()));
        self.observe(Event::Report { text });
    }

    /// Run every registered evaluator on a finished run.
    pub fn evaluate(&self, task: &str, status: RunStatus, summary: &str) -> Vec<Evaluation> {
        let outcome = RunOutcome {
            task,
            status: status.as_str(),
            summary,
            workdir: &self.workdir,
            session_dir: &self.session.dir,
            cost_usd: self.meta.meter.cost_usd,
            turns: self.meta.meter.turn,
        };
        self.registry.evaluators().iter().map(|e| e.evaluate(&outcome)).collect()
    }

    /// The hooks that ran in the last turn: each hook's runs, time and blocked calls per event.
    pub fn hook_stats(&self) -> &HookStats {
        &self.hook_stats
    }

    /// Keep the last turn's hook stats with its reply (see [`Session::hook_stats`]), when the turn ended in one.
    fn log_hook_stats(&self, message: &str) {
        let reply = self.items.iter().rev().take_while(|i| !matches!(i, Item::User { .. })).find_map(|i| match i {
            Item::Assistant { text } => Some(text.as_str()),
            _ => None,
        });
        if let Some(reply) = reply {
            self.session.log_hook_stats(reply, message, &self.hook_stats);
        }
    }

    /// Count a hook's run, and put it in the trace.
    fn hook_done(&mut self, hook: &str, event: &str, took: Duration, blocked: bool) {
        self.hook_stats.record(hook, event, took, blocked);
        let end = now();
        self.trace.done(
            &format!("hook {event}:{hook}"),
            end - took.as_secs_f64(),
            end,
            json!({"leeway.hook": hook, "leeway.hook.event": event, "leeway.hook.blocked": blocked}),
        );
    }

    // ---- undo and compaction --------------------------------------------------------------------------------------

    /// Save the transcript (and, when on, the working directory) before the person's message `text`.
    fn checkpoint(&mut self, text: &str) {
        let snapshot = if self.config.undo_files && self.snapshots_off.is_none() {
            match crate::undo::unsuitable(&self.workdir) {
                Some(why) => {
                    self.snapshots_off = Some(why);
                    None
                }
                None => match crate::undo::Snapshots::new(&self.session.state_dir(), &self.workdir)
                    .take(&format!("before message: {}", text.chars().take(60).collect::<String>()))
                {
                    Ok(c) => Some(c),
                    Err(e) => {
                        self.session.journal("snapshot_error", json!({"error": e.to_string()}));
                        None
                    }
                },
            }
        } else {
            None
        };
        let cp = crate::undo::Checkpoint { text: text.to_string(), items: self.items.clone(), snapshot, time: now(), plan: self.plan() };
        if let Err(e) = crate::undo::Checkpoints::new(&self.session.state_dir()).push(&cp) {
            self.session.journal("checkpoint_error", json!({"error": e.to_string()}));
        }
    }

    /// How many messages can be undone.
    pub fn undo_depth(&self) -> usize {
        crate::undo::Checkpoints::new(&self.session.state_dir()).len()
    }

    /// Go back to before the person's last message: the transcript as it was and, when a snapshot was taken, the
    /// files of the working directory as they were. Returns None when there is nothing to undo.
    pub fn undo(&mut self) -> anyhow::Result<Option<Undone>> {
        let Some(cp) = crate::undo::Checkpoints::new(&self.session.state_dir()).pop()? else { return Ok(None) };
        self.go_back(cp).map(Some)
    }

    /// Go back to just before the person's message at `point` in the transcript (an index into its items), to send
    /// it again changed: the transcript, and the files as they were before it when the undo history has them. The
    /// message's own checkpoint is used: the one saved for that message's text with the transcript cut there, else
    /// the newest one for that text (compaction shortens the transcript). With none, the transcript is cut at
    /// `point` and the files stay as they are (`files_note` says so).
    pub fn rewind(&mut self, point: usize) -> anyhow::Result<Undone> {
        let Some(item) = self.items.get(point).filter(|i| i.is_message()) else {
            anyhow::bail!("there is no message of yours at that place in the conversation");
        };
        let text = crate::session::message_text(item);
        let cps = crate::undo::Checkpoints::new(&self.session.state_dir());
        let mut exact = None;
        let mut same_text = None;
        let mut back = 0;
        while let Some(cp) = cps.get(back)? {
            if cp.text.trim() == text.trim() {
                if cp.items.len() == point {
                    exact = Some(back);
                    break;
                }
                same_text.get_or_insert(back);
            }
            if cp.items.len() < point {
                break;
            }
            back += 1;
        }
        if let Some(back) = exact.or(same_text) {
            for _ in 0..back {
                cps.pop()?;
            }
            let cp = cps.pop()?.expect("the checkpoint was just read");
            return self.go_back(cp);
        }
        // No checkpoint for it (a fork, or a session from before undo): cut the transcript, and drop the
        // checkpoints of the messages after it.
        while cps.get(0)?.is_some_and(|cp| cp.items.len() > point) {
            cps.pop()?;
        }
        let tools_ran = self.items[point..].iter().any(|i| matches!(i, Item::ToolCall { .. }));
        self.items.truncate(point);
        self.notes.clear();
        self.edited_pending = false;
        self.save_transcript(true)?;
        if self.items.is_empty() {
            let _ = std::fs::remove_file(self.session.last_good_path());
        }
        self.session.journal("rewind", json!({"message": text, "items": self.items.len(), "files": false}));
        self.save_meta();
        // Only tools change files: with none run since, there is nothing to put back.
        let files_note = tools_ran.then(|| "files the agent changed after that message were not put back: the undo history has no copy of them".to_string());
        Ok(Undone { text, files: None, files_note })
    }

    /// Put the transcript, the plan and (when a snapshot was taken) the files back as `cp` saved them.
    fn go_back(&mut self, cp: crate::undo::Checkpoint) -> anyhow::Result<Undone> {
        let mut files = None;
        let mut files_note = self.snapshots_off.clone().map(|why| format!("files were not restored: {why}"));
        if let Some(commit) = &cp.snapshot {
            let snaps = crate::undo::Snapshots::new(&self.session.state_dir(), &self.workdir);
            match snaps.changed_since(commit).and_then(|changed| snaps.restore(commit).map(|before| (changed, before))) {
                Ok((changed, before)) => {
                    self.session.journal("undo_files", json!({"restored_to": commit, "saved_before": before, "files": changed}));
                    files = Some(changed);
                }
                Err(e) => files_note = Some(format!("files were not restored: {e}")),
            }
        } else if files_note.is_none() && self.config.undo_files {
            files_note = Some("files were not restored: no snapshot was taken for that message".into());
        }
        self.items = cp.items;
        self.notes.clear();
        self.edited_pending = false;
        self.plan_unseen = false;
        self.plan_idle = 0;
        if let Err(e) = crate::plan::Plan::store(&self.session.dir, cp.plan.as_ref()) {
            self.session.journal("plan_error", json!({"error": e.to_string()}));
        }
        self.observe(Event::Plan { plan: self.plan() });
        self.save_transcript(true)?;
        if self.items.is_empty() {
            let _ = std::fs::remove_file(self.session.last_good_path());
        }
        self.session.journal("undo", json!({"message": cp.text, "items": self.items.len()}));
        self.save_meta();
        Ok(Undone { text: cp.text, files, files_note })
    }

    /// Replace the older part of the transcript with a summary the model writes, when the person asks. Returns (items
    /// before, after), or None when there is too little to compact. A `PreCompact` hook that blocks it is an error.
    pub fn compact(&mut self) -> anyhow::Result<Option<(usize, usize)>> {
        self.compact_as("manual")
    }

    /// [`Agent::compact`], for `trigger` (`manual` or `auto`, as hooks are told). A `PreCompact` hook can block it
    /// (an error when manual, nothing done when automatic) or add instructions for the summary.
    fn compact_as(&mut self, trigger: &str) -> anyhow::Result<Option<(usize, usize)>> {
        self.load_transcript_if_edited("before compaction");
        let r = self.moment_quiet("PreCompact", trigger, json!({"trigger": trigger, "custom_instructions": null}));
        if let Some(why) = r.block.clone() {
            let shown = format!("PreCompact hook blocked compaction: {why}");
            self.hooks_said("PreCompact", &r, Some(shown.clone()));
            self.session.journal("compaction_blocked", json!({"trigger": trigger, "reason": why}));
            return match trigger {
                "manual" => Err(anyhow::anyhow!(shown)),
                _ => Ok(None),
            };
        }
        self.hooks_said("PreCompact", &r, None);
        let _running = self.session.mark_running();
        let t0 = now();
        let cap = self.context_cap();
        let done = crate::compaction::compact(
            self.provider.as_ref(),
            &self.config,
            &self.items,
            &self.meta.session_id,
            cap,
            &r.additional_context,
        );
        let attrs = match &done {
            Ok(Some(c)) => json!({"leeway.items_before": c.before, "leeway.items_after": c.after,
                                  "gen_ai.usage.input_tokens": c.usage.input_tokens, "gen_ai.usage.output_tokens": c.usage.output_tokens}),
            Ok(None) => json!({"leeway.compacted": false}),
            Err(e) => json!({"leeway.error": crate::trace::redact(&e.to_string().chars().take(500).collect::<String>())}),
        };
        self.trace.done("compaction", t0, now(), attrs);
        let done = done.map_err(|e| anyhow::anyhow!("compaction failed: {e}"))?;
        let Some(c) = done else { return Ok(None) };
        let pricing = self.pricing.clone();
        self.charge(crate::meter::kind::COMPACTION, &c.usage, pricing.as_ref());
        self.items = c.items;
        self.edited_pending = false;
        self.save_transcript(true)?;
        // The next context size is unknown until the next call; don't trigger again on the old number.
        self.meta.meter.last_context_tokens = 0;
        self.sent_chars = 0;
        self.session.journal("compaction", json!({"items_before": c.before, "items_after": c.after}));
        // The summary may have lost where the threads stand: tell the model again with its next message.
        crate::thread::forget_status_note(&self.session.dir);
        self.plan_unseen = true;
        let text = format!(
            "{COMPACTED_NOTE} into a summary ({} -> {} items).",
            c.before, c.after
        );
        self.observe(Event::Note { text });
        self.save_meta();
        self.moment("PostCompact", trigger, json!({"trigger": trigger, "compact_summary": c.summary}));
        Ok(Some((c.before, c.after)))
    }

    /// Guess the person's next message (see [`crate::suggest`]). The call's cost is counted in the meter; nothing is
    /// added to the transcript.
    pub fn suggest_next(&mut self) -> anyhow::Result<Option<String>> {
        if self.spend_stop().is_some() {
            return Ok(None);
        }
        // The cheapest selected model first (see [`crate::suggest::choose`]); the session's own if there is none, or
        // it can't be reached or fails, since a suggestion is worth one more try but not an error.
        if let Some(choice) = crate::suggest::choose(&self.config, &self.registry) {
            let mut cfg = crate::catalog::subagent_config(&self.config, &choice);
            let pricing = model_details(&mut cfg);
            if let Ok(provider) = self.registry.provider(&cfg) {
                if let Ok((text, usage)) = crate::suggest::suggest(provider.as_ref(), &cfg, &self.items, &self.meta.session_id) {
                    self.charge_on(crate::meter::kind::SUGGESTIONS, &cfg.model, &usage, pricing.as_ref());
                    self.save_meta();
                    return Ok(text);
                }
            }
        }
        let (text, usage) =
            crate::suggest::suggest(self.provider.as_ref(), &self.config, &self.items, &self.meta.session_id)
                .map_err(|e| anyhow::anyhow!("prompt suggestion failed: {e}"))?;
        let pricing = self.pricing.clone();
        self.charge(crate::meter::kind::SUGGESTIONS, &usage, pricing.as_ref());
        self.save_meta();
        Ok(text)
    }

    /// A title the person set while the session was open elsewhere (the app's rename, during a turn too) wins over
    /// the one in memory, so saving never undoes it.
    fn adopt_renamed_title(&mut self) {
        use crate::title::TitleSource;
        if self.meta.title_by == TitleSource::Person {
            return;
        }
        if let Ok(disk) = self.session.load_meta() {
            if disk.title_by == TitleSource::Person {
                self.meta.title = disk.title;
                self.meta.title_by = TitleSource::Person;
            }
        }
    }

    /// Ask the model once for a title, when the session still has its stand-in. Returns the new title, or None when
    /// there was nothing to do or nothing usable came back (the stand-in then stays, and is not asked about again).
    /// A title the person gave is never replaced.
    pub fn name_session(&mut self) -> anyhow::Result<Option<String>> {
        self.adopt_renamed_title();
        if !self.meta.title_by.is_task() || self.items.is_empty() || self.spend_stop().is_some() {
            return Ok(None);
        }
        let (title, usage) =
            crate::title::generate(self.provider.as_ref(), &self.config, &self.items, &self.meta.session_id)
                .map_err(|e| anyhow::anyhow!("naming the session failed: {e}"))?;
        let pricing = self.pricing.clone();
        self.charge(crate::meter::kind::TITLES, &usage, pricing.as_ref());
        self.adopt_renamed_title();
        if self.meta.title_by.is_task() {
            self.meta.title_by = crate::title::TitleSource::Model;
            if title.is_some() {
                self.meta.title = title.clone();
            }
        }
        let named = (self.meta.title_by == crate::title::TitleSource::Model).then_some(title).flatten();
        self.save_meta();
        Ok(named)
    }

    /// The estimated size of the next request, in tokens: the last request's, plus what the transcript grew by since
    /// (about four characters to a token). Before the first call and right after a compaction, the transcript alone.
    fn context_estimate(&self) -> u64 {
        let now = self.request_chars();
        let last = self.meta.meter.last_context_tokens;
        match (self.sent_chars, last) {
            (0, 0) => now / 4,
            // Opened again: the last request's size, unless the transcript alone is bigger.
            (0, last) => last.max(now / 4),
            (sent, last) => (last as i64 + (now as i64 - sent as i64) / 4).max(0) as u64,
        }
    }

    /// Keep the next request under the context cap, and under automatic compaction's threshold when that is on:
    /// compact when it would reach either (see [`crate::compaction::compact_at`]). Under a cap, when compacting can't
    /// bring it under, older tool output is shortened; returns why the turn has to stop when even that isn't enough.
    fn keep_context(&mut self) -> Option<String> {
        let cap = self.context_cap();
        let Some(at) = crate::compaction::compact_at(&self.config, cap) else { return None };
        if self.context_estimate() < at {
            self.compacted_for_size = false;
            return None;
        }
        // Compacting again right after a compaction that didn't help would only spend more on the same summary.
        if !std::mem::take(&mut self.compacted_for_size) {
            match self.compact_as("auto") {
                Ok(Some(_)) => {
                    self.compacted_for_size = true;
                    return None;
                }
                Ok(None) => {}
                Err(e) => self.notes.push(format!("[harness] automatic compaction failed: {e}")),
            }
        }
        let cap = cap?;
        if self.context_estimate() < cap {
            return None;
        }
        let trim = crate::context::TrimOldToolOutput { threshold_tokens: 0, keep_recent: 4, keep_chars: 2_000 };
        if let Some(note) = crate::context::ContextManager::before_call(&trim, &mut self.items, &self.meta.meter) {
            // Measured afresh from what is left.
            self.meta.meter.last_context_tokens = 0;
            self.sent_chars = 0;
            self.notes.push(note);
            if self.save_transcript(true).is_ok() && self.context_estimate() < cap {
                return None;
            }
        }
        // Last, the person's messages are shortened in what is sent, so one message too big for the cap on its own
        // doesn't stop the session. The chat keeps every message whole.
        let budget = (cap as f64 * crate::compaction::CAP_SHARE) as u64;
        let prompt = self.prompt.chars().count() as u64 / 4;
        let longest = self.items.iter().filter(|i| i.is_message()).map(|i| message_chars(i, None)).max().unwrap_or(0) as usize;
        let mut limit = self.message_limit().unwrap_or(longest);
        while limit > MIN_MESSAGE_CHARS {
            limit = (limit / 2).max(MIN_MESSAGE_CHARS);
            if prompt + chars_within(&self.items, Some(limit)) / 4 < budget {
                self.clip = Some((cap, limit));
                self.meta.meter.last_context_tokens = 0;
                self.sent_chars = 0;
                self.notes.push(format!(
                    "[harness] A message in this conversation is too long for the session's context limit of {} \
                     tokens, so only its start and end are sent; the marker in it says where the whole message is \
                     saved, and you can read parts of that file.",
                    meter::group(cap)
                ));
                self.session.journal("context_clip", json!({"cap": cap, "message_chars": limit}));
                return None;
            }
        }
        self.session.journal("context_cap", json!({"cap": cap, "estimate": self.context_estimate()}));
        let why = format!(
            "This session's context is over its limit of {} tokens and could not be made smaller. Raise the limit in \
             Settings › Session, or start a new session.",
            meter::group(cap)
        );
        // Kept in the transcript, so the chat still says why when it is opened again.
        self.items.push(Item::Note { text: why.clone() });
        let _ = self.save_transcript(true);
        Some(why)
    }

    /// The longest a person's message may be in a request, while the cap it was worked out for still applies.
    fn message_limit(&self) -> Option<usize> {
        let cap = self.context_cap()?;
        self.clip.filter(|(c, _)| *c == cap).map(|(_, limit)| limit)
    }

    /// Item `i`, a message of the person's, shortened to `limit` characters per text part for a request, or None
    /// when it fits. The whole message is saved beside the session's tool outputs, and the marker names that file.
    fn clip_message(&self, i: usize, item: &Item, limit: usize) -> Option<Item> {
        let Item::User { content } = item else { return None };
        if !item.is_message() || !content.iter().any(|p| matches!(p, Part::Text { text } if text.chars().count() > limit)) {
            return None;
        }
        let path = self.session.outputs_dir().join(format!("message_{i:04}.txt"));
        if !path.exists() {
            let _ = std::fs::create_dir_all(self.session.outputs_dir());
            let _ = std::fs::write(&path, item.text());
        }
        let shown = path.display().to_string();
        let content = content
            .iter()
            .map(|p| match p {
                Part::Text { text } => Part::Text { text: crate::util::truncate_middle(text, limit, Some(&shown)) },
                other => other.clone(),
            })
            .collect();
        Some(Item::User { content })
    }

    /// The transcript's size in characters as requests carry it.
    fn request_chars(&self) -> u64 {
        chars_within(&self.items, self.message_limit())
    }

    fn finish(&mut self, status: RunStatus, summary: &str, evals: &[Evaluation]) -> anyhow::Result<()> {
        self.meta.status = status.as_str().into();
        if status != RunStatus::Interrupted {
            self.meta.replied = Some(now());
        }
        self.meta.finish_summary = Some(summary.to_string());
        let mut md = format!("# {}\n\n{}\n", status.as_str(), summary);
        if !evals.is_empty() {
            md.push_str("\n## Evaluations\n\n");
            for e in evals {
                md.push_str(&format!(
                    "- {}: score {:.2}, {}{}\n",
                    e.evaluator,
                    e.score,
                    if e.passed { "passed" } else { "failed" },
                    if e.feedback.is_empty() { String::new() } else { format!(": {}", e.feedback) }
                ));
            }
        }
        std::fs::write(self.session.result_path(), md)?;
        let short: String = summary.chars().take(2000).collect();
        self.session.journal("finish", json!({"status": status.as_str(), "summary": short, "evaluations": evals}));
        self.save_transcript(true)?;
        self.save_meta();
        Ok(())
    }

    // ---- the loop -------------------------------------------------------------------------------------------------

    fn interrupted(&mut self) -> anyhow::Result<(RunStatus, String)> {
        for call_id in item::open_calls(&self.items) {
            self.items.push(Item::ToolResult { call_id, output: INTERRUPTED.into() });
        }
        self.notes.push("[harness] the user interrupted your previous turn.".into());
        self.session.journal("interrupt", json!({}));
        self.cancel.store(false, Ordering::SeqCst);
        self.save_transcript(true)?;
        self.save_meta();
        Ok((RunStatus::Interrupted, "interrupted".into()))
    }

    /// Call the model and run its tools until the turn ends.
    pub fn run_turn(&mut self, interactive: bool) -> anyhow::Result<(RunStatus, String)> {
        let depth = self.trace.depth();
        let who = if self.trace.joined() { "subagent" } else { "leeway" };
        self.trace.open(format!("invoke_agent {who}"), crate::trace::INTERNAL);
        self.trace.set("gen_ai.operation.name", "invoke_agent");
        self.trace.set("gen_ai.agent.name", who);
        self.trace.set("gen_ai.conversation.id", self.meta.session_id.clone());
        self.trace.set("gen_ai.provider.name", self.provider.name().to_string());
        self.trace.set("gen_ai.request.model", self.config.model.clone());
        self.trace.set("leeway.first_call", self.meta.meter.turn + 1);
        let before = (self.meta.meter.input_tokens, self.meta.meter.output_tokens, self.meta.meter.cost_usd);
        self.stop_cause = None;
        let result = self.run_turn_steps(interactive);
        // How the turn ended, for `Interrupt` hooks. A subagent's turn is part of its caller's.
        if let (Ok((status, _)), None) = (&result, &self.subagent) {
            let (source, reason) = match status {
                RunStatus::Interrupted => ("user", "stop"),
                RunStatus::StoppedByHook => ("system", self.stop_cause.unwrap_or("other")),
                _ => ("", ""),
            };
            if !source.is_empty() {
                self.moment("Interrupt", source, json!({"source": source, "reason": reason, "via": "client"}));
            }
        }
        let m = &self.meta.meter;
        let (calls, input, output, cost) = (m.turn, m.input_tokens - before.0.min(m.input_tokens), m.output_tokens - before.1.min(m.output_tokens), m.cost_usd - before.2);
        self.trace.close_to(depth + 1);
        self.trace.set("leeway.last_call", calls);
        self.trace.set("gen_ai.usage.input_tokens", input);
        self.trace.set("gen_ai.usage.output_tokens", output);
        if cost > 0.0 {
            self.trace.set("leeway.cost_usd", cost);
        }
        match &result {
            Ok((status, summary)) => {
                self.trace.set("leeway.status", status.as_str());
                match status {
                    RunStatus::Interrupted => self.trace.fail("cancelled", "the person stopped the turn"),
                    s if !s.ok() => self.trace.fail(error_type(*s), summary),
                    _ => {}
                }
            }
            Err(e) => self.trace.fail("internal", &e.to_string()),
        }
        self.trace.close_to(depth);
        let m = &self.meta.meter;
        let totals = json!({
            "gen_ai.conversation.id": self.meta.session_id,
            "gen_ai.provider.name": self.provider.name(),
            "gen_ai.request.model": self.config.model,
            "gen_ai.usage.input_tokens": m.input_tokens,
            "gen_ai.usage.output_tokens": m.output_tokens,
            "leeway.cached_tokens": m.cached_tokens,
            "leeway.cost_usd": m.cost_usd,
            "leeway.model_calls": m.turn,
            "leeway.tool_calls": m.tool_calls,
            "leeway.title": self.meta.title.clone().unwrap_or_default(),
        });
        self.trace.session_done(totals);
        result
    }

    fn run_turn_steps(&mut self, interactive: bool) -> anyhow::Result<(RunStatus, String)> {
        let start_turn = self.meta.meter.turn;
        let mut empty_replies = 0;
        self.docs_before = None;
        self.stop_continuations = 0;
        loop {
            if let Some(why) = self.hook_stop.take() {
                self.save_transcript(true)?;
                self.save_meta();
                return Ok((RunStatus::StoppedByHook, why));
            }
            if let Some(max) = self.config.max_turns {
                if self.meta.meter.turn - start_turn >= max {
                    return Ok((RunStatus::StoppedMaxTurns, format!("max_turns={max} reached")));
                }
            }
            if let Some(why) = self.spend_stop() {
                self.session.journal("spend_limit", json!({"reason": why, "spent_usd": self.meta.meter.cost_usd}));
                self.save_meta();
                return Ok((RunStatus::StoppedMaxCost, why));
            }
            if self.cancel.load(Ordering::SeqCst) {
                return self.interrupted();
            }
            self.take_steering();
            self.load_transcript_if_edited("before the call");
            if std::mem::take(&mut self.plan_unseen) {
                self.plan_note(", shown again because the conversation before it changed");
            }
            self.background_hooks();
            self.sandbox_note();
            self.flush_notes();
            if let Some(why) = self.keep_context() {
                self.flush_notes();
                self.save_meta();
                return Ok((RunStatus::ContextFull, why));
            }
            self.meta.meter.turn += 1;
            for m in self.registry.context_managers().to_vec() {
                if let Some(note) = m.before_call(&mut self.items, &self.meta.meter) {
                    self.notes.push(note);
                }
            }
            self.flush_notes();
            let turn = self.meta.meter.turn;
            self.session.mark_doing(&crate::session::Doing::default());
            self.observe(Event::ModelCall { turn });
            let resp = match self.call_model() {
                Ok(r) => r,
                Err(ProviderError::Cancelled) => return self.interrupted(),
                Err(e) => match self.recover(&e)? {
                    true => continue,
                    false => {
                        let body = e.body().to_lowercase();
                        let status = if body.contains("context_length_exceeded")
                            || body.contains("context length")
                            || body.contains("context window")
                            || body.contains("prompt is too long")
                            || body.contains("maximum context")
                        {
                            RunStatus::ContextFull
                        } else {
                            RunStatus::Error
                        };
                        self.session.journal("error", json!({"error": e.to_string()}));
                        self.save_transcript(false)?;
                        self.save_meta();
                        let shown = format!("the model call failed: {e}");
                        self.stop_failure(error_kind(&e), Some(e.to_string()), &shown);
                        return Ok((status, shown));
                    }
                },
            };
            self.edited_pending = false; // the API accepted what was sent
            let pricing = self.pricing.clone();
            self.charge(crate::meter::kind::TURNS, &resp.usage, pricing.as_ref());
            self.last_usage = Some(resp.usage);
            let reply: String = resp
                .items
                .iter()
                .filter_map(|i| match i {
                    Item::Assistant { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            let calls: Vec<(String, String, String)> = resp
                .items
                .iter()
                .filter_map(|i| match i {
                    Item::ToolCall { call_id, name, arguments } => Some((call_id.clone(), name.clone(), arguments.clone())),
                    _ => None,
                })
                .collect();
            if calls.is_empty() && reply.trim().is_empty() && resp.incomplete.is_none() {
                // A completed call can still hold no answer: retry without adding empty turns to the context.
                empty_replies += 1;
                self.session.journal("empty_reply", json!({"count": empty_replies}));
                if empty_replies >= 3 {
                    self.save_meta();
                    let shown = "the model returned no text or tool calls in 3 consecutive responses";
                    self.stop_failure("unknown", None, shown);
                    return Ok((RunStatus::Error, shown.into()));
                }
                self.observe(Event::Retry { reason: "the model sent an empty reply".into(), wait_s: 0.2, attempt: empty_replies });
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            empty_replies = 0;
            let keep_reasoning = self.config.keep_reasoning;
            self.items.extend(resp.items.into_iter().filter(|i| keep_reasoning || !matches!(i, Item::Reasoning { .. })));
            self.sent_chars = self.request_chars();
            if let Some(why) = &resp.incomplete {
                self.notes.push(format!("[harness] the model response was cut off: {why}"));
            }
            if !reply.is_empty() {
                self.session.journal("assistant", json!({"text": reply}));
                self.observe(Event::Assistant { text: reply.clone() });
            }
            if self.docs_before.is_none() && self.picks_up(&calls) {
                self.docs_before = Some(crate::artifact::documents(&self.artifact_roots()));
            }
            let batch_start = std::time::SystemTime::now();
            let artifacts_before = self.artifact_ids();
            for (k, (call_id, name, arguments)) in calls.iter().enumerate() {
                if self.cancel.load(Ordering::SeqCst) {
                    return self.interrupted();
                }
                if self.hook_stop.is_some() {
                    // A hook ended the turn: the calls after it don't run.
                    self.items.push(Item::ToolResult { call_id: call_id.clone(), output: format!("{name}: not run: a hook ended the turn") });
                    continue;
                }
                let output = self.run_tool(k + 1, call_id, name, arguments);
                self.items.push(Item::ToolResult { call_id: call_id.clone(), output });
                if name == crate::plan::TOOL {
                    self.plan_idle = 0;
                    self.observe(Event::Plan { plan: self.plan() });
                } else {
                    self.plan_idle += 1;
                }
                if self.cancel.load(Ordering::SeqCst) {
                    return self.interrupted();
                }
            }
            if !calls.is_empty() {
                self.keep_artifacts(&calls, batch_start, &artifacts_before);
                self.show_images();
            }
            self.remind_plan();
            self.load_transcript_if_edited("mid-turn");
            self.flush_notes();
            let line = self.meta.meter.status_line(self.context_limit(), self.elapsed());
            if self.config.status_line {
                self.items.push(Item::note(line.clone()));
            }
            self.save_transcript(true)?;
            self.save_meta();
            let sid = self.hook_session();
            let info = self.hook_info();
            let wd = self.workdir.clone();
            if !calls.is_empty() {
                self.stop_continuations = 0;
            }
            let ev = TurnEvent {
                session: &sid,
                cwd: &wd,
                turn: self.meta.meter.turn,
                status_line: &line,
                tool_calls: calls.len(),
                last_assistant_message: &reply,
                stop_hook_active: self.stop_continuations > 0,
                info: &info,
            };
            let mut said = self.run_hooks("post_turn", |h| h.turn_end(&ev));
            // A reply cut off by the output limit is not the model's decision to stop: it gets another call.
            let stopping = calls.is_empty() && resp.incomplete.is_none();
            // A subagent's end is `SubagentStop`, in place of `Stop`.
            let stop = if self.subagent.is_some() { "SubagentStop" } else { "Stop" };
            if let (true, Some(sub)) = (stopping, self.subagent.clone()) {
                let fields = json!({
                    "stop_hook_active": self.stop_continuations > 0,
                    "agent_id": sub.agent_id,
                    "agent_type": sub.agent_type,
                    "agent_transcript_path": self.session.transcript_path(),
                    "last_assistant_message": reply,
                });
                said.merge(self.moment_quiet("SubagentStop", &sub.agent_type, fields));
            }
            if !stopping {
                self.hooks_said(stop, &said, None);
                continue;
            }
            let says: Vec<String> = said.additional_context.iter().map(|c| format!("{stop} hook says: {c}")).collect();
            let keep_going = said.stop_turn.is_none() && (said.block.is_some() || !said.additional_context.is_empty());
            if keep_going && self.stop_continuations < STOP_CONTINUATIONS_MAX {
                self.stop_continuations += 1;
                let mut note = format!("[hook] A {stop} hook asks you to keep working before you stop.");
                if let Some(reason) = &said.block {
                    note.push_str(&format!("\n{stop} hook feedback:\n{reason}"));
                }
                for c in &said.additional_context {
                    note.push_str(&format!("\n{stop} hook additional context:\n{c}"));
                }
                self.notes.push(note);
                self.hooks_said(stop, &said, says.first().cloned());
                self.session.journal("stop_hook_continue", json!({"count": self.stop_continuations}));
                continue;
            }
            let capped = keep_going.then(|| {
                format!("{stop} hooks kept the agent going {STOP_CONTINUATIONS_MAX} times in a row, so it stopped.")
            });
            self.hooks_said(stop, &said, capped);
            // `"continue": false` on Stop only ends the turn, which is happening anyway.
            self.hook_stop = None;
            return Ok((if interactive { RunStatus::Replied } else { RunStatus::Done }, reply));
        }
    }

    /// Add messages sent while the turn ran (see [`Agent::steer_handle`]). While a tool call is open (one waiting
    /// for the person's yes) they wait, kept with the session (see [`Session::sent`]).
    fn take_steering(&mut self) {
        let open = !item::open_calls(&self.items).is_empty();
        // Reports from threads, and notes about finished media jobs, that arrived while the turn runs are taken in
        // before the next model call too.
        let reports = self.meta.thread_of.is_none() && crate::thread::has_reports(&self.session.dir);
        if !open && (reports || crate::thread::has_media(&self.session.dir)) {
            if let Some(r) = self.take_thread_news() {
                self.flush_notes();
                self.add_reports(r);
            }
        }
        if open {
            return;
        }
        let queued: Vec<String> = self.steer.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect();
        if queued.is_empty() {
            return;
        }
        self.notes.push(STEERED_NOTE.to_string());
        self.flush_notes();
        for text in queued {
            self.session.journal("steer", json!({"text": text}));
            self.items.push(Item::user_text(text));
        }
        // In the transcript before they leave the list of messages on their way, so no reader misses them.
        let _ = self.save_transcript(false);
        let q = self.steer.lock().unwrap_or_else(|e| e.into_inner());
        self.session.save_sent(&q);
    }

    /// Try to repair the transcript after a failed call. Returns whether to call again.
    fn recover(&mut self, e: &ProviderError) -> anyhow::Result<bool> {
        let status = e.status().unwrap_or(0);
        let body = e.body().to_lowercase();
        if self.edited_pending && matches!(status, 400 | 422) && self.session.last_good_path().is_file() {
            let raw = std::fs::read(self.session.last_good_path())?;
            self.items = parse_transcript(&raw).map_err(|err| anyhow::anyhow!("last good transcript: {err}"))?;
            let short: String = e.body().chars().take(1500).collect();
            self.notes.push(format!(
                "[harness] the API rejected your edited transcript (HTTP {status}); the last accepted transcript was \
                 restored. Error: {short}"
            ));
            self.session.journal("transcript_revert", json!({"error": short}));
            self.edited_pending = false;
            self.save_transcript(false)?;
            return Ok(true);
        }
        let unpaired = ["tool_use` ids were found without `tool_result", "no tool output found for function call",
            "must be followed by tool messages", "tool_call_id"];
        if status == 400 && unpaired.iter().any(|p| body.contains(p)) && item::pair_calls(&mut self.items, NO_RESULT) > 0 {
            self.save_transcript(false)?;
            return Ok(true);
        }
        if matches!(status, 400 | 422)
            && (body.contains("image") || body.contains("vision"))
            && item::strip_images(&mut self.items) > 0
        {
            let short: String = e.body().chars().take(1000).collect();
            self.notes.push(format!(
                "[harness] the API rejected an attached image (HTTP {status}), so every image attached so far was \
                 removed from your transcript. Inspect such files with bash before viewing them. Error: {short}"
            ));
            self.save_transcript(false)?;
            return Ok(true);
        }
        if status == 400
            && ["reasoning", "encrypted", "thinking", "signature"].iter().any(|w| body.contains(w))
            && item::strip_reasoning(&mut self.items) > 0
        {
            self.notes.push("[harness] the API rejected earlier reasoning items, so they were removed from your transcript.".into());
            self.save_transcript(false)?;
            return Ok(true);
        }
        Ok(false)
    }

    /// One call with retries for rate limits, server errors and lost connections.
    fn call_model(&mut self) -> Result<Response, ProviderError> {
        self.trace.open(format!("chat {}", self.config.model), crate::trace::CLIENT);
        self.trace.set("gen_ai.operation.name", "chat");
        self.trace.set("gen_ai.provider.name", self.provider.name().to_string());
        self.trace.set("gen_ai.request.model", self.config.model.clone());
        self.trace.set("leeway.turn", self.meta.meter.turn);
        let r = self.call_model_tries();
        match &r {
            Ok(resp) => {
                let u = &resp.usage;
                self.trace.set("gen_ai.usage.input_tokens", u.input_tokens);
                self.trace.set("gen_ai.usage.output_tokens", u.output_tokens);
                self.trace.set("leeway.cached_tokens", u.cached_tokens);
                let cost = u.cost_usd.or_else(|| self.pricing.as_ref().map(|p| meter::cost(p, u)));
                if let Some(c) = cost {
                    self.trace.set("leeway.cost_usd", c);
                }
                let calls = resp.items.iter().filter(|i| matches!(i, Item::ToolCall { .. })).count();
                let reason = match &resp.incomplete {
                    Some(_) => "length",
                    None if calls > 0 => "tool_calls",
                    None => "stop",
                };
                self.trace.set("gen_ai.response.finish_reasons", json!([reason]));
                self.trace.set("leeway.tool_calls", calls);
                let chars: usize = resp
                    .items
                    .iter()
                    .map(|i| match i {
                        Item::Assistant { text } => text.chars().count(),
                        _ => 0,
                    })
                    .sum();
                self.trace.set("leeway.reply_chars", chars);
            }
            Err(e) => {
                let kind = provider_error_type(e);
                self.trace.fail(kind, &e.to_string());
            }
        }
        self.trace.close();
        r
    }

    fn call_model_tries(&mut self) -> Result<Response, ProviderError> {
        let tools = self.tool_specs();
        let limit = self.config.request_max_retries;
        let mut attempt = 0u32;
        loop {
            // Images are named by path in the transcript; they are read when the request is built.
            let items = self.items_for_request();
            let req = Request {
                system: &self.prompt,
                items: &items,
                tools: &tools,
                config: &self.config,
                session_id: &self.meta.session_id,
            };
            let t0 = now();
            let result = if self.config.stream {
                let observer = &mut self.observer;
                let mut on = |d: Delta| {
                    if let Some(f) = observer.as_mut() {
                        let ev = match d {
                            Delta::Text(text) => Event::Delta { text, reasoning: false },
                            Delta::Reasoning(text) => Event::Delta { text, reasoning: true },
                        };
                        f(&ev);
                    }
                };
                let mut sink = StreamSink { on_delta: &mut on, cancel: &self.cancel };
                self.provider.stream(&req, &mut sink)
            } else {
                self.provider.complete(&req)
            };
            let dur = ((now() - t0) * 1000.0).round() / 1000.0;
            match result {
                Ok(r) => {
                    self.session.journal(
                        "model_call",
                        json!({"turn": self.meta.meter.turn, "duration_s": dur, "input_tokens": r.usage.input_tokens,
                               "cached_tokens": r.usage.cached_tokens, "output_tokens": r.usage.output_tokens}),
                    );
                    // How fast this model answers, for the models file's speed column.
                    crate::models_file::record_speed(&self.config.provider, &self.config.model, r.usage.output_tokens, dur);
                    return Ok(r);
                }
                Err(e) if e.retryable() && attempt < limit && !self.cancel.load(Ordering::SeqCst) => {
                    let wait = match &e {
                        ProviderError::Http { retry_after: Some(s), .. } => s.min(120.0),
                        _ => (0.5 * 2f64.powi(attempt as i32)).min(30.0),
                    };
                    attempt += 1;
                    let reason = e.to_string().chars().take(300).collect::<String>();
                    self.session.journal("retry", json!({"reason": reason, "wait_s": wait, "attempt": attempt}));
                    self.trace.event(
                        "retry",
                        json!({"error.type": provider_error_type(&e), "leeway.wait_s": wait, "leeway.attempt": attempt}),
                    );
                    self.observe(Event::Retry { reason, wait_s: wait, attempt });
                    let until = now() + wait;
                    while now() < until && !self.cancel.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
                Err(e) => {
                    self.session.journal("model_error", json!({"error": e.to_string()}));
                    return Err(e);
                }
            }
        }
    }

    /// The transcript with image paths resolved to data. An image that cannot be read becomes a text note.
    fn items_for_request(&self) -> Vec<Item> {
        let max = self.config.image_max_bytes;
        let limit = self.message_limit();
        self.items
            .iter()
            .enumerate()
            .map(|(i, it)| match limit.and_then(|l| self.clip_message(i, it, l)) {
                Some(short) => short,
                None => it.clone(),
            })
            .map(|it| match &it {
                Item::User { content } if content.iter().any(|p| matches!(p, Part::Image { data: None, .. })) => {
                    let content = content
                        .iter()
                        .map(|p| match p {
                            Part::Image { path: Some(path), data: None, .. } => {
                                let pb = if Path::new(path).is_absolute() { PathBuf::from(path) } else { self.workdir.join(path) };
                                match crate::util::load_image(&pb, max) {
                                    Ok((mime, data)) => Part::Image { path: Some(path.clone()), data: Some(data), mime: Some(mime) },
                                    Err(e) => Part::Text { text: format!("[image not attached: {e}]") },
                                }
                            }
                            other => other.clone(),
                        })
                        .collect();
                    Item::User { content }
                }
                other => other.clone(),
            })
            .collect()
    }

    /// Follow the registry's permission gate for one tool call (see [`crate::permission`]). Returns why the call
    /// may not run, or None to run it. Only destructive calls wait on the person in the Auto mode: a harmless call, a
    /// command that only reads or builds runs at once, a command that plainly destroys something asks, and anything
    /// else gets a short model check (its cost is counted) that asks only about destructive or one-way steps.
    fn permission(&mut self, call: &mut Asking<'_>, harmless: bool, asks_first: Option<String>) -> Option<String> {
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
        let command = (name == "bash").then(|| args.get("command").and_then(Value::as_str).unwrap_or("")).map(crate::shell_check::classify);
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
    fn ask_person(&mut self, call: &mut Asking<'_>, reason: Option<&str>) -> Option<String> {
        let name = call.name;
        let fields = json!({"tool_name": name, "tool_input": call.args, "permission_suggestions": []});
        let r = self.moment("PermissionRequest", name, fields);
        match r.permission {
            Some(Permission::Allow) => {
                if let Some(new) = r.updated_input {
                    if let Some(problem) = invalid_arguments(call.spec, &new) {
                        return Some(format!(
                            "a PermissionRequest hook changed the arguments to ones the tool can't take ({problem})"
                        ));
                    }
                    let logged: Value = serde_json::from_str(&crate::trace::redact(&new.to_string())).unwrap_or_else(|_| new.clone());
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
                return Some(format!("{} {why}", r.permission_source.as_deref().unwrap_or("[hook]")));
            }
            _ => {}
        }
        let Some(gate) = self.registry.gate() else {
            return Some("nobody can be asked here".into());
        };
        self.notify("permission_prompt", "Permission needed", &format!("Leeway needs your permission to use {name}"));
        let t0 = now();
        let answer = gate.ask(name, call.args, reason);
        self.trace.done("permission.wait", t0, now(), json!({"leeway.allowed": answer.is_none()}));
        let refused = answer?;
        if !call.flagged {
            return Some(refused);
        }
        let reason = reason.unwrap_or_default();
        let fields = json!({"tool_name": name, "tool_input": call.args, "tool_use_id": call.call_id, "reason": reason});
        let r = self.moment("PermissionDenied", name, fields);
        if r.retry && !reason.starts_with(crate::permission::COULDNT_CHECK) {
            return Some(format!("{refused}\n\nA PermissionDenied hook says you may try this tool call again."));
        }
        Some(refused)
    }

    /// The Auto mode's model check of one call: its verdict, or why it couldn't judge the call (starting with
    /// [`crate::permission::COULDNT_CHECK`]).
    fn check(&mut self, name: &str, args: &Value) -> Result<crate::permission::Verdict, String> {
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
    fn confine(
        &mut self,
        name: &str,
        args: &Value,
        env: &crate::tool::ToolEnv,
    ) -> Result<(Option<crate::sandbox::Confine>, bool), String> {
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
                return Err("the sandbox settings don't let commands run outside it".into());
            }
            let Some(gate) = gate.filter(|_| can_ask) else {
                return Err("commands can't leave the sandbox without the person's yes, and nobody can be asked here".into());
            };
            let why = "It asks to run outside the sandbox, with no limits on files or network.";
            self.notify("permission_prompt", "Permission needed", &format!("Leeway needs your permission to run {name} outside the sandbox"));
            if let Some(reason) = gate.ask(name, args, Some(why)) {
                return Err(reason);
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
                Ok((Some(crate::sandbox::Confine::start(resolved, backend.clone())?), false))
            }
            Err(problem) => {
                let gate = gate.filter(|_| can_ask && policy.if_unavailable == sb::Unavailable::Ask);
                let Some(gate) = gate else {
                    let fix = problem.fix.as_deref().map(|f| format!(" {f}")).unwrap_or_default();
                    return Err(format!("the sandbox can't start here ({}).{fix}", problem.reason));
                };
                let why = format!(
                    "The sandbox can't start here ({}). Run commands without it for the rest of this session?",
                    problem.reason
                );
                self.notify("permission_prompt", "Permission needed", &format!("Leeway needs your permission to run {name} without the sandbox"));
                if let Some(reason) = gate.ask(name, args, Some(&why)) {
                    return Err(reason);
                }
                self.sandbox_waived = true;
                self.session.journal("sandbox_waived", json!({"reason": problem.reason}));
                Ok((None, true))
            }
        }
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
    fn hook_session(&self) -> String {
        match &self.subagent {
            Some(s) => s.parent_session.clone(),
            None => self.meta.session_id.clone(),
        }
    }

    /// Run one of the other events (see [`crate::hooks::MOMENTS`]) on every hook, keep what the hooks did
    /// and return their answer.
    fn moment(&mut self, event: &str, subject: &str, fields: Value) -> HookResponse {
        let r = self.moment_quiet(event, subject, fields);
        self.hooks_said(event, &r, None);
        r
    }

    /// [`Agent::moment`] without keeping what the hooks did, for a caller that adds its own message.
    fn moment_quiet(&mut self, event: &str, subject: &str, fields: Value) -> HookResponse {
        let sid = self.hook_session();
        let info = self.hook_info();
        let wd = self.workdir.clone();
        let ev = SessionEvent { session: &sid, cwd: &wd, info: &info };
        self.run_hooks(event, |h| h.moment(&ev, event, subject, &fields))
    }

    /// Tell `StopFailure` hooks the turn ended on a failed model call. A subagent's failure is its caller's tool error.
    fn stop_failure(&mut self, error: &str, details: Option<String>, shown: &str) {
        if self.subagent.is_some() {
            return;
        }
        let details: Option<String> = details.map(|d| d.chars().take(2000).collect());
        self.moment("StopFailure", error, json!({"error": error, "error_details": details, "last_assistant_message": shown}));
    }

    /// Tell `Notification` hooks about something that waits on the person.
    fn notify(&mut self, kind: &str, title: &str, message: &str) {
        if self.subagent.is_some() && kind != "permission_prompt" {
            return;
        }
        self.moment("Notification", kind, json!({"notification_type": kind, "title": title, "message": message}));
    }

    /// Run `call` on every hook at once, timing each for the turn's hook stats under `method` (one of
    /// [`crate::hooks::EVENTS`]), and merge what they say in the order the hooks were added. While they run, the
    /// `statusMessage` of a hook that started is shown (see [`Event::HookStatus`]).
    fn run_hooks(&mut self, method: &str, call: impl Fn(&dyn Hook) -> HookResponse + Sync) -> HookResponse {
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
    fn background_hooks(&mut self) {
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
    fn hooks_said(&mut self, event: &str, r: &HookResponse, extra: Option<String>) {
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
    fn start_hooks(&mut self) {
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
            self.notes.push(format!("[hook] SessionStart hook additional context:\n{c}"));
        }
        if let Some(sub) = self.subagent.clone() {
            let r = self.moment("SubagentStart", &sub.agent_type, json!({"agent_id": sub.agent_id, "agent_type": sub.agent_type}));
            for c in &r.additional_context {
                self.notes.push(format!("[hook] SubagentStart hook additional context:\n{c}"));
            }
        }
        self.hook_env = crate::hooks::read_env_file(&env_file);
        // A start hook can't end a turn that hasn't begun.
        self.hook_stop = None;
    }

    /// Tell the hooks the person sent `prompt`, before the model is called. Returns the context they add for the
    /// model, or why a hook dropped the message. A subagent tells them nothing, so its task and end aren't taken for
    /// the person's.
    fn prompt_hooks(&mut self, prompt: &str) -> Result<Vec<String>, String> {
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
        Ok(r.additional_context.iter().map(|c| format!("[hook] UserPromptSubmit hook additional context:\n{c}")).collect())
    }

    /// Tell `UserPromptExpansion` hooks the person's `/command args` is about to become a prompt. Returns the context
    /// they add for the model, or why a hook stopped the command.
    fn expansion_hooks(&mut self, typed: &str) -> Result<Vec<String>, String> {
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
        Ok(r.additional_context.iter().map(|c| format!("[hook] UserPromptExpansion hook additional context:\n{c}")).collect())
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

    fn run_tool(&mut self, k: usize, call_id: &str, name: &str, arguments: &str) -> String {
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

    fn run_tool_steps(&mut self, k: usize, call_id: &str, name: &str, arguments: &str) -> String {
        self.meta.meter.tool_calls += 1;
        let args: Value = match serde_json::from_str(if arguments.trim().is_empty() { "{}" } else { arguments }) {
            Ok(v) => v,
            Err(e) => {
                self.trace.fail("bad_request", "arguments are not valid JSON");
                return format!("{name}: arguments are not valid JSON ({e})");
            }
        };
        // The journal keeps what the model asked for, with secrets taken out.
        let logged: Value = serde_json::from_str(&crate::trace::redact(&args.to_string())).unwrap_or_else(|_| args.clone());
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
        let ev = ToolEvent {
            session: &sid,
            cwd: &wd,
            tool: name,
            args: &args,
            tool_use_id: Some(call_id),
            info: &info,
        };
        let said = self.run_hooks("pre_tool", |h| h.before_tool(&ev));
        self.hooks_said("PreToolUse", &said, None);
        let mut context: Vec<String> = said.additional_context.iter().map(|c| format!("PreToolUse hook additional context:\n{c}")).collect();
        let denied = (said.permission == Some(Permission::Deny)).then(|| said.permission_reason.clone().unwrap_or_default());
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
                let out = format!("{name}: blocked: a hook changed the arguments to ones the tool can't take ({problem})");
                self.trace.fail("tool_blocked", &out);
                self.observe(Event::ToolEnd { name: name.into(), ok: false, output: out.clone() });
                return out;
            }
            let logged: Value = serde_json::from_str(&crate::trace::redact(&new.to_string())).unwrap_or_else(|_| new.clone());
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
                    Some(_) => self.ask_person(&mut Asking { name, args: &mut args, spec: &spec, call_id, flagged: false }, Some(&why)),
                    None => Some(format!("a hook asks for the person's approval and nobody can be asked here: {why}")),
                }
            }
            _ => {
                let (harmless, asks_first) = (tool.harmless(&args), tool.asks_first(&args, &self.workdir));
                self.permission(&mut Asking { name, args: &mut args, spec: &spec, call_id, flagged: false }, harmless, asks_first)
            }
        };
        if let Some(reason) = decided {
            let out = format!("{name}: not run: {reason}");
            self.trace.fail("declined", &reason);
            self.session.journal("tool_declined", json!({"tool": name, "reason": reason}));
            self.observe(Event::ToolEnd { name: name.into(), ok: false, output: out.clone() });
            return out;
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
        let ev = ToolEvent {
            session: &sid,
            cwd: &wd,
            tool: name,
            args: &args,
            tool_use_id: Some(call_id),
            info: &info,
        };
        let outcome = ToolOutcome { ok, output: &output, duration_s: dur };
        let after = self.run_hooks("post_tool", |h| h.after_tool(&ev, &outcome));
        self.hooks_said(if ok { "PostToolUse" } else { "PostToolUseFailure" }, &after, None);
        let event = if ok { "PostToolUse" } else { "PostToolUseFailure" };
        if let Some(reason) = &after.block {
            context.push(format!("{event} hook feedback:\n{reason}"));
        }
        context.extend(after.additional_context.iter().map(|c| format!("{event} hook additional context:\n{c}")));
        self.session.journal(
            "tool_result",
            json!({"tool": name, "ok": ok, "duration_s": (dur * 10.0).round() / 10.0, "chars": output.chars().count(),
                   "output": output_path}),
        );
        if output.contains(crate::sandbox::sb::report::BLOCKED) {
            let lines: Vec<&str> = output.lines().filter(|l| l.starts_with(crate::sandbox::sb::report::BLOCKED)).collect();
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

/// A failed run's `error.type` in its trace.
fn error_type(status: RunStatus) -> &'static str {
    match status {
        RunStatus::ContextFull => "context_overflow",
        RunStatus::Interrupted => "cancelled",
        RunStatus::StoppedMaxTurns | RunStatus::StoppedMaxCost => "stopped",
        _ => "internal",
    }
}

/// The transcript's size in characters, as the context estimate counts it.
/// The fewest characters of a message that are sent when messages are shortened for the context cap.
const MIN_MESSAGE_CHARS: usize = 2_000;

/// The transcript's size in characters, with each of the person's messages counted at most `limit` characters.
fn chars_within(items: &[Item], limit: Option<usize>) -> u64 {
    items.iter().map(|i| if i.is_message() { message_chars(i, limit) } else { i.text().chars().count() as u64 }).sum()
}

/// A message's size in characters, its text parts counted at most `limit` each (plus the marker that says so).
fn message_chars(item: &Item, limit: Option<usize>) -> u64 {
    let Item::User { content } = item else { return 0 };
    content
        .iter()
        .map(|p| match p {
            Part::Text { text } => {
                let n = text.chars().count();
                limit.filter(|l| n > *l).map_or(n, |l| l + 120) as u64
            }
            Part::Image { .. } => 0,
        })
        .sum()
}

/// A model call's `error.type` in its trace, from the fixed list.
fn provider_error_type(e: &ProviderError) -> &'static str {
    match e {
        ProviderError::Cancelled => "cancelled",
        ProviderError::Network(m) if m.to_lowercase().contains("timed out") || m.to_lowercase().contains("timeout") => "timeout",
        ProviderError::Network(_) => "network",
        ProviderError::Http { status: 429, .. } => "rate_limited",
        ProviderError::Http { status: 529 | 503, .. } => "overloaded",
        ProviderError::Http { status: 401 | 403, .. } => "auth",
        ProviderError::Http { status: 408 | 504, .. } => "timeout",
        ProviderError::Http { body, .. } if body.to_lowercase().contains("context") && body.to_lowercase().contains("length") => "context_overflow",
        ProviderError::Http { status: 400..=499, .. } => "bad_request",
        ProviderError::Http { .. } => "overloaded",
        ProviderError::Other(_) => "internal",
    }
}

/// The price of the config's model, and its context window filled in when config.json doesn't give one: from
/// `pricing_per_token`, else the provider's cached model list, the person's entries and Leeway's own notes.
/// The error type `StopFailure` hooks are told for a failed model call.
fn error_kind(e: &ProviderError) -> &'static str {
    let body = e.body().to_lowercase();
    match e {
        ProviderError::Http { status: 429, .. } => "rate_limit",
        ProviderError::Http { status: 401 | 403, .. } => "authentication_failed",
        ProviderError::Http { status: 402, .. } => "billing_error",
        ProviderError::Http { status: 404, .. } => "model_not_found",
        ProviderError::Http { status, .. } if *status >= 500 => "server_error",
        ProviderError::Http { .. } if body.contains("model") && (body.contains("not found") || body.contains("does not exist")) => {
            "model_not_found"
        }
        ProviderError::Http { status: 400 | 413 | 422, .. } => "invalid_request",
        ProviderError::Network(_) => "server_error",
        _ => "unknown",
    }
}

fn model_details(config: &mut Config) -> Option<Pricing> {
    let info = crate::catalog::lookup(config, &config.provider, &config.model);
    if config.context_window.is_none() {
        config.context_window = info.context_window;
    }
    config.pricing_per_token.clone().or(info.pricing).or_else(|| meter::builtin_pricing(&config.model))
}

/// Give the agent the `subagent` tool when `subagents` is on (built from the registry as it is, so subagents can't
/// start their own), or take it away when it is off.
fn install_subagent(registry: &mut Registry, config: &Config, workdir: &Path) {
    registry.remove_tool(crate::subagent::NAME);
    if config.subagents {
        let mut base = registry.clone();
        for name in crate::thread::TOOLS {
            base.remove_tool(name);
        }
        let tool = crate::subagent::SubagentTool::new(base, config, workdir);
        registry.add_tool(Arc::new(tool));
    }
}

/// What the model is told about the sandbox commands run in now: its summary, or None when commands run without one
/// (it is off, or the session has no tool that runs commands).
fn sandbox_line(config: &Config, registry: &Registry) -> Option<String> {
    let sandbox = crate::sandbox::effective(config, registry.net_limits());
    (sandbox.enabled && registry.tools().iter().any(|t| t.runs_commands())).then(|| sandbox.summary())
}

/// The argument with which a tool that runs commands asks to run one outside the sandbox.
const OUTSIDE_SANDBOX: &str = "outside_sandbox";

/// How [`sandbox_line`] reads when commands run without a sandbox, in the note that says the setting changed.
const SANDBOX_OFF: &str = "off. Commands run without a sandbox, with no limits on files or network.";

/// The start of the note the model gets when the sandbox setting changes during a session (see
/// [`Agent::sandbox_note`]).
pub const SANDBOX_CHANGED: &str = "[harness] The sandbox settings changed";

/// What the model was last told about the sandbox, read back from `items`: the `sandbox: ` line of the newest note
/// that said it changed, else of the first message's environment (no such line there: off). None when neither is in
/// the transcript any more (it was compacted away).
fn sandbox_told(items: &[Item]) -> Option<String> {
    fn line(text: &str) -> Option<String> {
        text.lines().find_map(|l| l.strip_prefix("sandbox: ")).map(str::to_string)
    }
    for it in items.iter().rev() {
        if let Item::Note { text } = it {
            if text.starts_with(SANDBOX_CHANGED) {
                return line(text);
            }
        }
    }
    let first = items.iter().find(|i| matches!(i, Item::User { .. }))?.text();
    let env = first.strip_prefix("<context>\n<environment>\n")?;
    let env = &env[..env.find("</environment>")?];
    Some(line(env).unwrap_or_else(|| SANDBOX_OFF.to_string()))
}

/// The context sent once, as the start of a new session's first message: the environment, the person's and the
/// project's AGENTS.md, MEMORY.md and the skills (how many, or where each is when the session can't search them).
pub fn context_block(config: &Config, workdir: &Path, registry: &Registry) -> String {
    let (y, mo, d, ..) = crate::util::civil(now() as u64);
    let mut env = format!(
        "working directory: {}\nplatform: {}\ndate (UTC): {y:04}-{mo:02}-{d:02}",
        workdir.display(),
        std::env::consts::OS
    );
    if !config.source_dirs.is_empty() {
        env.push_str("\nsource folders (where this project's code lives; read and change them as the task needs):");
        for d in &config.source_dirs {
            env.push_str(&format!("\n  {}", d.display()));
        }
    }
    let memory = config.memory_folder();
    if let Some(dir) = &memory {
        env.push_str(&format!(
            "\nmemory folder: {} (notes kept here last across sessions; its {} is read at the start of each \
             session)",
            dir.display(),
            crate::memory::INDEX
        ));
    }
    if let Some(line) = sandbox_line(config, registry) {
        env.push_str(&format!("\nsandbox: {line}"));
    }
    for e in registry.environments() {
        if let Some(text) = e.describe() {
            env.push_str(&format!("\n{text}"));
        }
    }
    let mut parts = vec![format!("<environment>\n{env}\n</environment>")];
    let mut files: Vec<(PathBuf, &str)> = vec![];
    let mine = crate::config::home().join("AGENTS.md");
    if mine.is_file() {
        files.push((mine, "user_instructions"));
    }
    if config.load_project_files {
        let cwd = workdir.canonicalize().unwrap_or_else(|_| workdir.to_path_buf());
        let mut bases = vec![];
        if let Some(root) = crate::skills::git_root(&cwd) {
            bases.push(root);
        }
        if !bases.contains(&cwd) {
            bases.push(cwd);
        }
        for d in &config.source_dirs {
            let d = d.canonicalize().unwrap_or_else(|_| d.clone());
            let root = crate::skills::git_root(&d).unwrap_or(d);
            if !bases.contains(&root) {
                bases.push(root);
            }
        }
        for b in bases {
            let f = b.join("AGENTS.md");
            if f.is_file() {
                files.push((f, "project_instructions"));
            }
        }
    }
    for (_, f) in registry.instructions() {
        files.push((f.clone(), "workbench_instructions"));
    }
    if let Some(index) = memory.as_deref().and_then(crate::memory::index_path) {
        files.push((index, "memory"));
    }
    for (f, tag) in files {
        if let Ok(mut text) = std::fs::read_to_string(&f) {
            let max = if tag == "memory" { crate::memory::INDEX_MAX_CHARS } else { 40_000 };
            if text.chars().count() > max {
                text = text.chars().take(max).collect::<String>() + &format!("\n…[truncated; full file: {}]", f.display());
            }
            parts.push(format!("<{tag} path=\"{}\">\n{}\n</{tag}>", f.display(), text.trim()));
        }
    }
    // With skill search, only the count goes in; the model finds and loads a skill when its task needs one.
    let searchable = ["find_skills", "load_skill"].iter().all(|n| registry.tools().iter().any(|t| t.spec().name == *n));
    let skills = registry.skills(workdir);
    let block = if searchable { crate::skills::skills_note(&skills) } else { crate::skills::skills_block(&skills) };
    if let Some(block) = block {
        parts.push(block);
    }
    format!("<context>\n{}\n</context>\n\n", parts.join("\n"))
}

/// Parse transcript.json: `{"items": [...]}` or a bare list.
pub fn parse_transcript(raw: &[u8]) -> Result<Vec<Item>, String> {
    let v: Value = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
    let list = match v {
        Value::Object(mut o) => o.remove("items").ok_or("expected {\"items\": [ {...}, ... ]}")?,
        l @ Value::Array(_) => l,
        _ => return Err("expected {\"items\": [ {...}, ... ]}".into()),
    };
    serde_json::from_value(list).map_err(|e| e.to_string())
}

/// [`Agent::family_meter`] for a session read from disk (`dir` is its folder): its own meter, with its threads'
/// spending added; for a thread, the session that started it and all of its threads.
pub fn family_meter(dir: &Path, meta: &Meta) -> Meter {
    let mut m = meta.meter.clone();
    let (parent_dir, skip) = match &meta.thread_of {
        Some(p) => match dir.parent() {
            Some(root) => (root.join(p), Some(meta.session_id.as_str())),
            None => return m,
        },
        None => (dir.to_path_buf(), None),
    };
    if skip.is_some() {
        if let Ok(parent) = Session::open(&parent_dir).and_then(|s| s.load_meta()) {
            m.add_child(crate::meter::kind::THREADS, &parent.meter);
        }
    }
    for other in crate::thread::thread_meters(&parent_dir, skip) {
        m.add_child(crate::meter::kind::THREADS, &other);
    }
    m
}
