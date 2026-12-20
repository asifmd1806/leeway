// A unified diff of one file with review comments: line numbers, a + on each line to start a comment (Shift+click a
// second + to take in the lines between), and each thread under the line it ends on. Any view that has a file's diff
// text can draw it with this; one that draws its own lines can use the same parts (see docs/review-comments.md).

import { MessageSquarePlus } from "lucide-react";
import { useMemo, useState, type ReactNode } from "react";
import { cn } from "@/lib/cn";
import {
  addThread,
  lineKey,
  makeAnchor,
  useReviewThreads,
  type DiffSpec,
  type Placed,
  type Side,
} from "@/store/review";
import { CommentBox, OutdatedThread, Thread } from "./Thread";

export interface DiffRow {
  kind: "hunk" | "add" | "del" | "ctx" | "note";
  text: string; // without the leading +, - or space
  old?: number;
  new?: number;
  hunk: number;
}

// Rows of a unified diff. File headers (diff --git, index, ---, +++) are skipped. Text with no @@ that is all + lines
// is a new file; anything that isn't a diff line is a note.
export function parseDiff(text: string): DiffRow[] {
  const rows: DiffRow[] = [];
  let o = 0;
  let n = 0;
  let hunk = -1;
  for (const line of String(text).split("\n")) {
    const h = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(line);
    if (h) {
      o = Number(h[1]);
      n = Number(h[2]);
      hunk++;
      rows.push({ kind: "hunk", text: line, hunk });
      continue;
    }
    if (/^(diff --git |index |--- |\+\+\+ )/.test(line)) continue;
    if (hunk < 0 && line.startsWith("+")) {
      // A new file listed without a hunk header.
      hunk = 0;
      o = 0;
      n = 1;
    }
    if (hunk < 0) {
      rows.push({ kind: "note", text: line, hunk });
      continue;
    }
    if (line.startsWith("+")) rows.push({ kind: "add", text: line.slice(1), new: n++, hunk });
    else if (line.startsWith("-")) rows.push({ kind: "del", text: line.slice(1), old: o++, hunk });
    else if (line.startsWith(" ") || line === "")
      rows.push({ kind: "ctx", text: line.slice(1), old: o++, new: n++, hunk });
    else rows.push({ kind: "note", text: line, hunk }); // "\ No newline at end of file", a cut-off marker
  }
  // A trailing empty line from the final newline isn't a line of the file.
  const last = rows[rows.length - 1];
  if (last && last.kind === "ctx" && last.text === "" && text.endsWith("\n")) rows.pop();
  return rows;
}

const sideOf = (r: DiffRow): Side => (r.kind === "del" ? "old" : "new");
const lineOf = (r: DiffRow) => (r.kind === "del" ? r.old : r.new);

// One side's lines of one hunk, in order.
function sideLines(rows: DiffRow[], hunk: number, side: Side) {
  return rows
    .filter(
      (r) =>
        r.hunk === hunk &&
        (side === "old" ? r.kind === "del" || r.kind === "ctx" : r.kind === "add" || r.kind === "ctx"),
    )
    .map((r) => ({ line: (side === "old" ? r.old : r.new) as number, text: r.text }));
}

interface Pick {
  side: Side;
  hunk: number;
  start: number;
  end: number;
}

export function ReviewDiff({
  path,
  oldPath,
  text,
  diff,
  className,
}: {
  path: string; // relative to the repository root
  oldPath?: string | null;
  text: string;
  diff: DiffSpec;
  className?: string;
}) {
  const rows = useMemo(() => parseDiff(text), [text]);
  const view = useReviewThreads(diff);
  const file = view.forFile(path);
  const [pick, setPick] = useState<Pick | null>(null);

  const onPlus = (r: DiffRow, shift: boolean) => {
    const side = sideOf(r);
    const line = lineOf(r)!;
    if (shift && pick && pick.side === side && pick.hunk === r.hunk) setPick({ ...pick, end: line });
    else setPick({ side, hunk: r.hunk, start: line, end: line });
  };
  const picked = (r: DiffRow) => {
    if (!pick || r.hunk !== pick.hunk) return false;
    const l = pick.side === "old" ? (r.kind === "add" ? undefined : r.old) : r.kind === "del" ? undefined : r.new;
    return l != null && l >= Math.min(pick.start, pick.end) && l <= Math.max(pick.start, pick.end);
  };
  const lastPicked = (r: DiffRow) =>
    pick && picked(r) && lineOf(r) === Math.max(pick.start, pick.end) && sideOf(r) === pick.side;

  // Threads go under the row whose line they end on; for an unchanged line, threads on either side.
  const shown = new Set<string>();
  const threadsAt = (r: DiffRow): Placed[] => {
    const keys =
      r.kind === "ctx"
        ? [lineKey("new", r.new!), lineKey("old", r.old!)]
        : r.kind === "add"
          ? [lineKey("new", r.new!)]
          : r.kind === "del"
            ? [lineKey("old", r.old!)]
            : [];
    const out: Placed[] = [];
    for (const k of keys) {
      if (shown.has(k)) continue;
      const list = file.byLine.get(k);
      if (list) {
        shown.add(k);
        out.push(...list);
      }
    }
    return out;
  };

  const body: ReactNode[] = rows.map((r, i) => {
    const line = lineOf(r);
    const commentable = r.kind === "add" || r.kind === "del" || r.kind === "ctx";
    const here = commentable ? threadsAt(r) : [];
    return (
      <div key={i}>
        <div
          className={cn(
            "group/line grid grid-cols-[2.6em_1.3em_1fr] items-start",
            r.kind === "add" && "bg-surface-2 text-text",
            r.kind === "del" && "text-text-3",
            r.kind === "ctx" && "text-text-2",
            (r.kind === "hunk" || r.kind === "note") && "italic text-text-3",
            picked(r) && "shadow-[inset_2px_0_0_var(--text)] !bg-[var(--select)]",
          )}
        >
          <span className="select-none pr-1.5 text-right text-[10.5px] leading-[1.5rem] text-text-3">{line ?? ""}</span>
          <span className="flex h-6 items-center justify-center">
            {commentable && (
              <button
                type="button"
                aria-label={`Comment on ${sideOf(r) === "old" ? "old " : ""}line ${line}`}
                title="Comment on this line (Shift+click to take in the lines up to here)"
                onClick={(e) => onPlus(r, e.shiftKey)}
                className="flex size-[18px] items-center justify-center rounded-[4px] text-text-3 opacity-0 hover:bg-invert hover:text-invert-text focus-visible:opacity-100 group-hover/line:opacity-100"
              >
                <MessageSquarePlus className="size-3" />
              </button>
            )}
          </span>
          <span
            className={cn(
              "min-h-6 whitespace-pre-wrap py-[3px] pr-2 [overflow-wrap:anywhere]",
              r.kind === "del" && "line-through decoration-border-strong",
            )}
          >
            {r.kind === "add" ? "+" : r.kind === "del" ? "-" : r.kind === "ctx" ? " " : ""}
            {r.text}
          </span>
        </div>
        {here.length > 0 && (
          <div className="flex flex-col gap-1.5 border-y border-border bg-side px-2 py-1.5">
            {here.map((p) => (
              <Thread key={p.thread.id} p={p} />
            ))}
          </div>
        )}
        {lastPicked(r) && pick && (
          <div className="border-y border-border bg-side px-2 py-1.5">
            <CommentBox
              placeholder={
                pick.start === pick.end
                  ? `Comment on line ${pick.start}`
                  : `Comment on lines ${Math.min(pick.start, pick.end)}–${Math.max(pick.start, pick.end)}`
              }
              submitLabel="Comment"
              onCancel={() => setPick(null)}
              onSubmit={async (b) => {
                const a = makeAnchor(
                  path,
                  pick.side,
                  sideLines(rows, pick.hunk, pick.side),
                  pick.start,
                  pick.end,
                  diff,
                  oldPath,
                );
                if (a && (await addThread(diff, a, b))) setPick(null);
              }}
            />
          </div>
        )}
      </div>
    );
  });

  // Threads on lines of this file that the diff doesn't show, and threads whose lines have changed.
  const elsewhere = file.all.filter(
    (p) => p.place.state !== "outdated" && !shown.has(lineKey(p.thread.anchor.side, p.place.end)),
  );
  return (
    <div className={cn("font-code text-[11.5px] leading-normal", className)}>
      <div className="max-h-[420px] overflow-auto py-1">{body}</div>
      {(elsewhere.length > 0 || file.outdated.length > 0) && (
        <div className="flex flex-col gap-2 border-t border-border px-2.5 py-2">
          {elsewhere.map((p) => (
            <div key={p.thread.id} className="flex flex-col gap-1">
              <div className="font-ui text-[11.5px] text-text-3">
                Line {p.place.start === p.place.end ? p.place.start : `${p.place.start}–${p.place.end}`} (
                {p.thread.anchor.side}), outside this diff
              </div>
              <Thread p={p} />
            </div>
          ))}
          {file.outdated.map((p) => (
            <OutdatedThread key={p.thread.id} p={p} />
          ))}
        </div>
      )}
    </div>
  );
}
