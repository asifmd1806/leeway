// Threads in the window: the open session's threads (the header's threads list), the session that started it when it
// is a thread, each bot's threads (listed under the bot in the sidebar), and every tool call waiting on the person (the rail's and the header's "waiting on you" count), with a
// system notification for each new one. The backend keeps all of it in the sessions' folders (see
// Backend::session_threads and Backend::waiting_on_you); this reads it again when the sessions say something changed,
// and every few seconds for what other windows and scheduled runs do.

import { create } from "zustand";
import { invoke, WEB } from "@/lib/transport";
import type { ForkParent, SessionThreads, ThreadInfo, WaitingItem } from "@/lib/types";
import { resume, showPage, useApp } from "./app";
import { toast } from "./toast";

interface Threads {
  threads: ThreadInfo[]; // the open session's threads, oldest first
  of: ForkParent | null; // the session that started the open one, for a thread
  waiting: WaitingItem[]; // every tool call waiting on the person, oldest first
  bots: Record<string, ThreadInfo[]>; // each bot chat's threads (its own work and its routine runs), by the chat's id
}

export const useThreads = create<Threads>(() => ({ threads: [], of: null, waiting: [], bots: {} }));
const set = useThreads.setState;
const get = useThreads.getState;

export async function refreshThreads() {
  const id = useApp.getState().sessionId;
  if (!id) return set({ threads: [], of: null });
  const r = await invoke<SessionThreads>("session_threads", { id }).catch(() => null);
  if (r && useApp.getState().sessionId === id) set({ threads: r.threads, of: r.parent || null });
}

// Each bot's threads, for the sidebar. A bot has one chat, so what it did shows as the threads of that chat.
export async function refreshBotThreads() {
  const chats = useApp
    .getState()
    .bots.filter((b) => b.chat && !b.archived)
    .map((b) => b.chat!);
  const lists = await Promise.all(chats.map((id) => invoke<SessionThreads>("session_threads", { id }).catch(() => null)));
  const bots: Record<string, ThreadInfo[]> = {};
  chats.forEach((id, i) => {
    const r = lists[i];
    if (r) bots[id] = r.threads;
  });
  set({ bots });
}

// The waits already seen, so each new one is notified once.
const told = new Set<string>();
let first = true;
const keyOf = (w: WaitingItem) => `${w.session} ${w.since}`;

export async function refreshWaiting() {
  const list = await invoke<WaitingItem[]>("waiting_on_you").catch(() => null);
  if (!list) return;
  set({ waiting: list });
  const fresh = list.filter((w) => !told.has(keyOf(w)));
  for (const w of list) told.add(keyOf(w));
  // What already waited when the window opened is in the count; only what comes after is notified.
  if (first) {
    first = false;
    return;
  }
  for (const w of fresh) {
    // The open session's question is on screen while the window has focus.
    const app = useApp.getState();
    if (document.hasFocus() && !app.page && w.session === app.sessionId) continue;
    void notify(`Waiting on you: ${whereOf(w)}`, `${w.tool}: ${w.what || "a tool call"}`);
  }
}

let soon: ReturnType<typeof setTimeout> | null = null;

// Something changed in a session (a turn ended, a question came or was answered, a thread started): read both again,
// once for a burst.
export function threadsChanged() {
  if (soon) clearTimeout(soon);
  soon = setTimeout(() => {
    soon = null;
    void refreshThreads();
    void refreshWaiting();
    void refreshBotThreads();
  }, 150);
}

// Every few seconds, also while the window is hidden, so notifications come.
export function watchWaiting() {
  void refreshWaiting();
  void refreshBotThreads();
  setInterval(() => {
    void refreshWaiting();
    void refreshBotThreads();
  }, 4000);
}

// Where a wait is, in a few words.
export function whereOf(w: WaitingItem): string {
  const title = w.title || w.session;
  if (w.schedule) return `${w.schedule} (scheduled)`;
  if (w.thread_of) return `${title}, a thread of ${w.thread_of.title || w.thread_of.id}`;
  return title;
}

// Go to a wait: its session, or for a scheduled run its schedule's page, where its question is answered.
export function openWaiting(w: WaitingItem) {
  if (w.schedule_id) return showPage({ kind: "schedule", id: w.schedule_id });
  void resume(w.session).catch(() => {});
}

export async function stopThread(id: string) {
  try {
    await invoke("stop_session", { id });
  } catch (e) {
    toast(String(e), 6000);
  }
  threadsChanged();
}

// A system notification: the desktop app's own; in a browser the page's, once allowed.
export async function notify(title: string, body: string) {
  if (!WEB) {
    await invoke("notify", { title, body }).catch(() => {});
    return;
  }
  if (typeof Notification === "undefined") return;
  if (Notification.permission === "default") await Notification.requestPermission().catch(() => "denied");
  if (Notification.permission === "granted") new Notification(title, { body });
}

export const waitingCount = (s: Threads = get()) => s.waiting.length;
