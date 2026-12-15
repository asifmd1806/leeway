// Bots' notifications (see leeway_app::notifications): the rail's bell with its unread count and list, and the system
// notifications that are due, which the window asks for every few seconds and shows. The backend decides what goes
// out and when (urgent at once, normal in a bot's digest, low never); the window only shows it.

import { create } from "zustand";
import { invoke } from "@/lib/transport";
import type { NotificationItem, NotificationOut } from "@/lib/types";
import { resume, useApp } from "./app";
import { notify } from "./threads";

interface Notes {
  items: NotificationItem[]; // newest first
  unread: number;
}

export const useNotes = create<Notes>(() => ({ items: [], unread: 0 }));

export async function refreshNotifications() {
  const r = await invoke<Notes>("notifications").catch(() => null);
  if (r) useNotes.setState({ items: r.items, unread: r.unread });
}

// Show what is due. What comes from the chat the person has on screen is marked read instead.
async function deliver() {
  const app = useApp.getState();
  const looking = document.hasFocus() && !app.page && app.sessionId ? app.sessionId : null;
  const due = await invoke<NotificationOut[]>("notifications_due", { looking }).catch(() => null);
  for (const n of due || []) void notify(n.title, n.body, () => void resume(n.session).catch(() => {}));
  if (due?.length || looking) void refreshNotifications();
}

// The chat was opened: its items are read (the backend marks them in mark_seen; this shows it before the next refresh).
export function sessionRead(session: string) {
  const { items } = useNotes.getState();
  if (!items.some((n) => n.session === session && !n.read)) return;
  const next = items.map((n) => (n.session === session && !n.read ? { ...n, read: true } : n));
  useNotes.setState({ items: next, unread: next.filter((n) => !n.read).length });
}

export async function markRead(ids: string[] = []) {
  await invoke("notifications_read", { ids }).catch(() => {});
  void refreshNotifications();
}

// Open where an item came from: the bot's chat, a task or a routine run.
export function openNotification(n: NotificationItem) {
  void markRead([n.id]);
  void resume(n.session).catch(() => {});
}

// Every few seconds, also while the window is hidden, so notifications come.
export function watchNotifications() {
  void refreshNotifications();
  setInterval(() => {
    void deliver();
    void refreshNotifications();
  }, 4000);
}
