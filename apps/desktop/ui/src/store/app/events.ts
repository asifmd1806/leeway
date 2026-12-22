// Events from the backend: each changes the open chat's transcript or the window's state.

import { invoke } from "../../lib/transport";
import { moveQueue } from "../queue";
import { toast } from "../toast";
import { onTerminalEvent } from "../terminal";
import { browserAdopt, onBrowserEvent } from "../browser";
import { onHostsEvent } from "../hosts";
import { onSchedulesEvent } from "../schedules";
import { threadsChanged } from "../threads";
import { meterText } from "../../lib/format";
import { activityLine, toolActivity } from "../../lib/activity";
import type { Artifact, BackendEvent, Opened } from "../../lib/types";
import { showOpened, showModel, mainQueueKey, showSuggestion } from "./chat";
import { call } from "./helpers";
import { refreshActivity } from "./layout";
import { refreshProjects } from "./projects";
import { seenIfViewing, refreshSessions } from "./sessions";
import { mcpHealth, refreshInfo } from "./settings";
import { type TextItem, type ToolItem, useApp } from "./state";
import {
  addItem,
  patchItem,
  addMessage,
  addTool,
  finishTool,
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
  if (
    ev.kind === "browser_tab" ||
    ev.kind === "browser_closed" ||
    ev.kind === "browser_frame" ||
    ev.kind === "browser_download"
  )
    return onBrowserEvent(ev);
  if (ev.kind === "account") {
    const info = get().info;
    if (info) set({ info: { ...info, chatgpt: ev.account } });
    if (ev.error) toast(`ChatGPT sign-in: ${ev.error}`, 8000);
    else toast(`Signed in to ChatGPT as ${ev.account.label}.`);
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
    case "model_call":
      if (!get().busy) setBusy(true);
      endStream();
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
    case "tool_start":
      set({ waiting: toolActivity(ev.name, ev.args) });
      endStream();
      stream.openTool = addTool(ev.name, ev.args);
      break;
    case "tool_end":
      if (stream.openTool) finishTool(stream.openTool, ev.ok, ev.output);
      else addTool(ev.name, {}, ev.output, ev.ok);
      stream.openTool = null;
      for (const fn of busyListeners) fn("tool_end");
      break;
    case "approval": {
      stream.beforeAsk = get().waiting;
      set({ waiting: "Waiting for your answer" });
      // The tool's card is already up (the loop announces a call before hooks see it): the question goes under it.
      if (!stream.openTool) stream.openTool = addTool(ev.tool, ev.args);
      patchItem(stream.openTool, {
        waiting: true,
        reason: ev.reason || null,
        summary: ev.summary || null,
        picture: ev.picture || null,
      } as Partial<ToolItem>);
      break;
    }
    case "approval_done":
      if (stream.openTool) patchItem(stream.openTool, { waiting: false } as Partial<ToolItem>);
      if (get().busy) set({ waiting: stream.beforeAsk || activityLine(null) });
      stream.beforeAsk = null;
      break;
    case "note":
      addMessage("note", ev.text, ev.verbose ? "verbose" : "normal");
      break;
    case "hook":
      // What hooks said for the person (their messages, failures, why the turn stopped); each run is in the reply's
      // hook details.
      for (const m of ev.messages) addMessage("note", m);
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
      void browserAdopt(get().worker, ev.id);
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
    case "history":
      endStream();
      renderHistory(ev.entries);
      break;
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
  patchItem(id, { waiting: false, declined: !allow } as Partial<ToolItem>);
  await call("answer_approval", { worker: get().worker, allow });
}

// The artifacts store hears of files kept during a turn.
const artifactListeners = new Set<(added: Artifact[]) => void>();
export function onArtifacts(fn: (added: Artifact[]) => void) {
  artifactListeners.add(fn);
  return () => void artifactListeners.delete(fn);
}
