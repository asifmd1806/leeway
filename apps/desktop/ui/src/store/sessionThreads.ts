// A session's threads are one backend resource. Task lists, heads and completion buttons subscribe to the same
// keyed snapshot; only interested sessions are polled. Ordinary reads share any request already in flight.
// Explicit refreshes after a write also share a single trailing read, if a pre-write read was still in flight.
import { useCallback, useSyncExternalStore } from "react";
import { invoke } from "@/lib/transport";
import type { SessionThreads, ThreadInfo } from "@/lib/types";

interface Snapshot {
  tasks: ThreadInfo[];
  loaded: boolean;
}
type Listener = () => void;
interface Entry {
  snapshot: Snapshot;
  listeners: Set<Listener>;
  request?: Promise<SessionThreads | null>;
  trailing?: Promise<SessionThreads | null>;
  timer?: ReturnType<typeof setTimeout>;
}

const LOADING: Snapshot = { tasks: [], loaded: false };
const EMPTY: Snapshot = { tasks: [], loaded: true };
const POLL_MS = 3000;
const entries = new Map<string, Entry>();

function entryFor(id: string): Entry {
  let entry = entries.get(id);
  if (!entry) {
    entry = { snapshot: LOADING, listeners: new Set() };
    entries.set(id, entry);
  }
  return entry;
}

function clearTimer(entry: Entry) {
  clearTimeout(entry.timer);
  entry.timer = undefined;
}

function settle(id: string, entry: Entry) {
  clearTimer(entry);
  if (entry.request || entry.trailing) return;
  if (entry.listeners.size) entry.timer = setTimeout(() => void readSessionThreads(id), POLL_MS);
  else entries.delete(id);
}

// One read for the key, regardless of how many consumers request it. No overlapping polls; the next interval starts
// after the current read has settled. A failed read retains its last good tasks, but ends the initial loading state.
export function readSessionThreads(id: string): Promise<SessionThreads | null> {
  const entry = entryFor(id);
  if (entry.request) return entry.request;
  clearTimer(entry);
  entry.request = invoke<SessionThreads>("session_threads", { id })
    .catch(() => null)
    .then((response) => {
      entry.snapshot = { tasks: response?.threads ?? entry.snapshot.tasks, loaded: true };
      for (const listener of entry.listeners) listener();
      return response;
    })
    .finally(() => {
      entry.request = undefined;
      settle(id, entry);
    });
  return entry.request;
}

// The operation that changed the session may have finished during a previous read. Ensure another read starts
// afterwards; simultaneous mutations/refreshes share that trailing read rather than starting overlapping requests.
export function refreshSessionThreads(id: string): Promise<SessionThreads | null> {
  const entry = entryFor(id);
  if (!entry.request) return readSessionThreads(id);
  entry.trailing ??= entry.request.then(() => {
    entry.trailing = undefined;
    return readSessionThreads(id);
  });
  return entry.trailing;
}

export function subscribeSessionThreads(id: string, listener: Listener): () => void {
  const entry = entryFor(id);
  const first = !entry.listeners.size;
  entry.listeners.add(listener);
  if (first) void readSessionThreads(id);
  return () => {
    entry.listeners.delete(listener);
    if (!entry.listeners.size) settle(id, entry);
  };
}

export function sessionThreadSnapshot(id: string | null | undefined): Snapshot {
  return id ? (entries.get(id)?.snapshot ?? LOADING) : EMPTY;
}

export function useSessionTasks(chat: string | null | undefined) {
  const subscribe = useCallback(
    (listener: Listener) => (chat ? subscribeSessionThreads(chat, listener) : () => {}),
    [chat],
  );
  const snapshot = useSyncExternalStore(
    subscribe,
    () => sessionThreadSnapshot(chat),
    () => sessionThreadSnapshot(chat),
  );
  const again = useCallback(() => {
    if (chat) void refreshSessionThreads(chat);
  }, [chat]);
  return { ...snapshot, again };
}
