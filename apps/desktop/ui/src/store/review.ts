// Review comments on diffs (docs/review-comments.md). The threads live in the backend, one store per repository; the
// window keeps, for each diff a view shows, the threads placed in it. A diff is {base, head}: head null is the working
// tree. With no `folder`, the calls leave out the workdir, so the session's working folder is used; the review page
// names the folder it compares (one of the session's folders) and the commits both sides resolved to.
//
// Views hook up through useReviewThreads(diff) and the parts in components/review/. The threads are listed again
// when a tool call ends (the agent may have answered with its review_comments tool) and when a session opens.

import { useEffect } from "react";
import { create } from "zustand";
import { invoke } from "@/lib/transport";
import { onSessionActivity, onSessionOpened } from "./app";
import { toast } from "./toast";

export type Side = "old" | "new";
export type Author = "user" | "agent";

export interface DiffSpec {
  base: string;
  head: string | null;
  base_commit?: string | null;
  head_commit?: string | null;
  folder?: string | null; // the folder whose repository holds the threads; the session's working folder when left out
}

export interface Anchor {
  path: string;
  old_path?: string | null;
  side: Side;
  start: number;
  end: number;
  lines: string[];
  before?: string[];
  after?: string[];
  diff: DiffSpec & { base_commit?: string | null; head_commit?: string | null };
}

export interface ReviewComment {
  id: string;
  author: Author;
  body: string;
  created: number;
  edited?: number | null;
  session_id?: string | null;
}

export interface ReviewThread {
  id: string;
  status: "open" | "resolved";
  anchor: Anchor;
  comments: ReviewComment[];
  created: number;
  session_id?: string | null;
  project?: string | null;
  sent?: number | null;
  resolved?: { by: Author; at: number } | null;
}

export interface Place {
  state: "current" | "moved" | "outdated";
  start: number;
  end: number;
}

export interface Placed {
  thread: ReviewThread;
  place: Place;
}

export interface DiffThreads {
  spec: DiffSpec;
  repo: string;
  threads: Placed[];
  error?: string;
}

interface Review {
  byDiff: Record<string, DiffThreads>; // diffKey -> the threads placed in that diff
  showResolved: boolean;
  sending: boolean;
}

export const useReview = create<Review>(() => ({ byDiff: {}, showResolved: false, sending: false }));
const get = useReview.getState;
const set = useReview.setState;

export const diffKey = (d: DiffSpec) =>
  [d.folder ?? "", d.base, d.base_commit ?? "", d.head ?? "", d.head_commit ?? ""].join("→");
// The backend's arguments for a diff: its workdir (when it names one) and the diff itself.
const argsOf = (d: DiffSpec) => {
  const { folder, ...diff } = d;
  return folder ? { workdir: folder, diff } : { diff };
};
// The folder each thread was listed from, so a reply or a resolve goes to the right repository's store.
const folderOf = new Map<string, string | null>();
export const lineKey = (side: Side, line: number) => `${side}:${line}`;

// Has something of the person's that the agent hasn't seen.
export function hasUnsent(t: ReviewThread) {
  if (t.status !== "open") return false;
  return t.comments.some((c) => c.author === "user" && (t.sent == null || (c.edited ?? c.created) > t.sent));
}

let gen = 0;

// List the threads placed in `diff` (resolved ones too; the views hide them unless asked).
export async function loadThreads(diff: DiffSpec) {
  const key = diffKey(diff);
  const mine = gen;
  try {
    const r = await invoke<{ repo: string; threads: Placed[] }>("review_threads", {
      ...argsOf(diff),
      include_resolved: true,
    });
    if (mine !== gen) return;
    for (const p of r.threads || []) folderOf.set(p.thread.id, diff.folder ?? null);
    set((s) => ({ byDiff: { ...s.byDiff, [key]: { spec: diff, repo: r.repo, threads: r.threads || [] } } }));
  } catch (e) {
    if (mine !== gen) return;
    set((s) => ({ byDiff: { ...s.byDiff, [key]: { spec: diff, repo: "", threads: [], error: String(e) } } }));
  }
}

const refreshAll = () => Promise.all(Object.values(get().byDiff).map((d) => loadThreads(d.spec)));

async function act<T>(cmd: string, args: Record<string, unknown>): Promise<T | null> {
  const folder = typeof args.thread === "string" ? folderOf.get(args.thread) : null;
  try {
    const out = await invoke<T>(cmd, folder ? { ...args, workdir: folder } : args);
    await refreshAll();
    return out;
  } catch (e) {
    toast(String(e));
    return null;
  }
}

export async function addThread(diff: DiffSpec, anchor: Anchor, body: string) {
  const { workdir, diff: d } = argsOf(diff) as { workdir?: string; diff: Omit<DiffSpec, "folder"> };
  const t = await act<ReviewThread>("review_add", {
    ...(workdir ? { workdir } : {}),
    anchor: { ...anchor, diff: { ...d, ...anchor.diff } },
    body,
  });
  if (t && !get().byDiff[diffKey(diff)]) await loadThreads(diff);
  return t;
}
export const replyTo = (thread: string, body: string) => act<ReviewThread>("review_reply", { thread, body });
export const editComment = (thread: string, comment: string, body: string) =>
  act<ReviewThread>("review_edit", { thread, comment, body });
export const deleteComment = (thread: string, comment: string) =>
  act<ReviewThread | null>("review_delete", { thread, comment });
export const resolveThread = (thread: string, resolved: boolean) =>
  act<ReviewThread>("review_resolve", { thread, resolved });

// Send the open threads with something new from the person to the session, as one message.
export async function sendToAgent(diff: DiffSpec) {
  if (get().sending) return;
  set({ sending: true });
  try {
    const n = await invoke<number>("review_send", argsOf(diff));
    toast(n === 1 ? "Sent 1 comment thread to the agent" : `Sent ${n} comment threads to the agent`);
    await refreshAll();
  } catch (e) {
    toast(String(e));
  } finally {
    set({ sending: false });
  }
}

export const setShowResolved = (v: boolean) => set({ showResolved: v });

export interface ThreadsView {
  loaded: boolean;
  error?: string;
  all: Placed[]; // every thread, resolved ones only when shown
  open: number;
  unsent: number;
  outdated: Placed[];
  // Threads of one file that sit on a line, by lineKey(side, line of the place's end).
  forFile: (path: string) => { byLine: Map<string, Placed[]>; outdated: Placed[]; all: Placed[] };
}

// The view of a diff's threads: resolved ones only when shown.
export function threadsView(entry: DiffThreads | undefined, showResolved: boolean): ThreadsView {
  const threads = entry?.threads || [];
  const all = threads.filter((p) => showResolved || p.thread.status === "open");
  const matches = (p: Placed, path: string) => p.thread.anchor.path === path || p.thread.anchor.old_path === path;
  return {
    loaded: !!entry,
    error: entry?.error,
    all,
    open: threads.filter((p) => p.thread.status === "open").length,
    unsent: threads.filter((p) => hasUnsent(p.thread)).length,
    outdated: all.filter((p) => p.place.state === "outdated"),
    forFile: (path) => {
      const mine = all.filter((p) => matches(p, path));
      const byLine = new Map<string, Placed[]>();
      for (const p of mine) {
        if (p.place.state === "outdated") continue;
        const k = lineKey(p.thread.anchor.side, p.place.end);
        byLine.set(k, [...(byLine.get(k) || []), p]);
      }
      return { byLine, outdated: mine.filter((p) => p.place.state === "outdated"), all: mine };
    },
  };
}

// The view of `diff`'s threads as the store holds them now, outside React (an addon drawing lines). Loads them the
// first time.
export function threadsNow(diff: DiffSpec): ThreadsView {
  startReview();
  const entry = get().byDiff[diffKey(diff)];
  if (!entry && !loading.has(diffKey(diff))) {
    loading.add(diffKey(diff));
    void loadThreads(diff).finally(() => loading.delete(diffKey(diff)));
  }
  return threadsView(entry, get().showResolved);
}
const loading = new Set<string>();

// The threads placed in `diff`, loaded on first use.
export function useReviewThreads(diff: DiffSpec): ThreadsView {
  const key = diffKey(diff);
  const entry = useReview((s) => s.byDiff[key]);
  const showResolved = useReview((s) => s.showResolved);
  const have = !!entry;
  useEffect(() => {
    startReview();
    if (!get().byDiff[key]) void loadThreads(diff);
  }, [key, have]);
  return threadsView(entry, showResolved);
}

// Build an anchor from the lines the person picked on one side of a diff: `lines` are that side's lines in order with
// their numbers (one hunk), `start`..`end` the picked range. Context comes from the lines around it.
export function makeAnchor(
  path: string,
  side: Side,
  sideLines: { line: number; text: string }[],
  start: number,
  end: number,
  diff: DiffSpec,
  oldPath?: string | null,
): Anchor | null {
  const lo = Math.min(start, end);
  const hi = Math.max(start, end);
  const i = sideLines.findIndex((l) => l.line === lo);
  const j = sideLines.findIndex((l) => l.line === hi);
  if (i < 0 || j < 0) return null;
  const picked = sideLines.slice(i, j + 1);
  // Only consecutive lines: a range across a gap in the diff is cut at the gap.
  let n = 1;
  while (n < picked.length && picked[n].line === picked[n - 1].line + 1) n++;
  const lines = picked.slice(0, n);
  return {
    path,
    old_path: oldPath || null,
    side,
    start: lines[0].line,
    end: lines[lines.length - 1].line,
    lines: lines.map((l) => l.text),
    before: around(sideLines.slice(Math.max(0, i - 3), i).reverse(), lines[0].line, -1).reverse(),
    after: around(sideLines.slice(i + n, i + n + 3), lines[lines.length - 1].line, 1),
    diff: {
      base: diff.base,
      head: diff.head,
      base_commit: diff.base_commit ?? null,
      head_commit: diff.head_commit ?? null,
    },
  };
}

// The context lines that follow on from `from` in `step` direction without a gap (a diff's hunks leave lines out).
function around(lines: { line: number; text: string }[], from: number, step: 1 | -1): string[] {
  const out: string[] = [];
  for (const l of lines) {
    if (l.line !== from + step * (out.length + 1)) break;
    out.push(l.text);
  }
  return out;
}

let started = false;
// Wires the refreshes up; the first view that shows threads calls it.
export function startReview() {
  if (started) return;
  started = true;
  onSessionOpened(() => {
    gen++;
    folderOf.clear();
    set({ byDiff: {} });
  });
  onSessionActivity((kind) => {
    if (kind === "tool_end" || kind === "idle") void refreshAll();
  });
}
