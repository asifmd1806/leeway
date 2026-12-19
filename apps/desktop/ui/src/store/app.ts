// The window's state: the open session and its transcript, the lists in the sidebar and on the pages, and which
// panels and dialogs are open. Backend events come in through `onEvent` (fed by the transport in `start`) and change it
// here; the components only read it and call the actions below.

import { create } from "zustand";
import { asPerm, type Perm } from "@/lib/permissions";
import { draftOf, dropDraft, flushDraft, keepDraft, keepDraftsOf } from "@/lib/drafts";
import { load, objectOf, save, type Kept } from "@/lib/persisted";
import { invoke, listen, onUnauthorized, WEB } from "../lib/transport";
import { moveQueue } from "./queue";
import { toast } from "./toast";
import { loadTerminals, onTerminalEvent } from "./terminal";
import { browserAdopt, browserChat, onBrowserEvent, setBrowserInfo } from "./browser";
import { onHostsEvent } from "./hosts";
import { onSchedulesEvent, refreshSchedules } from "./schedules";
import { notify, threadsChanged, watchWaiting } from "./threads";
import { refreshNotifications, sessionRead, watchNotifications } from "./notifications";
import { DETAILS } from "../lib/appearance";
import { applyUi, setUi, takeOldChoices, useUi, viewPrefs } from "./ui";
import { cap, meterText, plural, replyKey } from "../lib/format";
import { activityLine, toolActivity } from "../lib/activity";
import type {
  Activity,
  AppInfo,
  ApprovalPicture,
  Artifact,
  BackendEvent,
  Bookmark,
  Bot,
  Detail,
  HistoryEntry,
  McpHealth,
  ModelChoice,
  ForkParent,
  Opened,
  Deleted,
  Plan,
  Project,
  Section,
  SessionRow,
  Settings,
  SpendReport,
  Theme,
} from "../lib/types";

// ---- the transcript ------------------------------------------------------------------------------------------------
// Everything the session produces is kept as an item; the transcript view (Focused, Normal, Thinking, Verbose) only decides
// which items are drawn and how tool calls are grouped, so switching views re-lays the chat without asking again.

export interface TextItem {
  id: number;
  // from_parent: a message from the session that started this one, when it is a thread
  kind: "user" | "from_parent" | "assistant" | "note" | "status" | "error";
  text: string;
  // from_parent in a thread another bot asked for: that bot's name.
  from?: string;
  level: Detail;
  streaming?: boolean;
}
export interface ReasoningItem {
  id: number;
  kind: "reasoning";
  text: string;
  level: "thinking";
  live: boolean;
}
export interface ToolItem {
  id: number;
  kind: "tool";
  level: "normal";
  name: string;
  args: unknown;
  output?: string;
  ok: boolean;
  done: boolean;
  waiting: boolean;
  // Why the Auto mode's check asks about this call (none when the session asks about every call).
  reason?: string | null;
  // A browser call in words (names in **bold**), and the page it acts on, for the question.
  summary?: string | null;
  picture?: ApprovalPicture | null;
  declined?: boolean;
}
// A thread's report, as the session that started the thread got it. `first` marks the first of the reports that came in
// one message (they count as one message).
export interface ReportItem {
  id: number;
  kind: "report";
  level: "normal";
  thread: string;
  state: string;
  title: string;
  text: string;
  first: boolean;
}
export type Item = TextItem | ReasoningItem | ToolItem | ReportItem;

// A bot's tasks as its chat's Tasks tab shows them: all of them by where they stand, the routines it suggested, and its
// routines.
export type BotView = "all" | "suggested" | "scheduled";

export type Page =
  | { kind: "all" }
  | { kind: "project"; id: string }
  | { kind: "bots" }
  | { kind: "bot"; id: string; tab?: "Settings" }
  | { kind: "bookmarks" }
  | { kind: "review" }
  | { kind: "scheduled" }
  | { kind: "schedule"; id: string };
// The panel on the right of a session: the side panel (files, terminals and the views of its workbench). The session's
// activity (its folders, instructions, memory and context) is a drawer over the chat instead (`activityOpen`).
export type RightPanel = "workbench";
// Before values had versions this was plain text, "workbench" or "closed".
const RIGHT: Kept<RightPanel | null> = { key: "leeway-right-panel", fallback: null, read: (raw) => (raw === "workbench" ? "workbench" : null) };

// Whether the side panel fills the window, hiding the chat (its bar's maximise button). Kept between runs; "1" or "0"
// before values had versions.
const MAXIMIZED: Kept<boolean> = { key: "leeway-panel-maximized", fallback: false, read: (raw) => raw === true || raw === 1 || raw === "1" };

// Which sidebar groups are folded.
const COLLAPSED: Kept<Record<string, boolean>> = { key: "leeway-collapsed", fallback: {}, read: objectOf({}) };

// `wb:NAME` is an installed workbench's own section (its MCP servers' sign-in or API key).
export type SettingsPane = "model" | "session" | "notifications" | "appearance" | "providers" | "plugins" | "skills" | "workbenches" | "sandbox" | "browser" | "hosts" | "voice" | `wb:${string}`;

interface Confirm {
  title: string;
  text: string;
  ok: string;
  // The OK button is red unless the step is a plain one, like switching the primary bot.
  plain?: boolean;
  resolve: (yes: boolean) => void;
}

export interface AppState {
  info: AppInfo | null;
  // the open session
  worker: number; // id of the open session's thread; events from older ones are ignored
  sessionId: string | null;
  projectId: string | null;
  workdir: string | null;
  title: string | null;
  parent: ForkParent | null; // the session the open one was forked from
  threadOf: ForkParent | null; // the session that started the open one, when it is a thread
  plan: Plan | null; // the open session's plan (update_plan), shown above the transcript
  pinned: boolean;
  archived: boolean;
  renaming: boolean;
  busy: boolean;
  switching: boolean; // a model switch is on its way to the session
  models: ModelChoice[];
  model: { provider: string; model: string } | null;
  perm: Perm; // the open session's permission mode (the message box's permission picker)
  permOwn: boolean; // ...because it was picked for this session, not by following Settings > Session
  items: Item[];
  own: Detail | null; // the view picked for the open session, or null to follow Settings > Session
  waiting: string | null; // the "waiting for the model" line under the transcript
  suggestion: string | null;
  draft: string;
  focusInput: number;
  scrollDown: number; // bumped to put the transcript at its end
  historyEnd: number; // the last item read from a saved session: it and those before it are drawn without the arrival animation
  flash: { key: string; turn: number; nonce: number } | null;
  // the sidebar
  workdirInput: string;
  focusWorkdir: number;
  allFolders: boolean;
  archivedOnly: boolean;
  sessions: SessionRow[];
  // projects, the sections the sidebar files them under, and the pages in the main column
  projects: Project[];
  bots: Bot[]; // the bots, also in projects (kind "bot") so their chats find them
  sections: Section[];
  collapsed: Record<string, boolean>; // sidebar groups folded shut: "pinned", "loose", "s:<section id>", "p:<project id>"
  sidebarArchived: boolean; // the sidebar also lists archived chats
  editing: string | null; // what the sidebar is renaming inline: "chat:<id>" or "section:<id>"
  chats: SessionRow[];
  running: string[]; // ids of the sessions with a turn running now, wherever they run (polled, see `watchRunning`)
  page: Page | null;
  projectFilter: "active" | "pinned" | "archived" | "all";
  showArchivedChats: boolean;
  bookmarks: Bookmark[];
  bookmarksLoaded: boolean;
  // panels and dialogs
  sidebarOpen: boolean;
  right: RightPanel | null; // the panel on the right of the session
  panelMaximized: boolean; // the side panel fills the window and the chat is hidden
  activityOpen: boolean; // the activity drawer over the chat
  activity: Activity | null;
  spend: SpendReport | null; // the open session's cost against the spend limits (shown only while they're on)
  settings: SettingsPane | null;
  projectDialog: { project: Project | null; section?: string | null } | null;
  botDialog: boolean; // New bot is open
  sectionDialog: { project: string | null } | null; // naming a new section (and filing that project under it)
  palette: boolean;
  confirm: Confirm | null;
}

export const useApp = create<AppState>(() => ({
  info: null,
  worker: 0,
  sessionId: null,
  projectId: null,
  workdir: null,
  title: null,
  parent: null,
  threadOf: null,
  plan: null,
  pinned: false,
  archived: false,
  renaming: false,
  busy: false,
  switching: false,
  models: [],
  model: null,
  perm: "auto",
  permOwn: false,
  items: [],
  own: null,
  waiting: null,
  suggestion: null,
  draft: "",
  focusInput: 0,
  scrollDown: 0,
  historyEnd: 0,
  flash: null,
  workdirInput: "",
  focusWorkdir: 0,
  allFolders: false,
  archivedOnly: false,
  sessions: [],
  projects: [],
  bots: [],
  sections: [],
  collapsed: readCollapsed(),
  sidebarArchived: false,
  editing: null,
  chats: [],
  running: [],
  page: null,
  projectFilter: "active",
  showArchivedChats: false,
  bookmarks: [],
  bookmarksLoaded: false,
  sidebarOpen: false,
  right: load(RIGHT),
  panelMaximized: load(MAXIMIZED),
  activityOpen: false,
  activity: null,
  spend: null,
  settings: null,
  projectDialog: null,
  botDialog: false,
  sectionDialog: null,
  palette: false,
  confirm: null,
}));

function readCollapsed(): Record<string, boolean> {
  return load(COLLAPSED);
}

const set = useApp.setState;
const get = useApp.getState;

// ---- derived values ------------------------------------------------------------------------------------------------

// A bot's chats, its tasks and its routines' runs open in Focused unless a view was picked for the session.
const inBot = (s: AppState) => !!s.projectId && s.bots.some((b) => b.id === s.projectId);

// The transcript view: the open session's own, else Focused in a bot, else the window's (Settings > Session, or its
// dialog while open).
export function currentDetail(s: AppState = get()): Detail {
  const d = s.own || defaultDetail(s, viewPrefs().transcript);
  return DETAILS.includes(d) ? d : "normal";
}

// The view the open session falls back to when none was picked for it.
export const defaultDetail = (s: AppState, window: Detail): Detail => (inBot(s) ? "focused" : window);

export const useDefaultDetail = (): Detail => {
  const bot = useApp(inBot);
  const view = useUi((u) => (u.preview || u.view).transcript);
  return bot ? "focused" : view;
};

export const useDetail = (): Detail => {
  const own = useApp((s) => s.own);
  const def = useDefaultDetail();
  const d = own || def;
  return DETAILS.includes(d) ? d : "normal";
};

export function projectName(id: string | null | undefined, projects = get().projects): string {
  return projects.find((p) => p.id === id)?.name || "a removed project";
}

export const byId = (id: string | null | undefined) => get().projects.find((p) => p.id === id);

// ---- small helpers -------------------------------------------------------------------------------------------------

// A command whose failure is shown as a toast (and still thrown, so callers can stop).
export async function call<T = unknown>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    toast(String(e), 6000);
    throw e;
  }
}

// A yes or no in a small dialog (the desktop app's webview has no window.confirm on every system).
export function ask(title: string, text: string, ok: string, plain = false): Promise<boolean> {
  return new Promise((resolve) => set({ confirm: { title, text, ok, plain, resolve } }));
}

export function answerConfirm(yes: boolean) {
  const c = get().confirm;
  set({ confirm: null });
  c?.resolve(yes);
}

let nextId = 1;

function addItem(item: NewItem): number {
  const id = nextId++;
  set((s) => ({ items: [...s.items, { ...item, id } as Item] }));
  return id;
}

function patchItem(id: number, patch: Partial<Item>) {
  set((s) => ({ items: s.items.map((it) => (it.id === id ? ({ ...it, ...patch } as Item) : it)) }));
}

export function addMessage(kind: TextItem["kind"], text: string, level: Detail = "normal") {
  return addItem({ kind, text, level });
}

function addTool(name: string, args: unknown, output?: string, ok = true): number {
  const done = output !== undefined;
  return addItem({ kind: "tool", level: "normal", name, args, output: done ? output || "(no output)" : undefined, ok, done, waiting: false });
}

function finishTool(id: number, ok: boolean, output: string) {
  patchItem(id, { output: output || "(no output)", ok, done: true, waiting: false } as Partial<ToolItem>);
}

// Omit over each kind of item, not over their union (which keeps only the fields they share).
type NewItem = Item extends infer T ? (T extends Item ? Omit<T, "id"> : never) : never;

function renderHistory(entries: HistoryEntry[]) {
  const items = historyItems(entries);
  set((s) => ({ items, historyEnd: nextId - 1, scrollDown: s.scrollDown + 1 }));
}

// A saved transcript as the chat draws it (also for a conversation shown in the side panel).
export function historyItems(entries: HistoryEntry[]): Item[] {
  const items: Item[] = [];
  const push = (it: NewItem) => items.push({ ...it, id: nextId++ } as Item);
  for (const e of entries) {
    if (e.kind === "user") push({ kind: "user", text: e.text || "", level: "normal" });
    else if (e.kind === "from_parent") push({ kind: "from_parent", text: e.text || "", from: e.from, level: "normal" });
    else if (e.kind === "report") push(reportItem(e, items[items.length - 1]?.kind !== "report"));
    else if (e.kind === "assistant") push({ kind: "assistant", text: e.text || "", level: "normal" });
    else if (e.kind === "thinking") push({ kind: "reasoning", text: e.text || "", level: "thinking", live: false });
    else if (e.kind === "note") push({ kind: "note", text: e.text || "", level: e.verbose ? "verbose" : "normal" });
    else if (e.kind === "status") push({ kind: "status", text: meterText(e.text || ""), level: "verbose" });
    else if (e.kind === "tool")
      push({ kind: "tool", level: "normal", name: e.name || "tool", args: e.args, output: e.output ?? "(no result)", ok: !notRun(e.name || "tool", e.output), done: true, waiting: false });
  }
  return items;
}

// A call the agent didn't run (declined, or stopped by a hook such as Security's scope check): the history keeps only
// its output, which the agent starts with these words.
const notRun = (name: string, output: string | undefined) => !!output && (output.startsWith(`${name}: not run: `) || output.startsWith(`${name}: blocked by hook: `));

function reportItem(e: HistoryEntry, first: boolean): NewItem {
  return { kind: "report", level: "normal", thread: e.thread || "", state: e.state || "done", title: e.title || e.thread || "", text: e.text || "", first };
}

// ---- streaming -----------------------------------------------------------------------------------------------------
// Streamed text is shown as it arrives, put in the transcript once per frame; the final `assistant` event replaces it.

const stream = {
  openTool: null as number | null,
  hookWaiting: undefined as string | null | undefined, // the line a hook's statusMessage replaced
  beforeAsk: null as string | null, // the activity line a question for the person replaced
  live: null as number | null,
  liveText: "",
  thought: null as number | null,
  thoughtText: "",
  frame: 0,
};

function flushStream() {
  stream.frame = 0;
  set((s) => ({
    items: s.items.map((it) => {
      if (it.id === stream.live) return { ...it, text: stream.liveText } as Item;
      if (it.id === stream.thought) return { ...it, text: stream.thoughtText } as Item;
      return it;
    }),
  }));
}

function scheduleFlush() {
  if (!stream.frame) stream.frame = requestAnimationFrame(flushStream);
}

function cancelFlush() {
  if (stream.frame) cancelAnimationFrame(stream.frame);
  stream.frame = 0;
}

function streamDelta(text: string) {
  set({ waiting: null });
  endThought();
  if (!stream.live) {
    stream.live = addItem({ kind: "assistant", text: "", level: "normal", streaming: true });
    stream.liveText = "";
  }
  stream.liveText += text;
  scheduleFlush();
}

function endStream() {
  cancelFlush();
  if (stream.live) patchItem(stream.live, { text: stream.liveText, streaming: false } as Partial<TextItem>);
  stream.live = null;
  stream.liveText = "";
  endThought();
}

function streamThought(text: string) {
  if (!stream.thought) {
    stream.thought = addItem({ kind: "reasoning", text: "", level: "thinking", live: true });
    stream.thoughtText = "";
  }
  stream.thoughtText += text;
  scheduleFlush();
}

function endThought() {
  const id = stream.thought;
  stream.thought = null;
  if (!id) return;
  const text = stream.thoughtText.trim();
  stream.thoughtText = "";
  // Nothing readable came (only a marker): drop the empty block.
  if (!text) set((s) => ({ items: s.items.filter((it) => it.id !== id) }));
  else patchItem(id, { text, live: false } as Partial<ReasoningItem>);
}

function resetStream() {
  cancelFlush();
  stream.openTool = null;
  stream.live = null;
  stream.liveText = "";
  stream.thought = null;
  stream.thoughtText = "";
  stream.beforeAsk = null;
}

// ---- busy ----------------------------------------------------------------------------------------------------------

const busyListeners = new Set<(kind: "busy" | "idle" | "tool_end") => void>();
export function onSessionActivity(fn: (kind: "busy" | "idle" | "tool_end") => void) {
  busyListeners.add(fn);
  return () => void busyListeners.delete(fn);
}

function setBusy(b: boolean) {
  set(b ? { busy: true } : { busy: false, waiting: null });
  for (const fn of busyListeners) fn(b ? "busy" : "idle");
}

// Events that change what threads and questions wait (the header's threads list, the waiting-on-you counts).
const THREAD_NEWS = new Set(["approval", "approval_done", "turn_end", "report", "idle", "session", "plan"]);

// ---- events from the session thread --------------------------------------------------------------------------------

export function onEvent(ev: BackendEvent) {
  if (ev.kind === "terminal_output" || ev.kind === "terminal_exit" || ev.kind === "terminals_reload") return onTerminalEvent(ev);
  if (ev.kind === "browser_tab" || ev.kind === "browser_closed" || ev.kind === "browser_frame" || ev.kind === "browser_download" || ev.kind === "browser_install") return onBrowserEvent(ev);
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
    if (id) call<Opened>("resume_session", { id }).then(showOpened).catch(() => {});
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
    // Said in the voice panel or typed in a side panel into this chat: shown as the person's, like one typed here.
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
      patchItem(stream.openTool, { waiting: true, reason: ev.reason || null, summary: ev.summary || null, picture: ev.picture || null } as Partial<ToolItem>);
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
      ev.reports.forEach((r, i) => addItem(reportItem(r, i === 0)));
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
      set({ sessionId: ev.id, title: ev.title || ev.id });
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
      set({ plan: ev.plan && ev.plan.steps.length ? ev.plan : null });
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
        const what = ev.status === "interrupted" ? "Stopped." : plain && ev.summary ? ev.summary : `${ev.status}: ${ev.summary}`;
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

// ---- the open session ----------------------------------------------------------------------------------------------

export function showOpened(o: Opened) {
  resetStream();
  // Another chat brings back its own unsent message; the same chat opened again keeps what is in the box.
  const same = !!o.session_id && o.session_id === get().sessionId;
  set((s) => ({
    ...(same ? {} : { draft: "" }),
    page: null,
    suggestion: null,
    worker: o.worker,
    sessionId: o.session_id || null,
    projectId: o.project || null,
    workdir: o.workdir,
    pinned: !!o.pinned,
    archived: !!o.archived,
    renaming: false,
    own: o.view || null,
    title: o.title || o.session_id || "New session",
    parent: o.forked_from || null,
    threadOf: o.thread_of || null,
    plan: o.plan && o.plan.steps.length ? o.plan : null,
    models: o.models || [],
    perm: asPerm(o.permission),
    permOwn: false,
    items: [],
    waiting: null,
    activity: null,
    spend: null,
    focusInput: s.focusInput + 1,
  }));
  if (o.session_id && !same) void restoreDraft(o.session_id);
  showModel(o.provider, o.model);
  renderHistory(o.history || []);
  setBusy(!!o.busy);
  // A thread still at work in the background, waiting on a question: the question shows under its tool's card.
  if (o.asking) {
    stream.openTool = addTool(o.asking.tool, o.asking.args);
    patchItem(stream.openTool, { waiting: true, reason: o.asking.reason || null, summary: o.asking.summary || null, picture: o.asking.picture || null } as Partial<ToolItem>);
    stream.beforeAsk = toolActivity(o.asking.tool, o.asking.args);
    set({ waiting: "Waiting for your answer" });
  } else if (o.busy) set({ waiting: activityLine(o.doing) });
  if (o.session_id) void markSeen(o.session_id).finally(refreshSessions);
  else void refreshSessions();
  void refreshActivity();
  void refreshSpend();
  threadsChanged();
  void browserChat(o.session_id || null, o.worker, o.project || null);
  for (const fn of openListeners) fn(o);
}

async function restoreDraft(id: string) {
  const text = await draftOf(id);
  const s = get();
  if (text && s.sessionId === id && !s.draft) set({ draft: text, suggestion: null });
}

// The open chat's message box is kept as it changes (lib/drafts); leaving a chat writes its draft at once.
useApp.subscribe((s, prev) => {
  if (s.sessionId !== prev.sessionId) {
    if (prev.sessionId) flushDraft(prev.sessionId);
  } else if (s.sessionId && s.draft !== prev.draft) keepDraft(s.sessionId, s.draft);
});

// The artifacts store hears of files kept during a turn.
const artifactListeners = new Set<(added: Artifact[]) => void>();
export function onArtifacts(fn: (added: Artifact[]) => void) {
  artifactListeners.add(fn);
  return () => void artifactListeners.delete(fn);
}

const openListeners = new Set<(o: Opened) => void>();
export function onSessionOpened(fn: (o: Opened) => void) {
  openListeners.add(fn);
  return () => void openListeners.delete(fn);
}

// The model this session's next message goes to. The list comes with the opened session.
function showModel(provider: string, model: string) {
  const value = `${provider}/${model}`;
  set((s) => ({
    model: { provider, model },
    models: s.models.some((m) => m.value === value) ? s.models : [{ value, provider, model }, ...s.models],
    switching: false,
  }));
}

export async function pickModel(value: string) {
  const cur = get().model;
  if (!value || (cur && value === `${cur.provider}/${cur.model}`)) return;
  set({ switching: true });
  try {
    await invoke("set_model", { model: value });
  } catch (e) {
    set({ switching: false });
    addMessage("error", String(e));
  }
}

export async function newSession() {
  const workdir = get().workdirInput.trim();
  if (!workdir) {
    toast("Choose a working folder first.");
    return;
  }
  showOpened(await call<Opened>("new_session", { workdir }));
}

export async function resume(id: string) {
  // The open session, seen from a page: go back to it. (Opening another session leaves a running turn running, in the
  // background.)
  const s = get();
  if (id === s.sessionId && s.worker) return showPage(null);
  const o = await call<Opened>("resume_session", { id });
  set({ workdirInput: o.workdir });
  showOpened(o);
}

export async function newChatIn(id: string) {
  const o = await call<Opened>("new_session", { project: id });
  set({ workdirInput: o.workdir });
  showOpened(o);
}

// A chat outside any project: choose the folder it works in, then start it there.
export async function newChatInFolder() {
  const dir = await call<string | null>("pick_folder", { start: get().workdirInput.trim() || null, title: "Folder for the new chat" }).catch(() => null);
  if (!dir) return;
  set({ workdirInput: dir });
  await newSession();
}

// `spoken`: the person said it out loud in talking mode, so the agent answers in a sentence or two of plain speech.
export async function send(spoken = false) {
  const s = get();
  const text = s.draft.trim();
  if (!text || s.busy || !s.worker) return;
  takeDraft();
  await sendText(text, spoken);
}

/** Empty the message box of the open chat, and forget its kept draft. */
export function takeDraft() {
  const s = get();
  set({ draft: "", suggestion: null });
  if (s.sessionId) dropDraft(s.sessionId);
}

// The commands the message box runs itself; they wait for the turn to end.
export const isCommand = (text: string) => text === "/undo" || text === "/compact" || text === "/fork";

// The queue the open chat's message box shows (store/queue.ts): one for each session, and one for a chat not yet
// started.
export const mainQueueKey = (s: { sessionId: string | null; worker: number }) => s.sessionId || `new:${s.worker}`;

/** Send `text` in the open chat: a new turn, or, while one runs, into it (the model reads it before its next call). */
export async function sendText(text: string, spoken = false) {
  const s = get();
  if (!text || !s.worker) return;
  if (isCommand(text)) {
    if (s.busy) return toast("Wait for the turn to finish, or press Stop, then use the command.");
    if (text === "/fork") return void forkCopy().catch(() => set({ draft: text }));
    return runCommand(text.slice(1) as "undo" | "compact");
  }
  const running = s.busy;
  addMessage("user", text);
  set((st) => ({ scrollDown: st.scrollDown + 1 }));
  if (!running) {
    setBusy(true);
    set({ waiting: activityLine(null) });
  }
  try {
    await invoke("send_message", { text, spoken });
  } catch (e) {
    if (!running) setBusy(false);
    addMessage("error", String(e));
  }
}

export async function runCommand(cmd: "undo" | "compact") {
  const s = get();
  if (s.busy || !s.worker) return;
  setBusy(true);
  try {
    await invoke(cmd);
  } catch (e) {
    setBusy(false);
    addMessage("error", String(e));
  }
}

export const interrupt = () => call("interrupt").catch(() => {});

// The message box's permission picker: this session's mode (Auto-approve, Approve all or Ask). Other sessions keep following
// Settings > Session > Permissions.
export async function setPermission(mode: Perm) {
  if (!get().worker) return;
  try {
    const perm = await invoke<string>("set_permission", { mode });
    set({ perm: asPerm(perm), permOwn: true });
  } catch (e) {
    addMessage("error", String(e));
  }
}

// ---- prompt suggestions ----------------------------------------------------------------------------------------------
// With Settings > Session > Prompt suggestions on, the backend sends a likely next message after each turn. It shows
// in the empty message box as its placeholder; Tab takes it, typing anything else ignores it.

function showSuggestion(text: string) {
  const s = get();
  if (s.busy || !s.worker || s.draft.trim() || !text) return;
  set({ suggestion: text });
}

export function takeSuggestion(): boolean {
  const s = get();
  if (!s.suggestion || s.draft) return false;
  set({ draft: s.suggestion, suggestion: null });
  return true;
}

export function setDraft(text: string) {
  set(text ? { draft: text, suggestion: null } : { draft: text });
}

// Puts text in the message box (a workbench's actions).
export function fillInput(text: string) {
  const s = get();
  if (!s.worker) return;
  set({ draft: text, suggestion: null, focusInput: s.focusInput + 1 });
}

// Adds `text` to the end of what is in the message box, with a space before it when needed (a workbench naming
// something for the agent, such as a Studio clip).
export function addToInput(text: string) {
  const s = get();
  if (!s.worker) return;
  const d = s.draft;
  set({ draft: d && !/\s$/.test(d) ? `${d} ${text} ` : `${d}${text} `, suggestion: null, focusInput: s.focusInput + 1 });
}

// ---- the session header's actions ------------------------------------------------------------------------------------

export async function rename(text: string) {
  const s = get();
  set({ renaming: false });
  const t = text.trim();
  if (!t || t === s.title || !s.sessionId) return;
  try {
    const title = await call<string>("rename_session", { id: s.sessionId, title: t });
    set({ title });
    void refreshSessions();
  } catch {
    // call() showed the error
  }
}

export async function togglePin() {
  const s = get();
  if (!s.sessionId) return;
  const pinned = !s.pinned;
  await call("pin_session", { id: s.sessionId, pinned });
  set({ pinned });
  toast(pinned ? "Pinned. The chat stays at the top of the sessions list." : "Unpinned the chat.");
  void refreshSessions();
}

export async function toggleArchive() {
  const s = get();
  if (!s.sessionId) return;
  const archived = !s.archived;
  await call("archive_session", { id: s.sessionId, archived });
  set({ archived });
  toast(archived ? "Archived the chat. It stays open here; find it again under Archived in the sidebar." : "Brought the chat back.");
  void refreshSessions();
}

export async function deleteOpenSession() {
  const s = get();
  if (!s.sessionId) return;
  const title = s.title || s.sessionId;
  const text =
    "The chat, its transcript and its undo history are deleted from this computer for good. Files the agent changed in the working folder stay as they are.";
  if (!(await ask(`Delete “${title}”?`, text, "Delete"))) return;
  const id = s.sessionId;
  const bot = botOf(id, s.projectId);
  await call("delete_session", { id });
  dropDraft(id);
  closeDeleted();
  toast(`Deleted “${title}”.`);
  await afterDelete([id]);
  // Carry on in a new chat in the same place, as after closing a tab. A bot has one chat: it starts a new one.
  const project = s.projectId;
  if (bot) await openBot(bot);
  else if (project && byId(project)) await newChatIn(project);
  else if (get().workdirInput.trim()) await newSession();
}

// The bot whose one chat `session` is, if it is one.
function botOf(session: string, project: string | null): string | null {
  const bot = get().bots.find((b) => b.chat === session)?.id;
  return bot ?? (project && byId(project)?.kind === "bot" ? project : null);
}

// Chats were deleted: the lists are read again, and what still pointed at them lets go (a bot's chat, a chat open in
// the side panel).
async function afterDelete(ids: string[]) {
  if (!ids.length) return;
  void refreshSessions();
  if (get().bots.some((b) => !!b.chat && ids.includes(b.chat))) await refreshProjects();
  void refreshNotifications();
  await (await import("./workbench")).forgetChats(ids);
}

export async function archiveRow(r: SessionRow) {
  await call("archive_session", { id: r.id, archived: !r.archived });
  toast(r.archived ? "Brought the chat back." : "Archived the chat.");
  void refreshSessions();
}

// ---- transcript view -------------------------------------------------------------------------------------------------

// The session menu and Ctrl+O: a transcript view for the open session, kept for it. With no session open, Ctrl+O
// changes the default (Settings > Session) instead.
export async function chooseSessionView(d: Detail) {
  set({ own: d });
  toast(`Transcript view for this session: ${cap(d)}`, 1600);
  const id = get().sessionId;
  if (!id) return; // kept once the session is saved (see the "session" event)
  try {
    await invoke("set_session_view", { id, view: d });
  } catch (e) {
    toast(`Couldn't keep the transcript view: ${e}`, 6000);
  }
}

export async function chooseDetail(d: Detail) {
  if (get().worker) return chooseSessionView(d);
  setUi({ view: { ...useUi.getState().view, transcript: d } });
  toast(`Transcript view: ${cap(d)}`, 1600);
}

export function cycleDetail() {
  const d = currentDetail();
  void chooseDetail(DETAILS[(DETAILS.indexOf(d) + 1) % DETAILS.length]);
}

// ---- settings ------------------------------------------------------------------------------------------------------

/** An MCP server's connection changed: show it in the project's settings (which reload when `info` changes), and
 * tell the person when one is lost for good or comes back. */
function mcpHealth(h: McpHealth) {
  const info = get().info;
  const before = info?.mcp?.find((m) => m.name === h.server)?.connection?.state;
  if (info) set({ info: { ...info, mcp: (info.mcp || []).map((m) => (m.name === h.server ? { ...m, connection: h } : m)) } });
  if (h.state === "disconnected" && before !== "disconnected") {
    toast(`Lost the MCP server ${h.server}. Retry it in the project's settings.`, 10000);
    void notify("MCP server disconnected", `${h.server} stopped answering and didn't come back after ${MCP_RETRIES} tries.`);
  } else if (h.state === "connected" && before === "disconnected") {
    toast(`Reconnected to ${h.server}.`);
  }
}

/** How many times Leeway tries to reach a lost server before it gives up (leeway_mcp::link::RETRIES). */
export const MCP_RETRIES = 3;

export async function refreshInfo() {
  try {
    set({ info: await invoke<AppInfo>("get_app_info") });
  } catch {
    // keep what we have
  }
}

// Keep the key to saved keys and sign-ins in the keychain or in a file.
export async function chooseKeyStore(mode: "keychain" | "file"): Promise<void> {
  set({ info: await invoke<AppInfo>("use_key_store", { mode }) });
}

// The mode new sessions start in, from saved settings (those from before the modes: ask, or else Auto).
export const settingsPerm = (s: { permissions?: string | null; approve_tools?: boolean }): Perm =>
  s.permissions ? asPerm(s.permissions) : s.approve_tools ? "ask" : "auto";

export async function saveSettings(settings: Settings, keys: Record<string, string>): Promise<void> {
  const info = await invoke<AppInfo>("save_settings", { settings, keys });
  set((s) => ({ info, perm: s.permOwn ? s.perm : settingsPerm(info.settings) }));
  if (!info.settings.session?.suggestions) set({ suggestion: null });
  void refreshSessions(); // archiving may have taken some off the list
  void refreshSpend(); // the header follows new spend limits at once
}

// The open session's cost against the spend limits in force now (after the limits change, or when it opens).
export async function refreshSpend() {
  if (!get().worker) return;
  try {
    set({ spend: await invoke<SpendReport>("session_spend") });
  } catch {
    /* no session open */
  }
}

// The rail button: System, Light, Dark in turn, kept straight away.
export function setTheme(theme: Theme) {
  setUi({ look: { ...useUi.getState().look, theme } });
}

export function cycleTheme() {
  const order: Theme[] = ["system", "light", "dark"];
  const now = useUi.getState().look.theme;
  setTheme(order[(order.indexOf(now) + 1) % order.length]);
}

export async function openSettings(pane: SettingsPane = "model") {
  await refreshInfo();
  set({ settings: pane });
}

// ---- sessions and projects -------------------------------------------------------------------------------------------

// ---- chat status ----------------------------------------------------------------------------------------------------
// Each chat's row shows a spinner while a turn runs in it and a green dot when a turn ended since the person last had
// it open. Running is read from the sessions' folders, so runs this window didn't start (a scheduled run, another
// window, the terminal app) show too; when the set changes, the lists are read again for their news. Seen is kept by
// the backend in the session's folder, so it lasts across restarts.

export type ChatStatus = "running" | "unseen" | null;

export function chatStatus(row: SessionRow, s: AppState = get()): ChatStatus {
  const open = s.sessionId === row.id;
  if (row.running || s.running.includes(row.id) || (open && s.busy)) return "running";
  if (row.unseen && !(open && !s.page)) return "unseen";
  return null;
}

export const useChatStatus = (row: SessionRow) => useApp((s) => chatStatus(row, s));

// The person has the chat open now: its news is seen.
export async function markSeen(id: string) {
  const clear = (rows: SessionRow[]) => (rows.some((r) => r.id === id && r.unseen) ? rows.map((r) => (r.id === id ? { ...r, unseen: false } : r)) : rows);
  set((s) => ({ chats: clear(s.chats), sessions: clear(s.sessions) }));
  sessionRead(id); // its notifications too, at once on the bell
  await invoke("mark_seen", { id }).catch(() => {});
  void refreshNotifications();
}

// Mark the open chat seen when it is on screen (not under a page, and the window not hidden).
function seenIfViewing(): Promise<void> {
  const s = get();
  if (!s.sessionId || s.page || document.visibilityState === "hidden") return Promise.resolve();
  return markSeen(s.sessionId);
}

let runningKey = "";

async function pollRunning() {
  if (document.visibilityState === "hidden") return;
  const ids = await invoke<string[]>("running_sessions").catch(() => null);
  if (!ids) return;
  const key = [...ids].sort().join(" ");
  if (key === runningKey) return;
  runningKey = key;
  set({ running: ids });
  // A run started or ended somewhere: read the lists again, for their news.
  void refreshSessions();
}

// Look every few seconds which sessions are running, and when the window comes back, whether the open chat had news.
function watchRunning() {
  void pollRunning();
  setInterval(() => void pollRunning(), 3000);
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState !== "visible") return;
    void seenIfViewing();
    void pollRunning();
  });
}

export async function refreshSessions() {
  const s = get();
  const workdir = s.workdirInput.trim();
  const query = { workdir: s.allFolders || !workdir ? null : workdir, include_archived: s.archivedOnly, limit: 200 };
  let rows = await invoke<SessionRow[]>("list_sessions", query).catch(() => [] as SessionRow[]);
  if (s.archivedOnly) rows = rows.filter((r) => r.archived);
  const open = rows.find((r) => r.id === get().sessionId);
  set({ sessions: rows });
  if (open) {
    set((st) => ({ pinned: !!open.pinned, archived: !!open.archived, title: st.renaming ? st.title : open.title || open.id }));
  }
  void refreshProjects();
}

export async function refreshProjects() {
  const [list, listed, sections, bots] = await Promise.all([
    invoke<Project[]>("list_projects").catch(() => get().projects),
    invoke<SessionRow[]>("list_sessions", { include_archived: true, limit: 5000 }).catch(() => null),
    invoke<Section[]>("list_sections").catch(() => get().sections),
    invoke<Bot[]>("list_bots").catch(() => get().bots),
  ]);
  if (listed && listed.length < 5000) void keepDraftsOf(listed.map((r) => r.id));
  const chats = listed || get().chats;
  set((s) => {
    // A project page whose project is gone goes back to all projects.
    const page = s.page?.kind === "project" && !list.some((p) => p.id === (s.page as { id: string }).id) ? { kind: "all" as const } : s.page;
    return { projects: list, bots, chats, sections, page };
  });
}

export function setWorkdirInput(v: string) {
  set({ workdirInput: v });
}

export async function pickWorkdir() {
  const dir = await call<string | null>("pick_folder", { start: get().workdirInput.trim() || null });
  if (dir) {
    set({ workdirInput: dir });
    void refreshSessions();
  }
}

export function setSessionFilter(patch: Partial<Pick<AppState, "allFolders" | "archivedOnly">>) {
  set(patch);
  void refreshSessions();
}

export async function updateProject(p: Project, edit: Partial<Project>) {
  await call("update_project", { id: p.id, edit });
  await refreshProjects();
}

export async function setProjectArchived(p: Project, archived: boolean) {
  await updateProject(p, { archived });
  toast(archived ? `Archived ${p.name}. Find it under Archived on the projects page.` : `${p.name} is back with the active projects.`);
}

export async function archiveProjectChats(p: Project) {
  const n = await call<number>("archive_project_chats", { id: p.id });
  toast(n ? `Archived ${plural(n, "chat", "chats")} in ${p.name}.` : `${p.name} has no chats to archive.`);
  void refreshSessions();
}

// ---- bots ----------------------------------------------------------------------------------------------------------

// Projects as listed for projects: bots have their own page and sidebar section.
export const plainProjects = (list: Project[]) => list.filter((p) => p.kind !== "bot");

// A bot's chat: its newest one, or a new one in its home folder when it has none.
// A bot has one chat: open it. The backend makes it, and starts the bot's greeting, when the bot has none yet.
export async function openBot(id: string) {
  const chat = await call<string>("bot_chat", { id });
  if (!chat) return;
  if (!get().bots.some((b) => b.id === id && b.chat === chat)) await refreshProjects();
  await resume(chat);
  // Its side panel opens on the bot's tasks, grouped by where they stand.
  (await import("./workbench")).showBotTab();
}

// Make bot `id` the primary one: the bot the shortcut and the menu bar talk to. The others stop being it.
// Asks first when another bot is primary now, naming both.
export async function setPrimaryBot(id: string) {
  const bots = get().bots;
  const next = bots.find((b) => b.id === id);
  const now = bots.find((b) => b.primary);
  if (!next || next.primary) return;
  if (now && !(await ask(`Make ${next.name} the primary bot?`, `${now.name} is the primary bot now. ${next.name} takes its place.`, "Make primary", true))) return;
  try {
    await call("update_bot", { id, primary: true });
  } finally {
    await refreshProjects();
  }
}

// When the primary bot goes, the first of the others made becomes it; the question says which.
export async function removeBot(b: Bot) {
  const next = b.primary ? get().bots.find((o) => o.id !== b.id) : undefined;
  const text = `The bot and its routines leave the list. Its home folder, memory and chats stay on this computer.${next ? ` ${next.name} becomes the primary bot.` : ""}`;
  if (!(await ask(`Remove ${b.name}?`, text, "Remove"))) return;
  await call("remove_bot", { id: b.id });
  const page = get().page;
  if (page?.kind === "bot" && page.id === b.id) set({ page: { kind: "bots" } });
  toast(`Removed ${b.name}.`);
  void refreshSessions();
}

export async function removeProject(p: Project) {
  const kept = p.chats + p.archived_chats;
  const text = kept
    ? `The project leaves the list. Its ${plural(kept, "chat stays", "chats stay")} on this computer, as ${kept === 1 ? "a session" : "sessions"} without a project. No files are touched.`
    : "The project leaves the list. No files are touched.";
  if (!(await ask(`Remove ${p.name}?`, text, "Remove"))) return;
  await call("remove_project", { id: p.id });
  const page = get().page;
  if (page?.kind === "project" && page.id === p.id) set({ page: { kind: "all" } });
  toast(`Removed ${p.name}.`);
  void refreshSessions();
}

// ---- sections and the sidebar's groups -----------------------------------------------------------------------------

export function toggleCollapsed(key: string, open?: boolean) {
  set((s) => {
    const collapsed = { ...s.collapsed, [key]: open === undefined ? !s.collapsed[key] : !open };
    if (!collapsed[key]) delete collapsed[key];
    save(COLLAPSED, collapsed);
    return { collapsed };
  });
}

// A new section, at the end of the list; from a project's menu, the project moves into it. False when it failed.
export async function createSection(name: string, project: string | null = null): Promise<boolean> {
  if (!name.trim()) return false;
  try {
    const s = await call<Section>("create_section", { name: name.trim() });
    await refreshProjects();
    const p = project ? get().projects.find((x) => x.id === project) : null;
    if (p) await setProjectSection(p, s.id);
    return true;
  } catch {
    // call() showed the error
    return false;
  }
}

export async function renameSection(s: Section, name: string) {
  set({ editing: null });
  if (!name.trim() || name.trim() === s.name) return;
  try {
    await call("rename_section", { id: s.id, name });
    await refreshProjects();
  } catch {
    // shown
  }
}

export async function moveSection(s: Section, to: number) {
  await call("move_section", { id: s.id, to: Math.max(0, to) });
  await refreshProjects();
}

export async function removeSection(s: Section) {
  const n = get().projects.filter((p) => p.section === s.id).length;
  const text = n
    ? `The section leaves the sidebar. Its ${plural(n, "project stays", "projects stay")}, listed under Projects. No chats or files are touched.`
    : "The section leaves the sidebar. No chats or files are touched.";
  if (!(await ask(`Remove the section ${s.name}?`, text, "Remove"))) return;
  await call("remove_section", { id: s.id });
  toast(`Removed the section ${s.name}.`);
  await refreshProjects();
}

// File a project under a section, or under none.
export async function setProjectSection(p: Project, section: string | null) {
  if ((p.section || null) === section) return;
  await updateProject(p, { section });
  const name = get().sections.find((s) => s.id === section)?.name;
  toast(name ? `Moved ${p.name} to ${name}.` : `${p.name} is in no section now.`, 2200);
}

// ---- one chat's ⋯ menu, and many chats at once --------------------------------------------------------------------

export async function renameRow(r: SessionRow, text: string) {
  set({ editing: null });
  const t = text.trim();
  if (!t || t === (r.title || r.id)) return;
  try {
    const title = await call<string>("rename_session", { id: r.id, title: t });
    if (r.id === get().sessionId) set({ title });
    void refreshSessions();
  } catch {
    // shown
  }
}

export async function pinRow(r: SessionRow) {
  await call("pin_session", { id: r.id, pinned: !r.pinned });
  if (r.id === get().sessionId) set({ pinned: !r.pinned });
  toast(r.pinned ? "Unpinned the chat." : "Pinned. The chat is listed under Pinned at the top of the sidebar.", 2200);
  void refreshSessions();
}

// The open session was deleted: nothing is open any more (the page in the main column stays).
function closeDeleted() {
  resetStream();
  set({ sessionId: null, worker: 0, items: [], title: null, projectId: null, busy: false, waiting: null, activity: null, spend: null });
}

export async function deleteRow(r: SessionRow) {
  if (r.id === get().sessionId && !get().page) return deleteOpenSession();
  const title = r.title || r.id;
  const text = "The chat, its transcript and its undo history are deleted from this computer for good. Files the agent changed stay as they are.";
  if (!(await ask(`Delete “${title}”?`, text, "Delete"))) return;
  await call("delete_session", { id: r.id });
  dropDraft(r.id);
  if (r.id === get().sessionId) closeDeleted();
  toast(`Deleted “${title}”.`);
  await afterDelete([r.id]);
}

export async function archiveChats(ids: string[], archived: boolean) {
  if (!ids.length) return 0;
  const n = await call<number>("archive_sessions", { ids, archived });
  if (ids.includes(get().sessionId || "")) set({ archived });
  toast(archived ? `Archived ${plural(n, "chat", "chats")}.` : `Brought back ${plural(n, "chat", "chats")}.`, 2200);
  void refreshSessions();
  return n;
}

// Delete chats for good, after asking. Returns the ids that were deleted.
export async function deleteChats(ids: string[]): Promise<string[]> {
  if (!ids.length) return [];
  const text = `${plural(ids.length, "chat", "chats")}, with ${ids.length === 1 ? "its transcript and undo history, is" : "their transcripts and undo histories, are"} deleted from this computer for good. Files the agent changed stay as they are.`;
  if (!(await ask(`Delete ${plural(ids.length, "chat", "chats")}?`, text, "Delete"))) return [];
  const out = await call<Deleted>("delete_sessions", { ids });
  out.deleted.forEach(dropDraft);
  if (out.deleted.includes(get().sessionId || "")) closeDeleted();
  if (out.failed.length) toast(`Deleted ${out.deleted.length}; ${out.failed.length} couldn't be: ${out.failed[0][1]}`, 6000);
  else toast(`Deleted ${plural(out.deleted.length, "chat", "chats")}.`);
  await afterDelete(out.deleted);
  return out.deleted;
}

// ---- pages ---------------------------------------------------------------------------------------------------------

export function showPage(page: Page | null) {
  const s = get();
  if (page?.kind === "project" && !(s.page?.kind === "project" && s.page.id === page.id)) set({ showArchivedChats: false });
  set({ page });
  if (page?.kind === "bookmarks") void loadBookmarks();
  if (!page) void seenIfViewing();
}

// The rail's Projects, Bots and Scheduled buttons (and Bookmarks from the bar): the page, or back to the session
// from it.
export function railPage(kind: "all" | "bots" | "bookmarks" | "scheduled") {
  const s = get();
  if (s.page?.kind === kind && s.worker) return showPage(null);
  showPage({ kind } as Page);
}

// The rail's Conversations button: the chat with the list of conversations beside it. On the chat it shows or hides
// the list; from a page it goes back to the chat with the list open. The list shows only beside the chat.
export function railConversations() {
  const s = get();
  if (s.page) {
    showPage(null);
    set({ sidebarOpen: true });
  } else set({ sidebarOpen: !s.sidebarOpen });
}

// ---- reply actions and bookmarks -----------------------------------------------------------------------------------

export async function loadBookmarks() {
  try {
    set({ bookmarks: await invoke<Bookmark[]>("list_bookmarks"), bookmarksLoaded: true });
  } catch {
    // keep the old list
  }
}

export const bookmarkId = (bookmarks: Bookmark[], sessionId: string | null, key: string) =>
  bookmarks.find((b) => b.session_id === sessionId && b.reply_key === key)?.id;

// `session` is the conversation the reply is in: the open one, or one in a side panel tab.
export async function toggleBookmark(text: string, turn: number, message: string, session = get().sessionId) {
  const s = get();
  const id = bookmarkId(s.bookmarks, session, replyKey(text));
  if (id) {
    await call("remove_bookmark", { id });
    toast("Bookmark removed.", 2000);
  } else {
    await call("add_bookmark", { session_id: session, turn, text, message });
    toast("Bookmarked. Find it under the bookmark button beside the session title.", 3000);
  }
  await loadBookmarks();
}

export async function removeBookmark(id: string) {
  await call("remove_bookmark", { id });
  await loadBookmarks();
}

export async function forkAt(text: string, turn: number, side?: { session: string; busy: boolean }) {
  const s = get();
  if (side ? side.busy : s.busy) return toast("Wait for the turn to finish, or press Stop, then fork.");
  const o = await call<Opened>("fork_session", { session_id: side ? side.session : s.sessionId, turn, reply_key: replyKey(text) });
  set({ workdirInput: o.workdir });
  showOpened(o);
  toast("Forked into a new session that ends at that reply. The original is unchanged.", 5000);
}

// Fork just before one of the person's messages (`message` counts them from 0) and put it back in the box, to send it
// again, changed. The original session is left as it was.
// Send one of your earlier messages again, changed. `id` is its item in the chat, `message` its number (from 0) and
// `text` what it said.
// Fork: a new session that ends just before the message, and the new text sent there; the original is unchanged.
export async function editInFork(text: string, message: number, newText: string, side?: { session: string; busy: boolean }) {
  const s = get();
  if (side ? side.busy : s.busy) return toast("Wait for the turn to finish, or press Stop, then edit.");
  const o = await call<Opened>("fork_before_message", { session_id: side ? side.session : s.sessionId, message, text });
  set({ workdirInput: o.workdir });
  showOpened(o);
  set({ draft: newText, suggestion: null });
  await send();
}

// Edit in place: this session goes back to just before the message (it and everything after it are dropped, the
// files the agent changed since put back where the undo history has them), and the new text is sent here.
export async function editInPlace(id: number, text: string, message: number, newText: string) {
  const s = get();
  if (s.busy || !s.worker) return toast("Wait for the turn to finish, or press Stop, then edit.");
  const at = s.items.findIndex((it) => it.id === id);
  if (at < 0) return;
  resetStream();
  set({ items: s.items.slice(0, at), suggestion: null });
  addMessage("user", newText);
  set((st) => ({ scrollDown: st.scrollDown + 1 }));
  setBusy(true);
  set({ waiting: activityLine(null) });
  try {
    await invoke("edit_message", { message, text, new_text: newText });
  } catch (e) {
    // Nothing was sent: the chat is as it was.
    setBusy(false);
    set({ items: s.items });
    addMessage("error", String(e));
  }
}

// The /fork command: go on in a copy of the whole conversation.
export async function forkCopy() {
  const s = get();
  if (!s.sessionId) return toast("Send a message first: there is nothing to fork yet.");
  if (s.busy) return toast("Wait for the turn to finish, or press Stop, then fork.");
  const o = await call<Opened>("fork_copy", { session_id: s.sessionId });
  set({ workdirInput: o.workdir });
  showOpened(o);
  toast("You are in a copy of the session now. The original is unchanged.", 5000);
}

// Open the bookmark's session and bring its reply into view (the transcript finds it and flashes it).
export async function openBookmark(b: Bookmark) {
  const s = get();
  if (s.sessionId === b.session_id && s.worker) showPage(null);
  else {
    try {
      await resume(b.session_id);
    } catch {
      return;
    }
  }
  set({ flash: { key: b.reply_key, turn: b.turn, nonce: Date.now() } });
}

// ---- the panels on the right ----------------------------------------------------------------------------------------

export async function refreshActivity() {
  if (!get().worker) return;
  try {
    const a = await invoke<Activity | null>("session_activity");
    if (a) set({ activity: a });
  } catch {
    // no session is open
  }
}

export function setRightPanel(right: RightPanel | null, keep = true) {
  // Closing a maximised panel brings the chat back, and the panel opens at its own width next time.
  if (!right && get().panelMaximized) setPanelMaximized(false);
  set({ right });
  if (keep) save(RIGHT, right);
}

// The activity drawer slides over the chat. It is only shown once the session exists, so until then the shortcut
// does nothing.
export const toggleActivity = () => {
  if (!get().sessionId) return;
  const open = !get().activityOpen;
  set({ activityOpen: open });
  if (open) void refreshActivity();
};
export const closeActivity = () => set({ activityOpen: false });
export function setPanelMaximized(on: boolean) {
  set({ panelMaximized: on });
  save(MAXIMIZED, on);
}
export const togglePanelMaximized = () => setPanelMaximized(!get().panelMaximized);
export const toggleWorkbench = () => setRightPanel(get().right === "workbench" ? null : "workbench");
export const toggleSidebar = () => set((s) => ({ sidebarOpen: !s.sidebarOpen }));

// ---- start ---------------------------------------------------------------------------------------------------------

export async function start() {
  onUnauthorized(() => toast("This page needs the address leeway serve printed (it carries the key).", 15000));
  await listen(onEvent);
  const info = await call<AppInfo>("get_app_info");
  set({ info, workdirInput: info.settings.last_workdir || "" });
  // Where the browser's Chrome download stands comes with the app's info, and as events after that.
  setBrowserInfo(info.browser);
  useApp.subscribe((st, prev) => {
    if (st.info !== prev.info) setBrowserInfo(st.info?.browser);
  });
  // The look and view an older version kept in desktop.json become the window's own, once.
  takeOldChoices(info);
  applyUi();
  if (WEB) document.title = "Leeway (web)";
  void refreshSessions();
  watchRunning();
  watchWaiting();
  watchNotifications();
  void loadBookmarks();
  void loadTerminals();
  void refreshSchedules();
  const noKey = !info.chatgpt?.signed_in && !info.providers.some((p) => p.key !== "missing" || !!p.key_command);
  if (noKey) addMessage("note", "No API key found. Open Settings to choose a provider and add a key, or sign in with ChatGPT.");
}
