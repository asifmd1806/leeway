// The open chat's transcript: adding and changing its items, a saved transcript as the chat draws it, streamed text,
// and whether a turn is running.

import { meterText } from "../../lib/format";
import type { Detail, HistoryEntry, ToolOutcome, ToolEvidence } from "../../lib/types";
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

// Older host workers explicitly report a live boolean, but their process can exit zero after a partial sandbox
// block. The harness's reserved blocked marker is the only legacy positive safety classification we accept.
function resultOutcome(name: string, output: string, ok: boolean, explicit?: ToolOutcome): ToolOutcome {
  if (explicit && explicit !== "unknown") return explicit;
  if (/(^|\n)\[sandbox\] blocked:/.test(output) || output.startsWith(`${name}: blocked by hook: `)) return "blocked";
  if (output.startsWith(`${name}: not run: `)) return "not_run";
  return explicit ?? (ok ? "succeeded" : "failed");
}

export function addTool(
  name: string,
  args: unknown,
  output?: string,
  ok = false,
  outcome?: ToolOutcome,
  callId?: string,
  duration?: number | null,
  evidence?: ToolEvidence,
): number {
  const done = output !== undefined;
  const observed = done ? resultOutcome(name, output, ok, outcome) : undefined;
  return addItem({
    kind: "tool",
    level: "normal",
    name,
    args,
    output,
    ok: observed === "succeeded",
    done,
    waiting: false,
    ...(observed ? { outcome: observed } : {}),
    ...(callId ? { callId } : {}),
    ...(duration != null ? { duration } : {}),
    ...(evidence ? { evidence } : {}),
  });
}

export function finishTool(
  id: number,
  ok: boolean,
  output: string,
  outcome?: ToolOutcome,
  duration?: number | null,
  evidence?: ToolEvidence,
) {
  const tool = useApp.getState().items.find((it): it is ToolItem => it.id === id && it.kind === "tool");
  const result = resultOutcome(tool?.name || "tool", output, ok, outcome);
  patchItem(id, {
    output,
    ok: result === "succeeded",
    outcome: result,
    done: true,
    waiting: false,
    approvalPending: false,
    duration: duration ?? undefined,
    evidence,
  } as Partial<ToolItem>);
}

// Only the actual current response's tool records can be associated with a live event. Providers can reuse call ids.
// Displayed user/steering messages do not start a new model response. Old host pending records with no id must not
// be guessed when multiple queued calls have the same name.
export function latestTools(): ToolItem[] {
  const items = useApp.getState().items;
  const out: ToolItem[] = [];
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i];
    const beforeResponse = stream.responseFloor !== null && it.id <= stream.responseFloor;
    if (beforeResponse && !stream.reopenedPending.size) break;
    // A steering message may be inserted here while this exact response is still executing its tool.
    // The model-response boundary, not the message kind, governs correlation.
    if (it.kind === "tool" && (!beforeResponse || stream.reopenedPending.has(it.id))) out.push(it);
  }
  return out;
}

// A reopened snapshot may include a completed call_0 from an earlier response and may omit the current
// ModelCall notification. Completed history is never in its live namespace. Only truly unanswered records
// can be reattached, including those preceding a steering message; fresh events use IDs past the snapshot boundary.
export function restoreResponseScope(busy: boolean, turn?: number | string | null) {
  stream.responseFloor = null;
  stream.reopenedPending.clear();
  if (busy) {
    for (const it of latestTools()) {
      if (it.outcome === "unknown" && it.output == null) stream.reopenedPending.add(it.id);
    }
  }
  const items = useApp.getState().items;
  stream.responseFloor = items[items.length - 1]?.id ?? 0;
  stream.responseTurn = turn ?? null;
}

export function finishOutstandingTool() {
  if (stream.openTool === null) return;
  const tool = useApp.getState().items.find((it): it is ToolItem => it.id === stream.openTool && it.kind === "tool");
  if (tool && !tool.done) finishTool(tool.id, false, "", "unknown");
  stream.openTool = null;
}

// Omit over each kind of item, not over their union (which keeps only the fields they share).
type NewItem = Item extends infer T ? (T extends Item ? Omit<T, "id"> : never) : never;

export function renderHistory(entries: HistoryEntry[]) {
  stream.responseFloor = null;
  stream.responseTurn = null;
  stream.reopenedPending.clear();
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
        output: e.output,
        outcome: e.outcome ?? "unknown",
        callId: e.call_id,
        evidence: e.evidence,
        duration: e.duration_s ?? undefined,
        ok: e.outcome === "succeeded",
        done: true,
        waiting: false,
      });
  }
  return items;
}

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
  // Last item before the current model response. Every real model_call starts a new response namespace.
  responseFloor: null as number | null,
  responseTurn: null as string | number | null,
  reopenedPending: new Set<number>(),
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
  stream.responseFloor = null;
  stream.responseTurn = null;
  stream.reopenedPending.clear();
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
  if (!b) finishOutstandingTool();
  set(b ? { busy: true } : { busy: false, waiting: null });
  for (const fn of busyListeners) fn(b ? "busy" : "idle");
}
