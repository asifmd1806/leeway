//! The loop: send the transcript, run the tools the model calls, append the results and the meter, repeat until the
//! model replies without a tool call. The model decides everything else, including what stays in its context.
//!
//! This file holds [`Agent`], starting it, its transcript and the turn loop. The rest is in `agent/`: running a tool
//! call (`tool_calls.rs`), whether it may run (`permissions.rs`), the hooks (`hook_runs.rs`), keeping the transcript
//! inside the context (`compacting.rs`), undo and rewind (`rewind.rs`), spend (`spending.rs`) and voice mode
//! (`voice.rs`).

use crate::config::Config;
use crate::eval::{Evaluation, RunOutcome};
use crate::hooks::{
    Hook, HookInfo, HookResponse, HookStats, Permission, SessionEvent, ToolEvent, ToolOutcome, TurnEvent,
};
use crate::item::{self, Item, Part};
use crate::meter::{self, Meter, Pricing};
use crate::plugin::Registry;
use crate::provider::{Delta, Provider, ProviderError, Request, Response, StreamSink};
use crate::session::{Meta, Session};
use crate::tool::{invalid_arguments, ToolContext, ToolSpec};
use crate::util::now;
use leeway_prompts::{context, render};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod compacting;
mod hook_runs;
mod permissions;
mod rewind;
mod spending;
mod task_lifecycle;
mod tool_calls;
mod voice;

/// Result text for a tool call whose process stopped before it returned.
pub const NO_RESULT: &str = "[harness] this tool call has no result: the agent process stopped before it returned";
const INTERRUPTED: &str = "[interrupted by the user before this finished]";
/// How the note that reports a compaction starts, so a display can tell it apart from other notes.
pub const COMPACTED_NOTE: &str = "[harness] the earlier conversation was compacted";
/// What the model is told when a turn that stopped in the middle goes on (see [`Agent::carry_on`]).
pub fn carry_on_note() -> String {
    render("session/carry-on.md.jinja", ())
}

/// Goes before messages the person sent while a turn ran (see [`Agent::steer_handle`]): they are waiting, so the
/// model answers them first, briefly, and then goes on with its work.
pub fn steered_note() -> String {
    render("session/steered.md.jinja", ())
}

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
    /// The program running the turn handed it over before its next model call (see [`Agent::hand_over_handle`]);
    /// the program that takes over carries it on ([`Agent::carry_on`]).
    HandedOver,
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
            RunStatus::HandedOver => "handed_over",
        }
    }

    pub fn ok(&self) -> bool {
        matches!(self, RunStatus::Done | RunStatus::Replied)
    }
}

/// What the loop is doing, for a display.
#[derive(Clone, Debug)]
pub enum Event {
    ModelCall {
        turn: u64,
    },
    /// A piece of the reply while it streams. `reasoning` marks thinking text. The whole reply follows as
    /// [`Event::Assistant`]; a [`Event::Retry`] means the pieces so far are void.
    Delta {
        text: String,
        reasoning: bool,
    },
    Assistant {
        text: String,
    },
    ToolStart {
        call_id: String,
        name: String,
        args: Value,
        output_path: PathBuf,
    },
    ToolEnd {
        call_id: String,
        name: String,
        ok: bool,
        output: String,
        outcome: item::ToolStatus,
        duration_s: Option<f64>,
    },
    Note {
        text: String,
    },
    Retry {
        reason: String,
        wait_s: f64,
        attempt: u32,
    },
    TranscriptEdit {
        when: String,
        before: usize,
        after: usize,
    },
    /// The session spent more: where it stands against the spend limits now. Only sent by an agent with a spend
    /// book ([`Agent::set_spend_book`]).
    Spend {
        report: crate::spend::SpendReport,
    },
    /// Reports from the session's threads entered the transcript, as one message (see [`crate::thread`]).
    Report {
        text: String,
    },
    /// The session's plan changed (see [`crate::plan`]); None: it has none now.
    Plan {
        plan: Option<crate::plan::Plan>,
    },
    /// Files became artifacts of the session, saved by the model or picked up after its tool calls (see
    /// [`crate::artifact`]).
    Artifacts {
        added: Vec<crate::artifact::Entry>,
    },
    /// Hooks ran for `event`: each command's run, and what the person should see (messages
    /// from hooks, hooks that failed, why a hook stopped the turn or dropped a message).
    Hook {
        event: String,
        runs: Vec<crate::hooks::HandlerRun>,
        messages: Vec<String>,
    },
    /// A hook with a `statusMessage` is running: show `text` in place of the usual activity line until a `None`.
    HookStatus {
        text: Option<String>,
    },
    /// The session moved into a git worktree of its own (see [`crate::worktree`]) and works in `workdir` from now on.
    Worktree {
        workdir: PathBuf,
        branch: String,
        /// Its other folders: its source folders, then the repository's own checkout.
        folders: Vec<PathBuf>,
    },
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
    /// Editable prompt.md loaded at session start; treated as data on every render.
    prompt_source: String,
    notes: Vec<String>,
    // IDs of inbox records staged in the transcript, retained until its durable receipt is acknowledged.
    inbox_receipts: Vec<String>,
    saved: Vec<u8>,
    saved_len: usize,
    edited_pending: bool,
    cancel: Arc<AtomicBool>,
    /// Set to end the turn before its next model call, to hand it to another program (see [`RunStatus::HandedOver`]).
    hand_over: Arc<AtomicBool>,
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
    task_turn: task_lifecycle::TaskTurnHandle,
    task_run_id: Option<String>,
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
        // Never run a detached Space plugin's SessionEnd hook from a retained
        // worker. The shared claim also protects an allowed hook through completion.
        let _claim = if let Some(id) = self.config.space.as_deref() {
            let Ok(claim) = crate::space::claim(id, false) else { return };
            let Ok(store) = crate::space::Spaces::load(&crate::space::default_path()) else { return };
            if !store.get(id).is_some_and(|s| s.resource_version == self.config.space_resource_version) {
                return;
            }
            Some(claim)
        } else { None };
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
        // A Space exists only under its explicit identity. Never use a Project/bot or
        // unowned configuration for a Space conversation (including forks and tasks).
        let owner = config.workspace_owner()?;
        let persisted = meta.workspace_owner()?;
        if matches!(owner, crate::config::WorkspaceOwner::Space(_))
            || matches!(persisted, crate::config::WorkspaceOwner::Space(_))
        {
            anyhow::ensure!(owner == persisted && config.bot.is_none(), "Space session ownership mismatch");
        }
        let workdir = config.workdir.clone().unwrap_or_else(|| meta.cwd.clone());
        let pricing = model_details(&mut config);
        install_subagent(&mut registry, &config, &workdir);
        crate::thread::install(&mut registry, &config, &meta);
        let task_turn = Arc::new(Mutex::new(task_lifecycle::TaskTurn::default()));
        if meta.thread_of.is_some() {
            registry.try_add_tools(vec![Arc::new(task_lifecycle::TaskOutcomeTool(task_turn.clone()))])?;
        }
        crate::plan::install(&mut registry, &config);
        crate::artifact::install(&mut registry, &config, &session.dir);
        let policy = crate::system_prompt::worktree_policy(&config, Some(&meta), false);
        if policy.offers_tool() && crate::review::in_git_repo(&workdir) {
            registry.add_tool(Arc::new(crate::worktree::CreateWorktree));
        }
        let raw_prompt = match std::fs::read_to_string(session.prompt_path()) {
            Ok(p) => p,
            Err(_) => {
                std::fs::write(session.prompt_path(), crate::default_prompt())?;
                crate::default_prompt()
            }
        };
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
            prompt: String::new(),
            prompt_source: raw_prompt,
            notes: Vec::new(),
            inbox_receipts: Vec::new(),
            saved: Vec::new(),
            saved_len: 0,
            edited_pending: false,
            cancel: Arc::new(AtomicBool::new(false)),
            hand_over: Arc::new(AtomicBool::new(false)),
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
            task_turn,
            task_run_id: None,
        };
        agent.refresh_system_prompt();
        agent.load_transcript()?;
        if !agent.items.is_empty() {
            let added = item::pair_calls(&mut agent.items, NO_RESULT);
            if added > 0 {
                agent.notes.push(render("session/tool-calls-repaired.md.jinja", context! { added }));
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

    /// Set to end the running turn before its next model call, with what it has done saved, so that another program
    /// can carry it on ([`Agent::carry_on`]): the tools running finish first.
    pub fn hand_over_handle(&self) -> Arc<AtomicBool> {
        self.hand_over.clone()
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

    /// Rebind an idle Space worker to a fresh explicitly selected registry without
    /// dropping the conversation, observer, permissions, cancel/steer handles or transcript.
    /// The caller owns the shared Space claim for this operation and subsequent execution.
    pub fn rebind_space_resources(&mut self, mut config: Config, mut registry: Registry) -> anyhow::Result<()> {
        anyhow::ensure!(config.space.is_some() && config.workspace_owner()? == self.meta.workspace_owner()?,
            "Space session ownership mismatch");
        config.workdir = Some(self.workdir.clone());
        let provider = registry.provider(&config)?;
        install_subagent(&mut registry, &config, &self.workdir);
        crate::thread::install(&mut registry, &config, &self.meta);
        if self.meta.thread_of.is_some() {
            registry.try_add_tools(vec![Arc::new(task_lifecycle::TaskOutcomeTool(self.task_turn.clone()))])?;
        }
        crate::plan::install(&mut registry, &config);
        crate::artifact::install(&mut registry, &config, &self.session.dir);
        if crate::system_prompt::worktree_policy(&config, Some(&self.meta), self.subagent.is_some()).offers_tool()
            && crate::review::in_git_repo(&self.workdir)
        {
            registry.add_tool(Arc::new(crate::worktree::CreateWorktree));
        }
        self.pricing = model_details(&mut config);
        self.config = config;
        self.registry = registry;
        self.provider = provider;
        // Start newly selected hooks on the next turn; do not carry environment or
        // run a removed hook. Historical transcript/results remain unchanged.
        self.hooks_live = false;
        self.hooks_started = false;
        self.hook_env.clear();
        self.hook_stop = None;
        self.stop_continuations = 0;
        self.refresh_system_prompt();
        Ok(())
    }

    /// Switch to another provider, model or other setting mid-session, from the app's model picker. The new
    /// settings are saved as the session's own, so a resumed session keeps them.
    pub fn reconfigure(&mut self, config: Config, provider: Box<dyn Provider>) -> anyhow::Result<()> {
        self.reconfigure_from(config, provider, "picker")
    }

    /// [`Agent::reconfigure`], for a switch asked for from `source` (`picker`, `command` or `sdk`, as hooks are
    /// told). When the model changes, `PreModelSwitch` hooks may refuse it (an error, and nothing changes) and
    /// `PostModelSwitch` hooks may add context for the next request.
    pub fn reconfigure_from(
        &mut self,
        mut config: Config,
        provider: Box<dyn Provider>,
        source: &str,
    ) -> anyhow::Result<()> {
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
                Some(Permission::Ask) => {
                    Some(r.permission_reason.clone().unwrap_or_else(|| "a hook asks to confirm the switch".into()))
                }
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
                self.notes.push(hook_context("PostModelSwitch", c));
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

    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    /// Render the entire system prompt from the session's current context. A first tool-created
    /// worktree replaces the original instructions, rather than appending another copy.
    fn refresh_system_prompt(&mut self) {
        let git_repository = crate::review::in_git_repo(&self.workdir);
        let mut tool_available = git_repository
            && self.registry.tools().iter().any(|t| t.spec().name == crate::worktree::CREATE_TOOL && t.offered());
        let policy = crate::system_prompt::worktree_policy(&self.config, Some(&self.meta), self.subagent.is_some());
        if policy.offers_tool() && git_repository && !tool_available {
            self.registry.add_tool(Arc::new(crate::worktree::CreateWorktree));
            tool_available = true;
        }
        let tools: Vec<String> = self.registry.tools().iter().filter(|t| t.offered()).map(|t| t.spec().name).collect();
        // The role is resolved only from the owning Space's live record and the
        // persisted session identity. Ordinary conversations and child/fork sessions
        // cannot inherit it through a copied config or prompt.
        let spaces = if self.meta.is_space_primary()
            && self.config.bot.is_none()
            && self.config.space.as_deref() == self.meta.space.as_deref()
        {
            crate::space::Spaces::load(&crate::space::default_path()).ok()
        } else {
            None
        };
        let coordinator = spaces
            .as_ref()
            .and_then(|all| self.meta.space.as_deref().and_then(|id| all.get(id)))
            .filter(|p| p.primary_session_id().as_deref() == Some(self.meta.session_id.as_str()))
            .map(crate::system_prompt::CoordinatorContext::new);
        self.prompt = crate::system_prompt::request(
            &self.prompt_source,
            &self.session.transcript_path(),
            &tools,
            self.config.bot.as_ref().map(|b| crate::system_prompt::BotContext::new(b, self.meta.thread_of.is_some())),
            coordinator,
            crate::system_prompt::WorktreeContext::new(
                git_repository,
                tool_available,
                policy,
                self.config.worktree.as_ref(),
                &self.meta.session_id,
                self.subagent.as_ref().map(|s| s.parent_session.as_str()),
            ),
        );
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
                self.inbox_receipts = inbox_receipts(&raw);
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
        let mut transcript = json!({"items": self.items});
        if !self.inbox_receipts.is_empty() {
            transcript["inbox_receipts"] = json!(self.inbox_receipts);
        }
        let raw = serde_json::to_vec_pretty(&transcript)?;
        crate::thread::durable_write(&self.session.transcript_path(), &raw)?;
        self.saved = raw;
        self.saved_len = self.items.len();
        if good && !self.edited_pending {
            crate::thread::durable_write(&self.session.last_good_path(), &self.saved)?;
            // Last-good must retain the same receipt, or a model rejection could restore an earlier transcript.
            crate::thread::ack_inbox(&self.session.dir, &self.inbox_receipts)?;
            // A cross-host sender may retry even after local acknowledgment (e.g. its reply was lost).
            // Keep those IDs in later transcript saves; local inbox IDs need no long-lived tombstone.
            self.inbox_receipts.retain(|id| id.starts_with("bot-mail:"));
        }
        Ok(())
    }

    /// Move into the worktree a tool made for this session (see [`crate::worktree::ask_move`]): its working folder,
    /// its source folders in the repository and the config it is resumed with are there from now on.
    fn take_move(&mut self) {
        let Some(m) = crate::worktree::take_move(&self.session.dir) else { return };
        let w = m.worktree;
        // An independent child can start in an inherited worktree. Map its old checkout back to the
        // original project before mapping sources into the new checkout; the parent retains its files.
        let original = |p: &Path| {
            if let Some(first) = &self.config.worktree {
                let real = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
                let checkout = first.checkout.canonicalize().unwrap_or_else(|_| first.checkout.clone());
                if let Ok(rel) = real.strip_prefix(checkout) {
                    return first.repo.join(rel);
                }
            }
            p.to_path_buf()
        };
        self.meta.worktree_of = Some(original(&self.workdir.canonicalize().unwrap_or_else(|_| self.workdir.clone())));
        self.config.source_dirs = self.config.source_dirs.iter().map(|d| w.map(&original(d))).collect();
        self.config.workdir = Some(m.workdir.clone());
        self.config.worktree = Some(w.clone());
        self.workdir = m.workdir.clone();
        self.meta.cwd = m.workdir.clone();
        if let Ok(text) = serde_json::to_string_pretty(&self.config) {
            let _ = std::fs::write(self.session.config_path(), text);
        }
        install_subagent(&mut self.registry, &self.config, &self.workdir);
        self.refresh_system_prompt();
        self.save_meta();
        self.session.journal("worktree", json!({"workdir": m.workdir, "branch": w.branch}));
        let mut folders = self.config.source_dirs.clone();
        if !folders.contains(&w.repo) {
            folders.push(w.repo.clone());
        }
        self.observe(Event::Worktree { workdir: m.workdir, branch: w.branch, folders });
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
        self.task_transcript_changed();
        let tail: Vec<Item> = self.items[self.saved_len.min(self.items.len())..].to_vec();
        match parse_transcript(&raw) {
            Err(e) => {
                self.notes.push(render("session/transcript-unreadable.md.jinja", context! { error => e }));
                self.saved = raw;
            }
            Ok(mut edited) => {
                item::preserve_tool_observations(&self.items[..self.saved_len.min(self.items.len())], &mut edited);
                let before = self.saved_len;
                let after = edited.len();
                self.items = edited;
                self.saved_len = self.items.len();
                let appended = tail.len();
                self.items.extend(tail);
                self.saved = raw;
                self.edited_pending = true;
                self.meta.transcript_edits += 1;
                self.plan_unseen = true;
                self.notes.push(render("session/transcript-loaded.md.jinja", context! { before, after, appended }));
                self.session
                    .journal("transcript_edit", json!({"when": when, "items_before": before, "items_after": after}));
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
        let name = if now == SANDBOX_OFF { "session/sandbox-off.md.jinja" } else { "session/sandbox-on.md.jinja" };
        let text = render(name, context! { changed => SANDBOX_CHANGED, now => &now });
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
        let pre_running = if self.task_eligible() {
            let running = self.session.mark_running();
            self.start_task_outcome(false, running.is_some())?;
            running
        } else {
            None
        };
        if self.items.is_empty() {
            self.start_hooks();
        }
        let context = match task.trim().is_empty() {
            true => vec![],
            false => match self.prompt_hooks(task) {
                Ok(c) => c,
                Err(why) => return self.refused_task_instruction(why),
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
        let _running = pre_running.or_else(|| self.session.mark_running());
        let (status, summary) = self.run_turn(false)?;
        self.log_hook_stats(task);
        let evals = self.evaluate(task, status, &summary);
        self.finish(status, &summary, &evals)?;
        self.finish_task_outcome(status, &summary);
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
        let pre_running = if self.task_eligible() {
            let running = self.session.mark_running();
            anyhow::ensure!(running.is_some(), "task running lock unavailable");
            running
        } else {
            None
        };
        if !self.items.is_empty() {
            self.load_transcript_if_edited("between turns");
        }
        if self.task_eligible() {
            self.start_task_outcome(false, pre_running.is_some())?;
        }
        if self.items.is_empty() {
            self.start_hooks();
        }
        // A new task's hooks can stop it before it does any work.
        let task_context = match self.task_created_hooks(text) {
            Ok(c) => c,
            Err(why) => return self.task_refused(text, &why),
        };
        // A hook can drop the message before the model or the transcript sees it.
        let mut context = match self.prompt_hooks(typed) {
            Ok(c) => c,
            Err(why) => return self.refused_task_instruction(why),
        };
        context.extend(task_context);
        if expanded.is_some() {
            match self.expansion_hooks(typed) {
                Ok(c) => context.extend(c),
                Err(why) => return self.refused_task_instruction(why),
            }
        }
        self.checkpoint(text);
        let first_submission = self.items.is_empty();
        if first_submission {
            self.begin(text, images)?;
        } else {
            // A thread tells the session that started it when the person writes to it.
            if self.meta.thread_of.is_some() && !crate::thread::from_a_session(text) {
                crate::thread::note_person_message(&self.session, &self.meta, text);
            }
            let reports = self.take_thread_news()?;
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
        self.interactive_turn(text, false, pre_running)
    }

    // In voice mode a speech-to-speech model hears the person and answers out loud itself, over its own live
    // connection. The session keeps the record: what was heard, what was said, and the tools it ran, as in any chat.

    /// Start a bot's chat before the person writes: [`crate::bot::intro`] is its first message, and the bot greets
    /// them. None when the chat has already started.
    pub fn introduce(&mut self) -> anyhow::Result<Option<(RunStatus, String)>> {
        if !self.items.is_empty() || self.config.bot.is_none() {
            return Ok(None);
        }
        self.cancel.store(false, Ordering::SeqCst);
        self.hook_stats = HookStats::default();
        self.begin(&crate::bot::intro(), vec![])?;
        self.interactive_turn(&crate::bot::intro(), false, None).map(Some)
    }

    /// Carry on a turn that stopped in the middle because the program running it ended (the computer restarted, or
    /// Leeway was ended) or handed it over ([`RunStatus::HandedOver`]): when the model still owes a reply, the
    /// conversation ending with the person's message or with tool results, it goes on from there, told why. A tool call the stop cut off already has an error result (see
    /// [`Agent::open`]). None when the last turn had ended.
    pub fn carry_on(&mut self) -> anyhow::Result<Option<(RunStatus, String)>> {
        self.load_transcript_if_edited("between turns");
        let last = self.items.iter().rev().find(|i| !matches!(i, Item::Note { .. } | Item::Reasoning { .. }));
        if !matches!(last, Some(Item::User { .. } | Item::ToolResult { .. })) {
            return Ok(None);
        }
        self.cancel.store(false, Ordering::SeqCst);
        self.hook_stats = HookStats::default();
        // A session that stopped in its first turn hasn't saved the title its first message gives it.
        if self.meta.title.is_none() {
            if let Ok(task) = std::fs::read_to_string(self.session.task_path()) {
                self.meta.title = Some(crate::title::fallback(&task));
                self.save_meta();
            }
        }
        self.notes.push(carry_on_note());
        self.session.journal("carry_on", json!({}));
        self.interactive_turn("carry on", true, None).map(Some)
    }

    /// Run a turn for the reports the session's threads sent (see [`crate::thread`]): they become its next message.
    /// None when no report is waiting (a turn already took them in).
    pub fn wake(&mut self) -> anyhow::Result<Option<(RunStatus, String)>> {
        self.wake_with(|| {})
    }

    /// Like [`Self::wake`], but let the caller mark the session busy only after the inbox check finds work.
    /// A probe of an empty inbox (including waiting for its lock) is not a running turn.
    pub fn wake_with(&mut self, before_work: impl FnOnce()) -> anyhow::Result<Option<(RunStatus, String)>> {
        if self.items.is_empty() || self.meta.thread_of.is_some() || !crate::thread::has_reports(&self.session.dir) {
            return Ok(None);
        }
        before_work();
        self.cancel.store(false, Ordering::SeqCst);
        self.hook_stats = HookStats::default();
        self.load_transcript_if_edited("between turns");
        let reports = self.take_thread_news()?;
        if reports.is_none() && !self.inbox_receipts.iter().any(|id| !id.starts_with("bot-mail:")) {
            // A replay of a cross-host receipt must be acknowledged without starting another model turn.
            // If the first turn crashed after saving the transcript, its report remains visible for resumption.
            self.flush_notes();
            self.save_transcript(true)?;
            return Ok(None);
        }
        self.plan_unseen = false;
        self.plan_note("");
        self.flush_notes();
        let first = if let Some(reports) = reports {
            let first = reports.lines().next().unwrap_or("").to_string();
            self.add_reports(reports);
            first
        } else {
            // A previous process saved these reports but crashed before acknowledging the inbox.
            // Continue the pending report turn without inserting its message a second time.
            "Continue from the thread reports already in the transcript.".to_string()
        };
        self.save_transcript(true)?;
        self.interactive_turn(&first, false, None).map(Some)
    }

    /// Run the turn after a message (the person's, or reports) was added, and record how it ended.
    fn interactive_turn(
        &mut self,
        text: &str,
        continue_attempt: bool,
        pre_running: Option<crate::session::Running>,
    ) -> anyhow::Result<(RunStatus, String)> {
        self.meta.status = "running".into();
        let already_started = pre_running.is_some();
        let _running = pre_running.or_else(|| self.session.mark_running());
        if !already_started {
            self.start_task_outcome(continue_attempt, _running.is_some())?;
        }
        let (status, summary) = self.run_turn(true)?;
        if status == RunStatus::HandedOver {
            // Still running, in the program that carries it on.
            self.save_meta();
            return Ok((status, summary));
        }
        self.meta.status = if status.ok() { "idle".into() } else { status.as_str().into() };
        if status == RunStatus::Replied && !self.task_eligible() {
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
                RunStatus::Interrupted => {
                    (crate::thread::State::Stopped, "The person stopped this thread.".to_string())
                }
                RunStatus::StoppedMaxTurns | RunStatus::StoppedMaxCost => {
                    (crate::thread::State::Stopped, summary.clone())
                }
                _ => (crate::thread::State::Failed, summary.clone()),
            };
            crate::thread::report(&self.session, &mut self.meta, state, &reply)
        } else {
            None
        };
        self.save_meta();
        self.finish_task_outcome(status, &summary);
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
    fn take_thread_news(&mut self) -> anyhow::Result<Option<String>> {
        let dir = self.session.dir.clone();
        let mut reports = vec![];
        for entry in crate::thread::peek_inbox(&dir)? {
            if self.inbox_receipts.contains(&entry.id) {
                continue;
            }
            let d = entry.delivery;
            if self.meta.thread_of.is_some() && d.kind != "media" {
                continue;
            }
            if d.kind == "media" {
                self.notes.push(format!("[harness] {}", d.text));
            } else if d.wakes() {
                reports.push(crate::thread::report_text(&d));
            } else if d.kind == "asked" {
                let note = context! { title => &d.title, thread => &d.thread, text => &d.text };
                self.notes.push(render("session/thread-asked.md.jinja", note));
            } else {
                let note = context! { title => &d.title, thread => &d.thread, text => &d.text };
                self.notes.push(render("session/thread-wrote.md.jinja", note));
            }
            self.inbox_receipts.push(entry.id);
        }
        if self.meta.thread_of.is_none() {
            if let Some(n) = crate::thread::status_note(&dir) {
                self.notes.push(n);
            }
        }
        Ok((!reports.is_empty()).then(|| reports.join("\n\n")))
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
            self.notes.push(render(
                "session/plan-stale.md.jinja",
                context! { calls => crate::plan::STALE_CALLS, tool => crate::plan::TOOL, plan => p.render() },
            ));
        }
    }

    /// The session's artifacts now, each as its id and hash, so a canvas that changed counts as new.
    fn artifact_ids(&self) -> std::collections::HashSet<String> {
        if !self.config.artifacts {
            return Default::default();
        }
        crate::artifact::Index::load(&self.session.dir)
            .artifacts
            .into_iter()
            .map(|a| format!("{}:{}", a.id, a.hash))
            .collect()
    }

    /// Whether a batch of tool calls could make files to pick up as artifacts: picking up is on and the batch has a
    /// call other than the plan, artifact and canvas tools.
    fn picks_up(&self, calls: &[(String, String, String)]) -> bool {
        self.config.artifacts
            && self.config.artifacts_auto
            && calls.iter().any(|(_, n, _)| {
                n != crate::plan::TOOL
                    && !crate::artifact::TOOLS.contains(&n.as_str())
                    && !crate::canvas::TOOLS.contains(&n.as_str())
            })
    }

    /// Where files that become artifacts on their own are looked for: the working folder and the session's `tmp/`.
    fn artifact_roots(&self) -> Vec<std::path::PathBuf> {
        vec![self.workdir.clone(), crate::artifact::scratch_dir(&self.session.dir)]
    }

    /// After a batch of tool calls: keep the media it made and the documents it created as artifacts (when that is
    /// on) and tell the window about new artifacts.
    fn keep_artifacts(
        &mut self,
        calls: &[(String, String, String)],
        since: std::time::SystemTime,
        before: &std::collections::HashSet<String>,
    ) {
        use crate::artifact;
        if !self.config.artifacts {
            return;
        }
        if self.picks_up(calls) {
            let opts = artifact::Add {
                title: None,
                kind: None,
                how: artifact::How::Auto,
                made_by: artifact::MadeBy {
                    session: self.meta.session_id.clone(),
                    thread_of: self.meta.thread_of.clone(),
                },
                turn: self.meta.meter.turn,
                copy_max: artifact::copy_max(&self.config),
            };
            let docs_before = self.docs_before.take().unwrap_or_default();
            let (got, docs_now) =
                artifact::capture(&self.session.dir, &self.artifact_roots(), since, &docs_before, &opts);
            self.docs_before = Some(docs_now);
            if !got.is_empty() {
                let lines: Vec<String> = got.iter().map(|e| e.line()).collect();
                self.session.journal("artifacts", json!({"auto": got.iter().map(|e| &e.id).collect::<Vec<_>>()}));
                self.notes.push(render(
                    "session/artifacts-kept.md.jinja",
                    context! { kept => artifact::KEPT_NOTE, save => artifact::SAVE, lines },
                ));
            }
        }
        let added: Vec<artifact::Entry> = artifact::Index::load(&self.session.dir)
            .artifacts
            .into_iter()
            .filter(|a| !before.contains(&format!("{}:{}", a.id, a.hash)))
            .collect();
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
                if let Ok((text, usage)) =
                    crate::suggest::suggest(provider.as_ref(), &cfg, &self.items, &self.meta.session_id)
                {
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
            if let Some(name) = self.items.iter().rev().find_map(|i| match i {
                Item::ToolCall { call_id: id, name, .. } if *id == call_id => Some(name.clone()),
                _ => None,
            }) {
                self.observe(Event::ToolEnd {
                    call_id: call_id.clone(),
                    name,
                    ok: false,
                    output: INTERRUPTED.into(),
                    outcome: item::ToolStatus::Cancelled,
                    duration_s: None,
                });
            }
            self.items.push(Item::ToolResult {
                call_id,
                output: INTERRUPTED.into(),
                outcome: Some(item::ToolStatus::Cancelled),
                duration_s: None,
            });
        }
        self.notes.push(render("session/interrupted.md.jinja", ()));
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
        let (calls, input, output, cost) = (
            m.turn,
            m.input_tokens - before.0.min(m.input_tokens),
            m.output_tokens - before.1.min(m.output_tokens),
            m.cost_usd - before.2,
        );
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
            self.take_move();
            self.refresh_system_prompt();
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
            if self.hand_over.swap(false, Ordering::SeqCst) {
                self.session.journal("handed_over", json!({}));
                self.save_transcript(true)?;
                self.save_meta();
                return Ok((RunStatus::HandedOver, "handed over".into()));
            }
            if self.cancel.load(Ordering::SeqCst) {
                return self.interrupted();
            }
            self.take_steering()?;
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
            self.session.mark_doing(&crate::session::Doing::model_response(turn));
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
                    Item::ToolCall { call_id, name, arguments } => {
                        Some((call_id.clone(), name.clone(), arguments.clone()))
                    }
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
                self.observe(Event::Retry {
                    reason: "the model sent an empty reply".into(),
                    wait_s: 0.2,
                    attempt: empty_replies,
                });
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            empty_replies = 0;
            let keep_reasoning = self.config.keep_reasoning;
            self.items
                .extend(resp.items.into_iter().filter(|i| keep_reasoning || !matches!(i, Item::Reasoning { .. })));
            self.sent_chars = self.request_chars();
            if let Some(why) = &resp.incomplete {
                self.notes.push(render("session/cut-off.md.jinja", context! { why }));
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
                    let output = format!("{name}: not run: a hook ended the turn");
                    self.observe(Event::ToolEnd {
                        call_id: call_id.clone(),
                        name: name.clone(),
                        ok: false,
                        output: output.clone(),
                        outcome: item::ToolStatus::NotRun,
                        duration_s: None,
                    });
                    self.items.push(Item::ToolResult {
                        call_id: call_id.clone(),
                        output,
                        outcome: Some(item::ToolStatus::NotRun),
                        duration_s: None,
                    });
                    continue;
                }
                let (output, outcome, duration_s) = self.run_tool(k + 1, call_id, name, arguments);
                self.items.push(Item::ToolResult {
                    call_id: call_id.clone(),
                    output,
                    outcome: Some(outcome),
                    duration_s,
                });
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
            // The outcome declaration is only bookkeeping. It must not reset a review/stop hook's
            // continuation budget, or repeated declarations could defeat the bounded veto loop.
            if calls.iter().any(|(_, name, _)| name != task_lifecycle::TOOL) {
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
            // A task waits for the person's review once it stops; its hooks can keep it working, as Stop's can.
            let review =
                if self.task_review_required() { self.task_review_hooks(&reply) } else { HookResponse::default() };
            let stop = if review.block.is_some() || !review.additional_context.is_empty() {
                "TaskReadyForReview"
            } else {
                stop
            };
            said.merge(review);
            let says: Vec<String> = said.additional_context.iter().map(|c| format!("{stop} hook says: {c}")).collect();
            let keep_going = said.stop_turn.is_none() && (said.block.is_some() || !said.additional_context.is_empty());
            if keep_going && self.stop_continuations < STOP_CONTINUATIONS_MAX {
                self.stop_continuations += 1;
                self.invalidate_task_outcome();
                self.notes.push(render(
                    "session/hook-continue.md.jinja",
                    context! { event => stop, feedback => &said.block, contexts => &said.additional_context },
                ));
                self.hooks_said(stop, &said, says.first().cloned());
                self.session.journal("stop_hook_continue", json!({"count": self.stop_continuations}));
                continue;
            }
            let capped = keep_going.then(|| {
                format!("{stop} hooks kept the agent going {STOP_CONTINUATIONS_MAX} times in a row, so it stopped.")
            });
            self.hooks_said(stop, &said, capped);
            if keep_going || said.stop_turn.is_some() {
                self.invalidate_task_outcome();
            }
            // `"continue": false` on Stop only ends the turn, which is happening anyway.
            self.hook_stop = None;
            return Ok((if interactive { RunStatus::Replied } else { RunStatus::Done }, reply));
        }
    }

    /// Add messages sent while the turn ran (see [`Agent::steer_handle`]). While a tool call is open (one waiting
    /// for the person's yes) they wait, kept with the session (see [`Session::sent`]).
    fn take_steering(&mut self) -> anyhow::Result<()> {
        let open = !item::open_calls(&self.items).is_empty();
        // Reports from threads, and notes about finished media jobs, that arrived while the turn runs are taken in
        // before the next model call too.
        let reports = self.meta.thread_of.is_none() && crate::thread::has_reports(&self.session.dir);
        if !open && (reports || crate::thread::has_media(&self.session.dir)) {
            let reports = self.take_thread_news()?;
            self.flush_notes();
            if let Some(r) = reports {
                self.add_reports(r);
            }
            // Commit the receipt before the model sees it. Do not ack a pending edited transcript.
            self.save_transcript(true)?;
        }
        if open {
            return Ok(());
        }
        let queued: Vec<String> = self.steer.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect();
        if queued.is_empty() {
            return Ok(());
        }
        self.invalidate_task_outcome();
        self.notes.push(steered_note());
        self.flush_notes();
        for text in queued {
            self.session.journal("steer", json!({"text": text}));
            self.items.push(Item::user_text(text));
        }
        // In the transcript before they leave the list of messages on their way, so no reader misses them.
        let _ = self.save_transcript(false);
        let q = self.steer.lock().unwrap_or_else(|e| e.into_inner());
        self.session.save_sent(&q);
        Ok(())
    }

    /// Try to repair the transcript after a failed call. Returns whether to call again.
    fn recover(&mut self, e: &ProviderError) -> anyhow::Result<bool> {
        let status = e.status().unwrap_or(0);
        let body = e.body().to_lowercase();
        if self.edited_pending && matches!(status, 400 | 422) && self.session.last_good_path().is_file() {
            let raw = std::fs::read(self.session.last_good_path())?;
            self.items = parse_transcript(&raw).map_err(|err| anyhow::anyhow!("last good transcript: {err}"))?;
            self.inbox_receipts = inbox_receipts(&raw);
            let short: String = e.body().chars().take(1500).collect();
            self.notes.push(render("session/transcript-rejected.md.jinja", context! { status, error => &short }));
            self.session.journal("transcript_revert", json!({"error": short}));
            self.edited_pending = false;
            self.save_transcript(false)?;
            return Ok(true);
        }
        let unpaired = [
            "tool_use` ids were found without `tool_result",
            "no tool output found for function call",
            "must be followed by tool messages",
            "tool_call_id",
        ];
        if status == 400
            && unpaired.iter().any(|p| body.contains(p))
            && item::pair_calls(&mut self.items, NO_RESULT) > 0
        {
            self.save_transcript(false)?;
            return Ok(true);
        }
        if matches!(status, 400 | 422)
            && (body.contains("image") || body.contains("vision"))
            && item::strip_images(&mut self.items) > 0
        {
            let short: String = e.body().chars().take(1000).collect();
            self.notes.push(render("session/image-rejected.md.jinja", context! { status, error => short }));
            self.save_transcript(false)?;
            return Ok(true);
        }
        if status == 400
            && ["reasoning", "encrypted", "thinking", "signature"].iter().any(|w| body.contains(w))
            && item::strip_reasoning(&mut self.items) > 0
        {
            self.notes.push(render("session/reasoning-rejected.md.jinja", ()));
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
                    crate::models_file::record_speed(
                        &self.config.provider,
                        &self.config.model,
                        r.usage.output_tokens,
                        dur,
                    );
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
                                let pb = if Path::new(path).is_absolute() {
                                    PathBuf::from(path)
                                } else {
                                    self.workdir.join(path)
                                };
                                match crate::util::load_image(&pb, max) {
                                    Ok((mime, data)) => {
                                        Part::Image { path: Some(path.clone()), data: Some(data), mime: Some(mime) }
                                    }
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
        ProviderError::Network(m) if m.to_lowercase().contains("timed out") || m.to_lowercase().contains("timeout") => {
            "timeout"
        }
        ProviderError::Network(_) => "network",
        ProviderError::Http { status: 429, .. } => "rate_limited",
        ProviderError::Http { status: 529 | 503, .. } => "overloaded",
        ProviderError::Http { status: 401 | 403, .. } => "auth",
        ProviderError::Http { status: 408 | 504, .. } => "timeout",
        ProviderError::Http { body, .. }
            if body.to_lowercase().contains("context") && body.to_lowercase().contains("length") =>
        {
            "context_overflow"
        }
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
        ProviderError::Http { .. }
            if body.contains("model") && (body.contains("not found") || body.contains("does not exist")) =>
        {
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
    let memory = config.memory_folder();
    let env = render(
        "session/environment.md.jinja",
        context! {
            workdir => workdir.display().to_string(),
            platform => std::env::consts::OS,
            date => format!("{y:04}-{mo:02}-{d:02}"),
            source_dirs => config.source_dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>(),
            worktree => config.worktree.as_ref().map(|w| w.note()),
            memory => memory.as_ref().map(|dir| dir.display().to_string()),
            index => crate::memory::INDEX,
            sandbox => sandbox_line(config, registry),
            environments => registry.environments().iter().filter_map(|e| e.describe()).collect::<Vec<_>>(),
        },
    );
    let mut parts = vec![env];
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
                text =
                    text.chars().take(max).collect::<String>() + &format!("\n…[truncated; full file: {}]", f.display());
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

/// The note that brings what a hook gave as additional context to the model.
fn hook_context(event: &str, context: &str) -> String {
    render("session/hook-context.md.jinja", context! { event, context })
}

fn inbox_receipts(raw: &[u8]) -> Vec<String> {
    serde_json::from_slice::<Value>(raw)
        .ok()
        .and_then(|v| serde_json::from_value(v["inbox_receipts"].clone()).ok())
        .unwrap_or_default()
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
