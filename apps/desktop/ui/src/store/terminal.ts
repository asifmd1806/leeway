// Terminals: shells the backend runs in a project's folder, on this computer or, for a project kept on another
// computer, there over SSH. The side panel shows each in a tab of its own. They belong to the backend, so they outlive
// the tab that shows them and a page reload (the web app): the list comes back from `terminal_list` and each view
// fills itself from `terminal_buffer`.
//
// Output arrives as `terminal_output` events. A mounted view registers a sink for its terminal; until its buffer has
// arrived the sink queues events, then drops the bytes the buffer already holds (each event says, in `end`, how many
// bytes the terminal had printed through it).
//
// A project kept on an SSH host runs its terminals on the host, where they keep running while the connection is down.
// When the host connects again without sending everything missed, `terminals_reload` lists the terminals again and
// each view refills itself from its buffer.

import { create } from "zustand";
import { charsetFor } from "../components/terminal/look";
import { currentLook } from "../lib/appearance";
import { invoke } from "../lib/transport";
import type { TerminalEvent, TerminalInfo } from "../lib/types";
import { toast } from "./toast";

export interface TermState {
  list: TerminalInfo[];
  active: number | null;
}

export const useTerm = create<TermState>(() => ({ list: [], active: null }));
const set = useTerm.setState;

// ---- output --------------------------------------------------------------------------------------------------------

export type Chunk = { data: Uint8Array; end: number };
const sinks = new Map<number, (c: Chunk) => void>();
const refills = new Map<number, () => void>();

/** A view's way in for its terminal's output, and its way to fill itself again from the buffer; returns the way out. */
export function attach(id: number, sink: (c: Chunk) => void, refill: () => void) {
  sinks.set(id, sink);
  refills.set(id, refill);
  return () => {
    if (sinks.get(id) === sink) sinks.delete(id);
    if (refills.get(id) === refill) refills.delete(id);
  };
}

export function decode(b64: string): Uint8Array {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

export function onTerminalEvent(ev: TerminalEvent) {
  if (ev.kind === "terminals_reload") {
    void loadTerminals().then(() => {
      for (const refill of refills.values()) refill();
    });
    return;
  }
  if (ev.kind === "terminal_output") {
    sinks.get(ev.terminal)?.({ data: decode(ev.data), end: ev.end });
  } else {
    set((s) => ({ list: s.list.map((t) => (t.id === ev.terminal ? { ...t, exited: ev.code } : t)) }));
  }
}

// ---- typing and sizes ----------------------------------------------------------------------------------------------

// Keys go out in order, a few milliseconds' worth at a time, so a paste or fast typing is not one request per key. The
// backend sends them on in the terminal's character set (Settings > Appearance > Terminal).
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
      const t = useTerm.getState().list.find((x) => x.id === tid);
      const charset = t ? charsetFor(t) : "utf-8";
      chain = chain.then(() => invoke("terminal_write", { id: tid, data: text, charset })).catch(() => {});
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

// ---- folders -------------------------------------------------------------------------------------------------------

// The folder each terminal's shell last said it is in (OSC 7), for a new terminal to open in.
const folders = new Map<number, string>();

export function setFolder(id: number, folder: string) {
  folders.set(id, folder);
}

/** Where a new terminal for `project` opens: the folder the terminal in front is in, when it is the same project's. */
export function folderForNew(
  project: string | null,
  s: TermState = useTerm.getState(),
  space: string | null = null,
): string | null {
  const front = s.list.find((t) => t.id === s.active);
  if (
    !front ||
    front.exited !== undefined ||
    (front.project ?? null) !== (project || null) ||
    (front.space ?? null) !== space
  )
    return null;
  return folders.get(front.id) ?? null;
}

// ---- opening and closing -------------------------------------------------------------------------------------------

/** The terminals the backend already has, after a reload. */
export async function loadTerminals() {
  try {
    const list = await invoke<TerminalInfo[]>("terminal_list");
    set((s) => ({
      list,
      active: list.some((t) => t.id === s.active) ? s.active : (list[list.length - 1]?.id ?? null),
    }));
  } catch {
    // an older backend without terminals
  }
}

/**
 * Open a terminal and show it: in `project`'s working folder (over SSH when the project lives on another computer),
 * else in the open session's folder.
 */
export async function openTerminal(
  project?: string | null,
  size?: { cols: number; rows: number },
  space?: string | null,
) {
  try {
    // The scrollback and character set are the window's own choices (Settings > Appearance > Terminal).
    const look = currentLook();
    const t = await invoke<TerminalInfo>("terminal_open", {
      project: project || null,
      space: space || null,
      folder: folderForNew(project ?? null, useTerm.getState(), space ?? null),
      cols: size?.cols ?? 100,
      rows: size?.rows ?? 24,
      scrollback: look.terminal_scrollback,
      charset: look.terminal_charset || "utf-8",
    });
    set((s) => ({ list: [...s.list, t], active: t.id }));
    return t;
  } catch (e) {
    toast(String(e), 8000);
    return null;
  }
}

export async function closeTerminal(id: number) {
  await invoke("terminal_close", { id }).catch(() => {});
  folders.delete(id);
  set((s) => {
    const i = s.list.findIndex((t) => t.id === id);
    const list = s.list.filter((t) => t.id !== id);
    const next = list[Math.min(Math.max(i, 0), list.length - 1)];
    return { list, active: s.active === id ? (next?.id ?? null) : s.active };
  });
}

export const showTerminal = (id: number) => set({ active: id });
