// The open chat: opening one, its model, what the person sends, the message box, and the session header's actions.

import { asPerm, type Perm } from "@/lib/permissions";
import { draftOf, dropDraft, flushDraft, keepDraft } from "@/lib/drafts";
import { invoke } from "../../lib/transport";
import { toast } from "../toast";
import { threadsChanged } from "../threads";
import { refreshNotifications } from "../notifications";
import { activityLine, toolActivity } from "../../lib/activity";
import type { Opened } from "../../lib/types";
import { openBot } from "./bots";
import { spaceById } from "./spaces";
import { call, ask, removeWorktree } from "./helpers";
import { showPage, refreshActivity, navigationForProject } from "./layout";
import { byId, refreshProjects, toggleCollapsed } from "./projects";
import { forkCopy } from "./replies";
import { markSeen, refreshSessions, closeDeleted } from "./sessions";
import { refreshSpend } from "./settings";
import { invalidateSessionModels } from "./sessionModels";
import { type ToolItem, useApp } from "./state";
import {
  patchItem,
  addMessage,
  addTool,
  renderHistory,
  latestTools,
  restoreResponseScope,
  stream,
  resetStream,
  setBusy,
} from "./transcript";

const set = useApp.setState;
const get = useApp.getState;

// ---- the open session ----------------------------------------------------------------------------------------------

let permissionVersion = 0;
export function showPermission(mode: unknown, own: boolean) {
  permissionVersion++;
  set({ perm: asPerm(mode), permOwn: own });
}

export function showOpened(o: Opened) {
  permissionVersion++;
  invalidateSessionModels();
  resetStream();
  // Another chat brings back its own unsent message; the same chat opened again keeps what is in the box.
  const same = !!o.session_id && o.session_id === get().sessionId;
  set((s) => ({
    ...(same ? {} : { draft: "" }),
    page: null,
    navigation: navigationForProject(s, o.project, o.space, true),
    suggestion: null,
    worker: o.worker,
    sessionId: o.session_id || null,
    projectId: o.project || null,
    spaceId: o.space || null,
    workdir: o.workdir,
    pinned: !!o.pinned,
    archived: !!o.archived,
    renaming: false,
    own: o.view || null,
    title: o.title || o.session_id || "New session",
    parent: o.forked_from || null,
    branch: o.branch || null,
    threadOf: o.thread_of || null,
    plan: o.plan?.steps.length ? o.plan : null,
    models: o.models || [],
    modelsLoading: false,
    modelsError: false,
    perm: asPerm(o.permission),
    permOwn: o.permission_own ?? false,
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
  restoreResponseScope(!!o.busy, o.doing?.response_turn);
  // A thread still at work in the background, waiting on a question: the question shows under its tool's card.
  const activeName = o.asking?.tool ?? (o.busy ? o.doing?.tool : undefined);
  const activeCallId = o.asking?.call_id || o.doing?.call_id || undefined;
  if (activeName) {
    // Never bind an approval to another queued call just because it has the same tool name.
    const pending = latestTools().filter(
      (it) =>
        it.name === activeName &&
        it.outcome === "unknown" &&
        it.output == null &&
        (!activeCallId || it.callId === activeCallId),
    );
    if (pending.length === 1) {
      stream.openTool = pending[0].id;
      patchItem(pending[0].id, { done: false, outcome: undefined, waiting: !!o.asking } as Partial<ToolItem>);
    } else if (!o.asking && o.busy && o.doing?.tool) {
      // The request can start after the last saved history. Keep its actual doing metadata as a live record;
      // a later completed result will update it, not a same-ID completed record from an older response.
      stream.openTool = addTool(o.doing.tool, o.doing.args ?? {}, undefined, false, undefined, activeCallId);
    }
  }
  if (o.asking) {
    if (!stream.openTool)
      stream.openTool = addTool(o.asking.tool, o.asking.args, undefined, false, undefined, activeCallId);
    patchItem(stream.openTool, {
      args: o.asking.args,
      approvalId: o.asking.approval_id || undefined,
      waiting: true,
      reason: o.asking.reason || null,
    } as Partial<ToolItem>);
    stream.beforeAsk = toolActivity(o.asking.tool, o.asking.args);
    set({ waiting: "Waiting for your answer" });
  } else if (o.busy) set({ waiting: activityLine(o.doing) });
  if (o.session_id) void markSeen(o.session_id).finally(refreshSessions);
  else void refreshSessions();
  void refreshActivity();
  void refreshSpend();
  threadsChanged();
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

const openListeners = new Set<(o: Opened) => void>();
export function onSessionOpened(fn: (o: Opened) => void) {
  openListeners.add(fn);
  return () => void openListeners.delete(fn);
}

// The model this session's next message goes to. The list comes with the opened session.
export function showModel(provider: string, model: string) {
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
  if (id === s.sessionId && s.worker) {
    set({ navigation: navigationForProject(s, s.projectId, s.spaceId, true) });
    return showPage(null);
  }
  const o = await call<Opened>("resume_session", { id });
  set({ workdirInput: o.workdir });
  showOpened(o);
}

/** Open the Space's designated Coordinator conversation, creating its durable session only if needed. */
export async function openSpacePrimary(id: string) {
  const s = get();
  const primary = spaceById(id)?.primary_session_id;
  // Like resume(), navigating back to the open conversation must preserve its live
  // worker, especially the person's session-only permission mode and unsent draft.
  if (primary && primary === s.sessionId && s.spaceId === id && s.worker) {
    set({ sidebarOpen: true, navigation: "spaces" });
    showPage(null);
  } else {
    const o = await call<Opened>("open_space_primary", { id });
    set({ workdirInput: o.workdir, sidebarOpen: true, navigation: "spaces" });
    showOpened(o);
  }
  if (get().collapsed[`space:${id}`]) toggleCollapsed(`space:${id}`, true);
}

export async function newChatIn(id: string) {
  const o = await call<Opened>("new_session", { project: id });
  set({ workdirInput: o.workdir });
  showOpened(o);
}

export async function newChatInSpace(id: string) {
  const o = await call<Opened>("new_session", { space: id });
  set({ workdirInput: o.workdir, navigation: "spaces", sidebarOpen: true });
  showOpened(o);
}

// A chat outside any project: choose the folder it works in, then start it there.
export async function newChatInFolder() {
  const dir = await call<string | null>("pick_folder", {
    start: get().workdirInput.trim() || null,
    title: "Folder for the new chat",
  }).catch(() => null);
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
  const worker = get().worker;
  const version = permissionVersion;
  if (!worker) return;
  try {
    const perm = await invoke<string>("set_permission", { mode });
    // Old hosts may not emit a mode event; newer ones do. Never let a late reply
    // replace a newer policy update, or a conversation opened in the meantime.
    if (get().worker === worker && permissionVersion === version) showPermission(perm, true);
  } catch (e) {
    if (get().worker === worker) addMessage("error", String(e));
  }
}

// ---- prompt suggestions ----------------------------------------------------------------------------------------------
// With Settings > Session > Prompt suggestions on, the backend sends a likely next message after each turn. It shows
// in the empty message box as its placeholder; Tab takes it, typing anything else ignores it.

export function showSuggestion(text: string) {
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
  set({
    draft: d && !/\s$/.test(d) ? `${d} ${text} ` : `${d}${text} `,
    suggestion: null,
    focusInput: s.focusInput + 1,
  });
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
  toast(
    archived
      ? "Archived the chat. It stays open here; find it again under Archived in the sidebar."
      : "Brought the chat back.",
  );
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
  const remove_worktree = await removeWorktree(id);
  await call("delete_session", { id, remove_worktree });
  dropDraft(id);
  closeDeleted();
  toast(`Deleted “${title}”.`);
  await afterDelete([id]);
  // Carry on in a new chat in the same place, as after closing a tab. A bot has one chat: it starts a new one.
  const project = s.projectId;
  if (bot) await openBot(bot);
  else if (s.spaceId && spaceById(s.spaceId)) await newChatInSpace(s.spaceId);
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
export async function afterDelete(ids: string[]) {
  if (!ids.length) return;
  void refreshSessions();
  if (get().bots.some((b) => !!b.chat && ids.includes(b.chat))) await refreshProjects();
  void refreshNotifications();
  await (await import("../workbench")).forgetChats(ids);
}
