// Terminals: shells the backend runs in a project's folder, on this computer or, for a project kept on another
// computer, there over SSH. They belong to the backend, so they outlive the drawer that shows them and a page reload
// (the web app): the list comes back from `terminal_list` and each view fills itself from `terminal_buffer`.
//
// Output arrives as `terminal_output` events. A mounted view registers a sink for its terminal; until its buffer has
// arrived the sink queues events, then drops the bytes the buffer already holds (each event says, in `end`, how many
// bytes the terminal had printed through it).

import { create } from "zustand";
import { invoke } from "../lib/transport";
import type { TerminalEvent, TerminalInfo } from "../lib/types";
import { toast } from "./toast";

export interface TermState {
  list: TerminalInfo[];
  active: number | null;
  /** Whether the drawer under the chat is showing. */
  shown: boolean;
  /** The drawer's height in pixels. */
  height: number;
}

const HEIGHT_KEY = "leeway-terminal-height";
export const MIN_HEIGHT = 120;

function savedHeight(): number {
  const n = Number(typeof localStorage === "undefined" ? NaN : localStorage.getItem(HEIGHT_KEY));
  return Number.isFinite(n) && n >= MIN_HEIGHT ? n : 280;
}

export const useTerm = create<TermState>(() => ({ list: [], active: null, shown: false, height: savedHeight() }));
const set = useTerm.setState;
const get = useTerm.getState;

export function setHeight(h: number) {
  const height = Math.max(MIN_HEIGHT, Math.round(h));
  set({ height });
  try {
    localStorage.setItem(HEIGHT_KEY, String(height));
  } catch {
    // storage may be off
  }
}

// ---- output --------------------------------------------------------------------------------------------------------

export type Chunk = { data: Uint8Array; end: number };
const sinks = new Map<number, (c: Chunk) => void>();

/** A view's way in for its terminal's output; returns the way out. */
export function attach(id: number, sink: (c: Chunk) => void) {
  sinks.set(id, sink);
  return () => {
    if (sinks.get(id) === sink) sinks.delete(id);
  };
}

export function decode(b64: string): Uint8Array {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

export function onTerminalEvent(ev: TerminalEvent) {
  if (ev.kind === "terminal_output") {
    sinks.get(ev.terminal)?.({ data: decode(ev.data), end: ev.end });
  } else {
    set((s) => ({ list: s.list.map((t) => (t.id === ev.terminal ? { ...t, exited: ev.code } : t)) }));
  }
}

// ---- typing and sizes ----------------------------------------------------------------------------------------------

// Keys go out in order, a few milliseconds' worth at a time, so a paste or fast typing is not one request per key.
const typed = new Map<number, string>();
let flushTimer: ReturnType<typeof setTimeout> | undefined;
let chain: Promise<unknown> = Promise.resolve();

export function sendKeys(id: number, data: string) {
  typed.set(id, (typed.get(id) || "") + data);
  if (flushTimer) return;
  flushTimer = setTimeout(() => {
    flushTimer = undefined;
    const batch = [...typed];
    typed.clear();
    for (const [tid, text] of batch) {
      chain = chain.then(() => invoke("terminal_write", { id: tid, data: text })).catch(() => {});
    }
  }, 4);
}

const sizeTimers = new Map<number, ReturnType<typeof setTimeout>>();

export function resize(id: number, cols: number, rows: number) {
  clearTimeout(sizeTimers.get(id));
  sizeTimers.set(
    id,
    setTimeout(() => {
      sizeTimers.delete(id);
      set((s) => ({ list: s.list.map((t) => (t.id === id ? { ...t, cols, rows } : t)) }));
      void invoke("terminal_resize", { id, cols, rows }).catch(() => {});
    }, 60),
  );
}

// ---- opening and closing -------------------------------------------------------------------------------------------

/** The terminals the backend already has, after a reload. The drawer stays as it was. */
export async function loadTerminals() {
  try {
    const list = await invoke<TerminalInfo[]>("terminal_list");
    set((s) => ({ list, active: list.some((t) => t.id === s.active) ? s.active : (list[list.length - 1]?.id ?? null) }));
  } catch {
    // an older backend without terminals
  }
}

/**
 * Open a terminal and show it: in `project`'s working folder (over SSH when the project lives on another computer),
 * else in the open session's folder.
 */
export async function openTerminal(project?: string | null, size?: { cols: number; rows: number }) {
  try {
    const t = await invoke<TerminalInfo>("terminal_open", { project: project || null, cols: size?.cols ?? 100, rows: size?.rows ?? 24 });
    set((s) => ({ list: [...s.list, t], active: t.id, shown: true }));
    return t;
  } catch (e) {
    toast(String(e), 8000);
    return null;
  }
}

export async function closeTerminal(id: number) {
  await invoke("terminal_close", { id }).catch(() => {});
  set((s) => {
    const i = s.list.findIndex((t) => t.id === id);
    const list = s.list.filter((t) => t.id !== id);
    const next = list[Math.min(Math.max(i, 0), list.length - 1)];
    return { list, active: s.active === id ? (next?.id ?? null) : s.active, shown: s.shown && list.length > 0 };
  });
}

export const showTerminal = (id: number) => set({ active: id, shown: true });
export const hideTerminals = () => set({ shown: false });

/** The terminal button and Ctrl+`: hide the drawer, or show it, opening a first terminal when there is none. */
export function toggleTerminals(project?: string | null) {
  const s = get();
  if (s.shown) return hideTerminals();
  if (s.list.length) return set({ shown: true });
  void openTerminal(project);
}
