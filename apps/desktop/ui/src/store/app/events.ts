// Events from the backend: each changes the open chat's transcript or the window's state.

import { invoke } from "../../lib/transport";
import { moveQueue } from "../queue";
import { toast } from "../toast";
import { onTerminalEvent } from "../terminal";
import { onHostsEvent } from "../hosts";
import { onSchedulesEvent } from "../schedules";
import { threadsChanged } from "../threads";
import { meterText } from "../../lib/format";
import { activityLine, toolActivity } from "../../lib/activity";
import type { Artifact, BackendEvent, Opened } from "../../lib/types";
import { showOpened, showModel, mainQueueKey, showPermission, showSuggestion } from "./chat";
import { call } from "./helpers";
import { refreshActivity } from "./layout";
import { refreshProjects } from "./projects";
import { seenIfViewing, refreshSessions } from "./sessions";
import { mcpHealth, refreshInfo } from "./settings";
import { refreshSessionModels } from "./sessionModels";
import { type TextItem, type ToolItem, useApp } from "./state";
import {
  addItem,
  patchItem,
  addMessage,
  addTool,
  finishTool,
  finishOutstandingTool,
  latestTools,
  restoreResponseScope,
  renderHistory,
  reportItem,
  stream,
  cancelFlush,
  streamDelta,
  endStream,
  streamThought,
  endThought,
  busyListeners,
  setBusy,
} from "./transcript";

const set = useApp.setState;
const get = useApp.getState;

// Events that change what threads and questions wait (the header's threads list, the waiting-on-you counts).
const THREAD_NEWS = new Set(["approval", "approval_done", "turn_end", "report", "idle", "session", "plan"]);

// ---- events from the session thread --------------------------------------------------------------------------------

export function onEvent(ev: BackendEvent) {
  if (ev.kind === "terminal_output" || ev.kind === "terminal_exit" || ev.kind === "terminals_reload")
    return onTerminalEvent(ev);
  if (ev.kind === "account") {
    const info = get().info;
    if (info) set({ info: { ...info, chatgpt: ev.account } });
    if (ev.error) toast(`ChatGPT sign-in: ${ev.error}`, 8000);
    else toast(`Signed in to ChatGPT as ${ev.account.label}.`);
    void refreshSessionModels();
    return;
  }
  if (ev.kind === "session_models_changed") {
    void refreshSessionModels();
    return;
  }
  if (ev.kind === "schedules") return onSchedulesEvent(ev);
  if (ev.kind === "hosts") {
    if (onHostsEvent(ev)) void refreshProjects();
    return;
  }
  if (ev.kind === "threads") return threadsChanged();
  // The open chat's host came back but couldn't send everything missed while it was away: read the chat again.
  if (ev.kind === "reload_session") {
    const id = get().sessionId;
    if (id)
      call<Opened>("resume_session", { id })
        .then(showOpened)
        .catch(() => {});
    return;
  }
  // A question came or was answered, or a turn ended, in any session this window runs: the counts change.
  if ("worker" in ev && THREAD_NEWS.has(ev.kind)) threadsChanged();
  if (ev.kind === "mcp_health") return mcpHealth(ev);
  if (ev.kind === "mcp_account") {
    if (ev.error) toast(`Sign-in to ${ev.server}: ${ev.error}`, 8000);
    else toast(`Signed in to ${ev.server}. New sessions use it.`);
    void refreshInfo();
    return;
  }
  if (ev.worker !== get().worker) return;
  switch (ev.kind) {
    case "permission":
      showPermission(ev.mode, ev.own);
      break;
    case "model_call":
      // The model meter's turn identifies a real response; duplicate transport notification is not a new namespace.
      if (ev.turn != null && ev.turn === stream.responseTurn) break;
      stream.responseTurn = ev.turn ?? null;
      if (!get().busy) setBusy(true);
      endStream();
      finishOutstandingTool();
      // A provider may generate call_0 again on this model response; it is not a replay of the previous response.
      stream.responseFloor = get().items[get().items.length - 1]?.id ?? 0;
      stream.reopenedPending.clear();
      set({ waiting: activityLine(null) });
      break;
    case "delta":
      if (ev.reasoning) {
        if (get().waiting) set({ waiting: "Thinking" });
        streamThought(ev.text);
      } else streamDelta(ev.text);
      break;
    case "assistant":
      set({ waiting: null });
      endThought();
      if (stream.live) {
        const id = stream.live;
        cancelFlush();
        stream.live = null;
        stream.liveText = "";
        patchItem(id, { text: ev.text, streaming: false } as Partial<TextItem>);
      } else addMessage("assistant", ev.text);
      break;
    // Said in the voice panel, or typed in a side panel or another window into this chat: shown as the person's, like one typed here.
    case "sent":
      addMessage("user", ev.text);
      set((st) => ({ scrollDown: st.scrollDown + 1 }));
      break;
    case "tool_start": {
      const id = ev.call_id || undefined;
      const same = id ? latestTools().filter((it) => it.callId === id && it.name === ev.name) : [];
      // A duplicate start while the exact card is already active must not overwrite effective approval args
      // or hide its waiting state. Actual unknown pending history may be revived only when unambiguous.
      if (same.some((it) => it.id === stream.openTool && !it.done)) break;
      const pending = same.filter((it) => !it.done || it.outcome === "unknown");
      if (!pending.length && same.some((it) => it.done && it.outcome !== "unknown")) break;
      const existing = pending.length === 1 ? pending[0] : undefined;
      set({ waiting: toolActivity(ev.name, ev.args) });
      endStream();
      if (stream.openTool !== existing?.id) finishOutstandingTool();
      if (existing) {
        stream.openTool = existing.id;
        patchItem(existing.id, { args: ev.args, done: false, outcome: undefined, waiting: false } as Partial<ToolItem>);
      } else stream.openTool = addTool(ev.name, ev.args, undefined, false, undefined, id);
      break;
    }
    case "tool_end":
      {
        const id = ev.call_id || undefined;
        const latest = latestTools();
        // Prefer the exact active invocation, then a single unambiguous response-local match. Never attach a result
        // to a guessed queued or legacy record, even if a malformed provider emits duplicate IDs in one response.
        const current = latest.find(
          (it) =>
            !it.done && it.id === stream.openTool && it.name === ev.name && (!id || !it.callId || it.callId === id),
        );
        const matches = id ? latest.filter((it) => it.callId === id && it.name === ev.name) : [];
        const incomplete = matches.filter((it) => !it.done || it.outcome === "unknown");
        const exact =
          incomplete.length === 1 ? incomplete[0] : !incomplete.length && matches.length === 1 ? matches[0] : undefined;
        const open = current ?? exact;
        if (open) {
          if (id) patchItem(open.id, { callId: id } as Partial<ToolItem>);
          finishTool(open.id, ev.ok, ev.output, ev.outcome, ev.duration_s, ev.evidence);
        } else addTool(ev.name, {}, ev.output, ev.ok, ev.outcome, id, ev.duration_s, ev.evidence);
        if (open && stream.openTool === open.id) stream.openTool = null;
        if (get().busy) set({ waiting: activityLine(null) });
      }
      for (const fn of busyListeners) fn("tool_end");
      break;
    case "approval": {
      const callId = ev.call_id || undefined;
      const approvalId = ev.approval_id || undefined;
      const latest = latestTools();
      // Request IDs are unique even across reused provider call IDs. Ignore an actual stale approval replay.
      if (approvalId && get().items.some((it) => it.kind === "tool" && it.approvalId === approvalId && it.done)) break;
      const current = latest.find(
        (it) =>
          it.id === stream.openTool &&
          !it.done &&
          it.name === ev.tool &&
          (!callId || !it.callId || it.callId === callId),
      );
      const matching = callId
        ? latest.filter((it) => it.callId === callId && it.name === ev.tool && (!it.done || it.outcome === "unknown"))
        : [];
      const exact = matching.length === 1 ? matching[0] : undefined;
      const active = current ?? exact;
      // Only a legacy event without a unique approval request identity can be treated as a terminal replay by
      // provider call ID. A new actual gate request must never vanish because its provider ID was reused.
      if (
        !approvalId &&
        !active &&
        callId &&
        latest.some((it) => it.callId === callId && it.name === ev.tool && it.done && it.outcome !== "unknown")
      )
        break;
      stream.beforeAsk = get().waiting;
      set({ waiting: "Waiting for your answer" });
      stream.openTool = active?.id ?? addTool(ev.tool, ev.args, undefined, false, undefined, callId);
      patchItem(stream.openTool, {
        ...(callId ? { callId } : {}),
        approvalId,
        approvalPending: approvalId && active?.approvalId === approvalId ? !!active.approvalPending : false,
        args: ev.args,
        done: false,
        outcome: undefined,
        waiting: true,
        reason: ev.reason || null,
      } as Partial<ToolItem>);
      break;
    }
    case "approval_done": {
      const callId = ev.call_id || undefined;
      const approvalId = ev.approval_id || undefined;
      const tool = latestTools().find((it) =>
        approvalId
          ? it.approvalId === approvalId
          : callId && it.callId
            ? it.callId === callId
            : it.id === stream.openTool,
      );
      if (tool) patchItem(tool.id, { waiting: false, approvalPending: false } as Partial<ToolItem>);
      if ((!approvalId && !callId) || tool?.id === stream.openTool) {
        if (get().busy) set({ waiting: stream.beforeAsk || activityLine(null) });
        stream.beforeAsk = null;
      }
      break;
    }
    case "note":
      addMessage("note", ev.text, ev.verbose ? "verbose" : "normal");
      break;
    case "hook":
      // What hooks said for the person (their messages, failures, why the turn stopped); each run is in the reply's
      // hook details.
      {
        const stopped = ev.runs.some(
          (r) =>
            r.outcome === "blocked" || r.outcome === "failed" || r.outcome === "timeout" || r.outcome === "cancelled",
        );
        for (const m of ev.messages) addMessage(stopped ? "error" : "note", m);
        if (stopped && !ev.messages.length && !stream.openTool) addMessage("error", "A hook could not complete.");
      }
      break;
    case "hook_status":
      // A hook's statusMessage shows on the activity line while it runs, then the line goes back.
      if (ev.text) {
        if (stream.hookWaiting === undefined) stream.hookWaiting = get().waiting;
        set({ waiting: ev.text });
      } else if (stream.hookWaiting !== undefined) {
        set({ waiting: stream.hookWaiting });
        stream.hookWaiting = undefined;
      }
      break;
    case "report":
      // Threads reported back: the session takes them in a turn of its own.
      endStream();
      ev.reports.forEach((r, i) => {
        addItem(reportItem(r, i === 0));
      });
      setBusy(true);
      break;
    case "retry":
      if (get().waiting) set({ waiting: `Retrying in ${ev.wait_s.toFixed(0)}s` });
      addMessage("note", `Retry ${ev.attempt} in ${ev.wait_s.toFixed(1)}s: ${ev.reason}`, "verbose");
      break;
    case "transcript_edit":
      addMessage("note", `The agent edited its own context: ${ev.before} → ${ev.after} items.`);
      break;
    case "meter":
      addMessage("status", meterText(ev.line), "verbose");
      break;
    case "spend":
      set({ spend: ev.spend });
      break;
    case "session": {
      const before = mainQueueKey(get());
      set({ sessionId: ev.id, title: ev.title || ev.id, branch: ev.branch || null });
      moveQueue(before, ev.id);
      // A view picked before the first message is kept now that the session exists.
      const own = get().own;
      if (own) invoke("set_session_view", { id: ev.id, view: own }).catch(() => {});
      void refreshSessions();
      // The activity drawer can open from now on; the report it gets after the turn names the session too.
      if (get().activityOpen) void refreshActivity();
      break;
    }
    case "worktree":
      // The session moved into its own worktree: its bar shows the branch, and its panels look there.
      set({ branch: ev.branch, workdir: ev.workdir });
      void refreshSessions();
      break;
    case "title":
      if (ev.id === get().sessionId && !get().renaming) set({ title: ev.title });
      void refreshSessions();
      break;
    case "history": {
      endStream();
      const responseTurn = stream.responseTurn;
      const active = get().items.find(
        (it): it is ToolItem => it.kind === "tool" && it.id === stream.openTool && !it.done,
      );
      renderHistory(ev.entries);
      restoreResponseScope(get().busy, responseTurn);
      stream.openTool = null;
      // A snapshot refresh must not silently remove an outstanding approval. The current live request is the
      // authoritative effective input; historical completed same-ID records are never selected.
      if (active && get().busy) {
        const pending = latestTools().filter(
          (it) =>
            it.name === active.name &&
            it.outcome === "unknown" &&
            it.output == null &&
            (!active.callId || it.callId === active.callId),
        );
        stream.openTool =
          pending.length === 1
            ? pending[0].id
            : addTool(active.name, active.args, undefined, false, undefined, active.callId);
        patchItem(stream.openTool, {
          args: active.args,
          done: false,
          outcome: undefined,
          callId: active.callId,
          approvalId: active.approvalId,
          approvalPending: active.approvalPending,
          waiting: active.waiting,
          reason: active.reason,
        } as Partial<ToolItem>);
      }
      break;
    }
    case "activity":
      set({ activity: ev.activity });
      break;
    case "plan":
      set({ plan: ev.plan?.steps.length ? ev.plan : null });
      break;
    case "artifacts":
      // Not shown in the chat (ASIF): the side panel's Artifacts view lists them.
      for (const fn of artifactListeners) fn(ev.added);
      break;
    case "model":
      showModel(ev.provider, ev.model);
      break;
    case "idle":
      setBusy(false);
      void seenIfViewing().finally(refreshSessions);
      break;
    case "suggestion":
      showSuggestion(ev.text);
      break;
    case "turn_end":
      endStream();
      setBusy(false);
      if (!ev.ok) {
        // A spend or context limit's summary already says which limit and what to do.
        const plain = ev.status === "stopped_max_cost" || ev.status === "context_full";
        const what =
          ev.status === "interrupted" ? "Stopped." : plain && ev.summary ? ev.summary : `${ev.status}: ${ev.summary}`;
        addMessage(ev.status === "interrupted" ? "note" : "error", what);
      }
      void seenIfViewing().finally(refreshSessions);
      break;
    case "error":
      endStream();
      setBusy(false);
      addMessage("error", ev.message);
      void seenIfViewing().finally(refreshSessions);
      break;
  }
}

export async function answerApproval(id: number, allow: boolean) {
  const worker = get().worker;
  const active = get().items.find((it): it is ToolItem => it.id === id && it.kind === "tool");
  if (!active?.waiting || active.approvalPending || worker == null) return;
  patchItem(id, { approvalPending: true } as Partial<ToolItem>);
  try {
    const accepted = await call<boolean>("answer_approval", {
      worker,
      allow,
      ...(active.callId ? { call_id: active.callId } : {}),
      ...(active.approvalId ? { approval_id: active.approvalId } : {}),
    });
    if (!accepted) toast("The answer was not accepted. Please try again if approval is still waiting.");
    // Leave the approval visible until the backend's ApprovalDone or ToolEnd confirms it is no longer waiting.
    if (!accepted && get().worker === worker) patchItem(id, { approvalPending: false } as Partial<ToolItem>);
  } catch {
    if (get().worker === worker) patchItem(id, { approvalPending: false } as Partial<ToolItem>);
  }
}

// The artifacts store hears of files kept during a turn.
const artifactListeners = new Set<(added: Artifact[]) => void>();
export function onArtifacts(fn: (added: Artifact[]) => void) {
  artifactListeners.add(fn);
  return () => void artifactListeners.delete(fn);
}
