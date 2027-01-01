// The chats in the sidebar: their status, reading the lists again, the folder filter, and one chat's or many chats'
// menu actions.

import { dropDraft } from "@/lib/drafts";
import { invoke } from "../../lib/transport";
import { toast } from "../toast";
import { refreshNotifications, sessionRead } from "../notifications";
import { plural } from "../../lib/format";
import type { Deleted, SessionRow } from "../../lib/types";
import { deleteOpenSession, afterDelete } from "./chat";
import { call, ask, removeWorktree } from "./helpers";
import { refreshProjects } from "./projects";
import { type AppState, useApp } from "./state";
import { resetStream } from "./transcript";

const set = useApp.setState;
const get = useApp.getState;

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
  const clear = (rows: SessionRow[]) =>
    rows.some((r) => r.id === id && r.unseen) ? rows.map((r) => (r.id === id ? { ...r, unseen: false } : r)) : rows;
  set((s) => ({ chats: clear(s.chats), sessions: clear(s.sessions) }));
  sessionRead(id); // its notifications too, at once on the bell
  await invoke("mark_seen", { id }).catch(() => {});
  void refreshNotifications();
}

// Mark the open chat seen when it is on screen (not under a page, and the window not hidden).
export function seenIfViewing(): Promise<void> {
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
export function watchRunning() {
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
    set((st) => ({
      pinned: !!open.pinned,
      archived: !!open.archived,
      title: st.renaming ? st.title : open.title || open.id,
    }));
  }
  void refreshProjects();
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

export async function archiveRow(r: SessionRow) {
  await call("archive_session", { id: r.id, archived: !r.archived });
  toast(r.archived ? "Brought the chat back." : "Archived the chat.");
  void refreshSessions();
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
export function closeDeleted() {
  resetStream();
  set({
    sessionId: null,
    worker: 0,
    items: [],
    title: null,
    projectId: null,
    spaceId: null,
    busy: false,
    waiting: null,
    activity: null,
    spend: null,
  });
}

export async function deleteRow(r: SessionRow) {
  if (r.id === get().sessionId && !get().page) return deleteOpenSession();
  const title = r.title || r.id;
  const text =
    "The chat, its transcript and its undo history are deleted from this computer for good. Files the agent changed stay as they are.";
  if (!(await ask(`Delete “${title}”?`, text, "Delete"))) return;
  const remove_worktree = await removeWorktree(r.id);
  await call("delete_session", { id: r.id, remove_worktree });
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
  if (out.failed.length)
    toast(`Deleted ${out.deleted.length}; ${out.failed.length} couldn't be: ${out.failed[0][1]}`, 6000);
  else toast(`Deleted ${plural(out.deleted.length, "chat", "chats")}.`);
  await afterDelete(out.deleted);
  return out.deleted;
}
