// What the window keeps for itself between launches, in its own storage (localStorage): its look, how the chat is
// shown, panel widths and tabs, folds and layouts. The backend never stores these. Each value sits under its own key
// as `{ v: version, d: value }`, so a later change of shape can read the old one or drop it. Nothing secret goes here.

import { useCallback, useEffect, useState } from "react";

export interface Kept<T> {
  key: string;
  /** Bumped when the value's shape changes; 1 unless said. */
  version?: number;
  fallback: T;
  /** Turns what is stored into the value, or undefined to use the fallback. `version` is 0 for a value saved before
   * values had versions (plain JSON or text). Without it, only a value of this version is taken, as it is. */
  read?: (raw: unknown, version: number) => T | undefined;
}

function stored(key: string): { raw: unknown; version: number } | null {
  let text: string | null;
  try {
    text = localStorage.getItem(key);
  } catch {
    return null; // storage can be off
  }
  if (text == null) return null;
  let raw: unknown = text;
  try {
    raw = JSON.parse(text);
  } catch {
    // plain text from before values were JSON
  }
  if (raw && typeof raw === "object" && "v" in raw && "d" in raw && typeof (raw as { v: unknown }).v === "number") {
    const r = raw as { v: number; d: unknown };
    return { raw: r.d, version: r.v };
  }
  return { raw, version: 0 };
}

/** Whether anything is stored under `key` yet. */
export function hasKept(key: string): boolean {
  return stored(key) != null;
}

export function load<T>(k: Kept<T>): T {
  const s = stored(k.key);
  if (!s) return k.fallback;
  const version = k.version ?? 1;
  const v = k.read ? k.read(s.raw, s.version) : s.version === version ? (s.raw as T) : undefined;
  return v === undefined ? k.fallback : v;
}

// Writes waiting out a drag or a burst of typing, by key.
const waiting = new Map<string, { timer: ReturnType<typeof setTimeout>; write: () => void }>();

/** Keep `value`; with `delay` (ms), after that long without another save of the same key. */
export function save<T>(k: Kept<T>, value: T, delay = 0) {
  const write = () => {
    waiting.delete(k.key);
    try {
      localStorage.setItem(k.key, JSON.stringify({ v: k.version ?? 1, d: value }));
    } catch {
      // storage full or blocked: the choice lasts until the window closes
    }
  };
  const before = waiting.get(k.key);
  if (before) clearTimeout(before.timer);
  if (delay <= 0) return write();
  waiting.set(k.key, { timer: setTimeout(write, delay), write });
}

export function forget(key: string) {
  const before = waiting.get(key);
  if (before) clearTimeout(before.timer);
  waiting.delete(key);
  try {
    localStorage.removeItem(key);
  } catch {
    // as above
  }
}

/** Write everything still waiting: the window is losing focus, hidden or closing. */
export function flushKept() {
  for (const w of [...waiting.values()]) {
    clearTimeout(w.timer);
    w.write();
  }
}

if (typeof window !== "undefined") {
  window.addEventListener("blur", flushKept);
  window.addEventListener("pagehide", flushKept);
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") flushKept();
  });
}

/** A component's own kept value: read once, saved on each change. */
export function usePersisted<T>(k: Kept<T>, delay = 0): [T, (next: T | ((cur: T) => T)) => void] {
  const [value, setValue] = useState(() => load(k));
  const [changed, setChanged] = useState(false);
  useEffect(() => {
    if (changed) save(k, value, delay);
    // `k` is a constant at the call site
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [value, changed, delay]);
  const update = useCallback((next: T | ((cur: T) => T)) => {
    setChanged(true);
    setValue(next);
  }, []);
  return [value, update];
}

/** A plain object stored under an old key, merged over `defaults`; anything else is dropped. */
export function objectOf<T extends object>(defaults: T) {
  return (raw: unknown): T | undefined =>
    raw && typeof raw === "object" && !Array.isArray(raw) ? { ...defaults, ...(raw as Partial<T>) } : undefined;
}
