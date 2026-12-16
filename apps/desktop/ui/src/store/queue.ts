// Messages waiting for a conversation's turn to end, one list for each conversation (main chat or side panel tab),
// kept by this window while it runs. The message box shows its conversation's list above it: each one can be edited
// where it stands, sent into the running turn at once, or taken out. When the turn ends and the conversation is on
// screen, the first one is sent (see Composer's QueueList). A spoken one (talking mode) keeps that it was spoken.

import { create } from "zustand";

export interface Queued {
  id: number;
  text: string;
  spoken: boolean;
}

interface QueueState {
  lists: Record<string, Queued[]>;
  /** The message being edited, by conversation: the list waits while it is open. */
  editing: Record<string, number | null>;
}

export const useQueue = create<QueueState>(() => ({ lists: {}, editing: {} }));

const get = useQueue.getState;
const set = useQueue.setState;
let next = 1;

const put = (key: string, list: Queued[]) => set((s) => ({ lists: { ...s.lists, [key]: list } }));

export const queueOf = (key: string): Queued[] => get().lists[key] || [];

export function enqueue(key: string, text: string, spoken = false) {
  const t = text.trim();
  if (!t) return;
  put(key, [...queueOf(key), { id: next++, text: t, spoken }]);
}

/** Change one message's text; it keeps its place. Empty text takes it out. */
export function editQueued(key: string, id: number, text: string) {
  const t = text.trim();
  if (!t) return dropQueued(key, id);
  put(
    key,
    queueOf(key).map((q) => (q.id === id ? { ...q, text: t } : q)),
  );
}

export function dropQueued(key: string, id: number) {
  put(
    key,
    queueOf(key).filter((q) => q.id !== id),
  );
  if (get().editing[key] === id) setEditing(key, null);
}

/** Take one message out of the list to send it: the first, or the one with `id`. */
export function takeQueued(key: string, id?: number): Queued | null {
  const list = queueOf(key);
  const q = id === undefined ? list[0] : list.find((x) => x.id === id);
  if (!q) return null;
  put(
    key,
    list.filter((x) => x.id !== q.id),
  );
  if (get().editing[key] === q.id) setEditing(key, null);
  return q;
}

export function setEditing(key: string, id: number | null) {
  set((s) => ({ editing: { ...s.editing, [key]: id } }));
}

/** A chat's messages queued before it was a session go with it. */
export function moveQueue(from: string, to: string) {
  const list = queueOf(from);
  if (from === to || !list.length) return;
  set((s) => {
    const { [from]: _, ...lists } = s.lists;
    return { lists: { ...lists, [to]: [...(lists[to] || []), ...list] }, editing: { ...s.editing, [from]: null } };
  });
}
