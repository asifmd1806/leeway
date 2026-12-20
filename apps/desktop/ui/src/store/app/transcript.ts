// The open chat's transcript: adding and changing its items, a saved transcript as the chat draws it, streamed text,
// and whether a turn is running.

import { meterText } from "../../lib/format";
import type { Detail, HistoryEntry } from "../../lib/types";
import { type TextItem, type ReasoningItem, type ToolItem, type Item, useApp } from "./state";

const set = useApp.setState;

let nextId = 1;

export function addItem(item: NewItem): number {
  const id = nextId++;
  set((s) => ({ items: [...s.items, { ...item, id } as Item] }));
  return id;
}

export function patchItem(id: number, patch: Partial<Item>) {
  set((s) => ({ items: s.items.map((it) => (it.id === id ? ({ ...it, ...patch } as Item) : it)) }));
}

export function addMessage(kind: TextItem["kind"], text: string, level: Detail = "normal") {
  return addItem({ kind, text, level });
}

export function addTool(name: string, args: unknown, output?: string, ok = true): number {
  const done = output !== undefined;
  return addItem({
    kind: "tool",
    level: "normal",
    name,
    args,
    output: done ? output || "(no output)" : undefined,
    ok,
    done,
    waiting: false,
  });
}

export function finishTool(id: number, ok: boolean, output: string) {
  patchItem(id, { output: output || "(no output)", ok, done: true, waiting: false } as Partial<ToolItem>);
}

// Omit over each kind of item, not over their union (which keeps only the fields they share).
type NewItem = Item extends infer T ? (T extends Item ? Omit<T, "id"> : never) : never;

export function renderHistory(entries: HistoryEntry[]) {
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
      push({
        kind: "tool",
        level: "normal",
        name: e.name || "tool",
        args: e.args,
        output: e.output ?? "(no result)",
        ok: !notRun(e.name || "tool", e.output),
        done: true,
        waiting: false,
      });
  }
  return items;
}

// A call the agent didn't run (declined, or stopped by a hook such as Security's scope check): the history keeps only
// its output, which the agent starts with these words.
const notRun = (name: string, output: string | undefined) =>
  !!output && (output.startsWith(`${name}: not run: `) || output.startsWith(`${name}: blocked by hook: `));

export function reportItem(e: HistoryEntry, first: boolean): NewItem {
  return {
    kind: "report",
    level: "normal",
    thread: e.thread || "",
    state: e.state || "done",
    title: e.title || e.thread || "",
    text: e.text || "",
    first,
  };
}

// ---- streaming -----------------------------------------------------------------------------------------------------
// Streamed text is shown as it arrives, put in the transcript once per frame; the final `assistant` event replaces it.

export const stream = {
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

export function cancelFlush() {
  if (stream.frame) cancelAnimationFrame(stream.frame);
  stream.frame = 0;
}

export function streamDelta(text: string) {
  set({ waiting: null });
  endThought();
  if (!stream.live) {
    stream.live = addItem({ kind: "assistant", text: "", level: "normal", streaming: true });
    stream.liveText = "";
  }
  stream.liveText += text;
  scheduleFlush();
}

export function endStream() {
  cancelFlush();
  if (stream.live) patchItem(stream.live, { text: stream.liveText, streaming: false } as Partial<TextItem>);
  stream.live = null;
  stream.liveText = "";
  endThought();
}

export function streamThought(text: string) {
  if (!stream.thought) {
    stream.thought = addItem({ kind: "reasoning", text: "", level: "thinking", live: true });
    stream.thoughtText = "";
  }
  stream.thoughtText += text;
  scheduleFlush();
}

export function endThought() {
  const id = stream.thought;
  stream.thought = null;
  if (!id) return;
  const text = stream.thoughtText.trim();
  stream.thoughtText = "";
  // Nothing readable came (only a marker): drop the empty block.
  if (!text) set((s) => ({ items: s.items.filter((it) => it.id !== id) }));
  else patchItem(id, { text, live: false } as Partial<ReasoningItem>);
}

export function resetStream() {
  cancelFlush();
  stream.openTool = null;
  stream.live = null;
  stream.liveText = "";
  stream.thought = null;
  stream.thoughtText = "";
  stream.beforeAsk = null;
}

// ---- busy ----------------------------------------------------------------------------------------------------------

export const busyListeners = new Set<(kind: "busy" | "idle" | "tool_end") => void>();
export function onSessionActivity(fn: (kind: "busy" | "idle" | "tool_end") => void) {
  busyListeners.add(fn);
  return () => void busyListeners.delete(fn);
}

export function setBusy(b: boolean) {
  set(b ? { busy: true } : { busy: false, waiting: null });
  for (const fn of busyListeners) fn(b ? "busy" : "idle");
}
