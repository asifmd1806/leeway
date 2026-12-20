// Review comments on the review page (docs/review-comments.md), hung on the diff view through its addons (addons.ts):
// a comment button in each line's gutter (Shift+click a second line of the same side to pick a range), the threads and
// the box for a new one under the line they end on, a count in each file's header, under each file the threads on lines
// its diff doesn't show and the outdated ones, and above the files the bar with Send to agent.
//
// The diff view draws an addon's output when it draws, so this registers itself again whenever the threads or the
// picked lines change.

import { MessageSquare, MessageSquarePlus } from "lucide-react";
import { create } from "zustand";
import { plural } from "@/lib/format";
import { useReview as useCompare, WORKTREE, type DiffLine } from "@/store/compare";
import {
  addThread,
  diffKey,
  lineKey,
  makeAnchor,
  threadsNow,
  useReview,
  type DiffSpec,
  type Placed,
  type Side,
} from "@/store/review";
import { registerReviewAddon, type LineAnchor, type ReviewAddon, type ReviewContext } from "./addons";
import { ReviewBar } from "./ReviewBar";
import { CommentBox, OutdatedThread, Thread } from "./Thread";

// The diff a review context shows, as the comments name it: the folder, both sides and the commits they resolved to
// (the merge base, when only the compared side's changes are shown). The working tree is head null.
export function diffOf(ctx: ReviewContext): DiffSpec {
  return {
    folder: ctx.folder,
    base: ctx.base.ref,
    base_commit: ctx.mergeBase ?? ctx.base.commit ?? null,
    head: ctx.target.ref === WORKTREE ? null : ctx.target.ref,
    head_commit: ctx.target.commit ?? null,
  };
}

// The lines picked for a new thread.
interface Pick {
  diff: string;
  path: string;
  side: Side;
  start: number;
  end: number;
}
const usePick = create<{ pick: Pick | null }>(() => ({ pick: null }));
const setPick = (pick: Pick | null) => usePick.setState({ pick });

// The gutter button gets no event, so Shift is read from the press itself.
let shift = false;

// A file's lines on one side, in order with their numbers, as its diff shows them.
function sideLines(path: string, side: Side): { line: number; text: string }[] {
  const diff = useCompare.getState().files[path]?.diff;
  const out: { line: number; text: string }[] = [];
  for (const h of diff?.hunks || []) {
    for (const l of h.lines) {
      const n = side === "old" ? (l.kind !== "add" ? l.old : undefined) : l.kind !== "del" ? l.new : undefined;
      if (n != null) out.push({ line: n, text: l.text });
    }
  }
  return out;
}

// The line keys an anchor stands for: an unchanged line is on both sides.
const keysOf = (a: LineAnchor) => [lineKey(a.side, a.line), ...(a.other != null ? [lineKey("old", a.other)] : [])];

function pickLine(a: LineAnchor, ctx: ReviewContext, l: DiffLine) {
  const diff = diffKey(diffOf(ctx));
  // An unchanged line is picked on its new side, in either layout, where its threads are drawn.
  const side: Side = l.kind === "del" ? "old" : "new";
  const line = l.kind === "context" ? (l.new ?? a.line) : a.line;
  const cur = usePick.getState().pick;
  if (shift && cur && cur.diff === diff && cur.path === a.path && cur.side === side) {
    setPick({ ...cur, start: Math.min(cur.start, line), end: Math.max(cur.end, line) });
  } else {
    setPick({ diff, path: a.path, side, start: line, end: line });
  }
}

// The picked lines, marked in the diff by their anchors.
function PickMark({ p }: { p: Pick }) {
  const sel: string[] = [];
  for (let n = p.start; n <= p.end; n++) {
    const v = CSS.escape(`${p.path}:${p.side}:${n}`);
    sel.push(`[data-anchor="${v}"]`, `[data-anchor="${v}"] .review-code`);
  }
  return <style>{`${sel.join(",")}{background:var(--select)!important}`}</style>;
}

function NewThread({ p, ctx }: { p: Pick; ctx: ReviewContext }) {
  const diff = diffOf(ctx);
  const lines = p.start === p.end ? `line ${p.start}` : `lines ${p.start}–${p.end}`;
  return (
    <div className="flex flex-col gap-1.5 px-3 py-2">
      <PickMark p={p} />
      <div className="text-[11.5px] text-text-3">
        New comment on {lines} ({p.side}). Shift+click another line's comment button to pick a range.
      </div>
      <CommentBox
        placeholder="Leave a comment for the agent"
        submitLabel="Comment"
        onCancel={() => setPick(null)}
        onSubmit={async (body) => {
          const old = useCompare.getState().compared?.files.find((f) => f.path === p.path)?.old_path;
          const a = makeAnchor(p.path, p.side, sideLines(p.path, p.side), p.start, p.end, diff, old);
          if (a && (await addThread(diff, a, body))) setPick(null);
        }}
      />
    </div>
  );
}

function Threads({ list }: { list: Placed[] }) {
  return (
    <div className="flex flex-col gap-2 px-3 py-2">
      {list.map((p) => (
        <Thread key={p.thread.id} p={p} />
      ))}
    </div>
  );
}

function belowLine(a: LineAnchor, ctx: ReviewContext, l: DiffLine) {
  const spec = diffOf(ctx);
  const byLine = threadsNow(spec).forFile(a.path).byLine;
  // An unchanged line shows its threads once: under its new side's cell (the unified row, or the split's right cell).
  const keys = l.kind === "context" && a.side === "old" ? [] : keysOf(a);
  const here = keys.flatMap((k) => byLine.get(k) || []);
  const p = usePick.getState().pick;
  const side: Side = l.kind === "del" ? "old" : "new";
  const line = l.kind === "context" ? (l.new ?? a.line) : a.line;
  const picked =
    !!keys.length && p && p.diff === diffKey(spec) && p.path === a.path && p.side === side && p.end === line;
  if (!here.length && !picked) return null;
  return (
    <>
      {!!here.length && <Threads list={here} />}
      {picked && <NewThread p={p} ctx={ctx} />}
    </>
  );
}

function fileHeader(path: string, ctx: ReviewContext) {
  const n = threadsNow(diffOf(ctx))
    .forFile(path)
    .all.filter((p) => p.thread.status === "open").length;
  if (!n) return null;
  return (
    <span
      className="inline-flex items-center gap-1 text-[12px] text-text-2"
      title={plural(n, "open comment thread", "open comment threads")}
    >
      <MessageSquare className="size-3.5" />
      {n}
    </span>
  );
}

// The file's threads its diff doesn't show a line for (the lines around them are folded away), and its outdated ones.
function afterFile(path: string, ctx: ReviewContext) {
  const mine = threadsNow(diffOf(ctx)).forFile(path);
  const shown = new Set([
    ...sideLines(path, "old").map((l) => lineKey("old", l.line)),
    ...sideLines(path, "new").map((l) => lineKey("new", l.line)),
  ]);
  const elsewhere = mine.all.filter(
    (p) => p.place.state !== "outdated" && !shown.has(lineKey(p.thread.anchor.side, p.place.end)),
  );
  if (!elsewhere.length && !mine.outdated.length) return null;
  return (
    <div className="flex flex-col gap-2 border-t border-border px-3 py-2">
      {elsewhere.map((p) => (
        <div key={p.thread.id} className="flex flex-col gap-1">
          <div className="text-[11.5px] text-text-3">
            On line {p.place.start === p.place.end ? p.place.start : `${p.place.start}–${p.place.end}`} (
            {p.thread.anchor.side}), which the diff doesn't show
          </div>
          <Thread p={p} />
        </div>
      ))}
      {mine.outdated.map((p) => (
        <OutdatedThread key={p.thread.id} p={p} />
      ))}
    </div>
  );
}

const addon = (): ReviewAddon => ({
  id: "review-comments",
  gutter: { label: "Comment", icon: <MessageSquarePlus />, onSelect: pickLine },
  belowLine,
  fileHeader,
  afterFile,
  toolbar: (ctx, files) => (
    <div className="rounded-md border border-border px-3 py-2">
      <ReviewBar diff={diffOf(ctx)} files={files} />
    </div>
  ),
});

let started = false;
export function startReviewComments() {
  if (started) return;
  started = true;
  window.addEventListener("pointerdown", (e) => (shift = e.shiftKey), true);
  window.addEventListener("keydown", (e) => (shift = e.shiftKey), true);
  registerReviewAddon(addon());
  // Draw again when the threads, the picked lines or a file's diff change.
  const again = () => registerReviewAddon(addon());
  useReview.subscribe(again);
  usePick.subscribe(again);
  useCompare.subscribe((s, prev) => s.files !== prev.files && again());
  // A new comparison drops the picked lines.
  useCompare.subscribe((s, prev) => s.compared !== prev.compared && setPick(null));
}
