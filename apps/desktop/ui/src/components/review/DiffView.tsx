// One file's diff, unified (one column, removed lines above the lines that replace them) or split (the base on the
// left, the compared side on the right). Lines are numbered on each side and carry their anchor (see addons.ts) as
// `data-anchor`, so features built on the review can find, mark and annotate a line.
//
// With `stage` (the uncommitted changes), each changed line starts with a box that says whether it is staged, and a
// click on it stages or unstages that line (Shift+click, every changed line from the last one clicked); each hunk's
// header holds what can be done to the whole hunk.

import { Fragment, useMemo, type ReactNode } from "react";
import { cn } from "@/lib/cn";
import { highlight } from "@/lib/markdown";
import type { DiffLine, FileDiff, Hunk, ReviewLayout } from "@/store/compare";
import { anchorKey, anchorOf, useReviewAddons, type LineAnchor, type ReviewAddon, type ReviewContext } from "./addons";
import { changedWords, partners, type Piece } from "./words";

// The language a file's extension suggests, for the highlighter.
export function langOf(path: string): string {
  const name = path.split("/").pop() || "";
  if (/^(Makefile|makefile|GNUmakefile)$/.test(name)) return "make";
  if (name === "Dockerfile") return "dockerfile";
  const ext = name.includes(".") ? name.split(".").pop()!.toLowerCase() : "";
  return (
    ({ mts: "ts", cts: "ts", pyi: "py", hh: "hpp", cxx: "cpp", bash: "sh", jsonl: "json" } as Record<string, string>)[
      ext
    ] || ext
  );
}

// The unchanged lines a hunk leaves out before it (between the previous hunk and this one).
function hiddenBefore(h: Hunk, prev: Hunk | undefined): number {
  const from = prev ? prev.old_start + prev.old_lines : 1;
  return Math.max(0, h.old_start - from);
}

interface Props {
  diff: FileDiff;
  layout: ReviewLayout;
  ctx: ReviewContext;
  whole: boolean;
  onShowAll: () => void;
  // Keep each line on one row and scroll sideways, for a narrow column where wrapping would break most lines.
  nowrap?: boolean;
  // Mark the words that changed between a removed line and the line that replaces it.
  words?: boolean;
  // Text searched for in the changes: lines that hold it carry `data-match`.
  find?: string;
  stage?: StageHooks;
}

// Staging lines from the diff: whether a changed line is staged, what a click on its box does, and the hunk's actions.
export interface StageHooks {
  state: (l: DiffLine) => "staged" | "unstaged" | null;
  toggle: (l: DiffLine, range: boolean) => void;
  hunk: (h: Hunk) => ReactNode;
}

// What a row needs besides its line: the pieces of its changed words, and whether it holds the searched text.
interface Marks {
  words: Map<DiffLine, Piece[]>;
  find: string;
}

export function DiffView({ diff, layout, ctx, whole, onShowAll, nowrap, words, find, stage }: Props) {
  const addons = useReviewAddons();
  const lang = langOf(diff.path);
  const wordMap = useMemo(() => {
    const m = new Map<DiffLine, Piece[]>();
    if (!words) return m;
    for (const h of diff.hunks)
      for (const [a, b] of partners(h.lines)) {
        if (a.kind !== "del" || m.has(a)) continue;
        const w = changedWords(a.text, b.text);
        if (w) {
          m.set(a, w[0]);
          m.set(b, w[1]);
        }
      }
    return m;
  }, [diff, words]);
  const marks: Marks = { words: wordMap, find: (find || "").trim().toLowerCase() };
  if (diff.binary) return <Note>This is a binary file, so there are no lines to show.</Note>;
  if (!diff.hunks.length)
    return (
      <Note>
        {diff.old_path
          ? "Renamed without changes to its content."
          : "No changes to the content (only the file's mode or kind changed)."}
      </Note>
    );
  const gutter = addons.filter((a) => a.gutter);
  const split = layout === "split";
  const cols = (split ? 4 + (gutter.length ? 2 : 0) : 3 + (gutter.length ? 1 : 0)) + (stage ? (split ? 2 : 1) : 0);
  return (
    <div className="review-diff overflow-x-auto">
      <table
        className={cn(
          nowrap ? "w-max min-w-full" : "w-full",
          "border-collapse font-code text-[var(--size-code)] leading-[1.55]",
          split && !nowrap && "table-fixed",
        )}
      >
        {split && (
          <colgroup>
            {stage && <col className="w-[20px]" />}
            <col className="w-[52px]" />
            {!!gutter.length && <col className="w-[22px]" />}
            <col />
            {stage && <col className="w-[20px]" />}
            <col className="w-[52px]" />
            {!!gutter.length && <col className="w-[22px]" />}
            <col />
          </colgroup>
        )}
        <tbody>
          {diff.hunks.map((h, i) => {
            const hidden = hiddenBefore(h, diff.hunks[i - 1]);
            return (
              <Fragment key={i}>
                {(((hidden > 0 || h.section) && !whole) || stage) && (
                  <tr className="review-hunk">
                    <td colSpan={cols} className="px-3 py-1 font-ui text-[12px] text-text-3">
                      {stage && <span className="float-right flex gap-2">{stage.hunk(h)}</span>}
                      {hidden > 0 && !whole && (
                        <button
                          type="button"
                          className="mr-3 underline decoration-border-strong underline-offset-2 hover:text-text"
                          onClick={onShowAll}
                        >
                          {hidden} unchanged line{hidden === 1 ? "" : "s"} hidden
                        </button>
                      )}
                      {h.section && <span className="font-code">{h.section}</span>}
                    </td>
                  </tr>
                )}
                {split ? (
                  <SplitRows
                    hunk={h}
                    path={diff.path}
                    lang={lang}
                    ctx={ctx}
                    addons={addons}
                    gutter={gutter}
                    cols={cols}
                    nowrap={nowrap}
                    marks={marks}
                    stage={stage}
                  />
                ) : (
                  h.lines.map((l, j) => (
                    <UnifiedRow
                      key={j}
                      l={l}
                      path={diff.path}
                      lang={lang}
                      ctx={ctx}
                      addons={addons}
                      gutter={gutter}
                      cols={cols}
                      nowrap={nowrap}
                      marks={marks}
                      stage={stage}
                    />
                  ))
                )}
              </Fragment>
            );
          })}
        </tbody>
      </table>
      {diff.truncated && <Note>This diff is too long to show in full; the rest is cut.</Note>}
    </div>
  );
}

const Note = ({ children }: { children: ReactNode }) => (
  <p className="m-0 px-3 py-2.5 text-[12.5px] text-text-3">{children}</p>
);

const sign = (k: DiffLine["kind"]) => (k === "add" ? "+" : k === "del" ? "−" : " ");
const rowTone = (k: DiffLine["kind"] | "empty") =>
  k === "add" ? "review-add" : k === "del" ? "review-del" : k === "empty" ? "review-empty" : "";

// The box before a changed line: filled when the line is staged.
function StageCell({ l, stage }: { l: DiffLine | null; stage?: StageHooks }) {
  if (!stage) return null;
  const st = l && l.kind !== "context" ? stage.state(l) : null;
  return (
    <td className="review-stage w-[20px] select-none p-0 text-center align-top">
      {st && l && (
        <button
          type="button"
          role="checkbox"
          aria-checked={st === "staged"}
          aria-label={`${st === "staged" ? "Unstage" : "Stage"} line ${l.kind === "add" ? l.new : l.old}`}
          title={st === "staged" ? "Unstage this line" : "Stage this line"}
          onClick={(e) => stage.toggle(l, e.shiftKey)}
          className={cn(
            "mt-[4px] inline-block size-[11px] rounded-[2px] border border-text-3 align-top",
            st === "staged" && "border-accent bg-accent",
          )}
        />
      )}
    </td>
  );
}

function Num({ n }: { n?: number }) {
  return <td className="review-num select-none px-2 text-right align-top text-[0.92em] text-text-3">{n ?? ""}</td>;
}

function GutterCell({
  a,
  l,
  ctx,
  gutter,
}: {
  a: LineAnchor | null;
  l: DiffLine | null;
  ctx: ReviewContext;
  gutter: ReviewAddon[];
}) {
  if (!gutter.length) return null;
  return (
    <td className="review-gutter w-[22px] select-none p-0 align-top">
      {a && l && (
        <span className="flex flex-col items-center">
          {gutter.map((g) => (
            <button
              key={g.id}
              type="button"
              aria-label={`${g.gutter!.label}: ${a.path} line ${a.line}`}
              title={g.gutter!.label}
              className="review-gutter-btn mt-[2px] inline-flex size-[18px] items-center justify-center rounded-[4px] bg-invert text-invert-text [&_svg]:size-3"
              onClick={() => g.gutter!.onSelect(a, ctx, l)}
            >
              {g.gutter!.icon ?? "+"}
            </button>
          ))}
        </span>
      )}
    </td>
  );
}

function Code({ l, lang, pieces }: { l: DiffLine; lang: string; pieces?: Piece[] }) {
  return (
    <>
      {pieces
        ? pieces.map((p, i) =>
            p.changed ? (
              <span key={i} className="review-word">
                {highlight(p.text, lang)}
              </span>
            ) : (
              <Fragment key={i}>{highlight(p.text, lang)}</Fragment>
            ),
          )
        : l.text
          ? highlight(l.text, lang)
          : " "}
      {l.no_newline && (
        <span className="ml-2 select-none font-ui text-[11px] text-text-3" title="No newline at end of file">
          ⏎̸
        </span>
      )}
    </>
  );
}

function Below({
  a,
  l,
  ctx,
  addons,
  cols,
}: {
  a: LineAnchor;
  l: DiffLine;
  ctx: ReviewContext;
  addons: ReviewAddon[];
  cols: number;
}) {
  const parts = addons
    .map((x) => ({ id: x.id, node: x.belowLine?.(a, ctx, l) }))
    .filter((x) => x.node != null && x.node !== false)
    .map((x) => <Fragment key={x.id}>{x.node}</Fragment>);
  if (!parts.length) return null;
  return (
    <tr className="review-below">
      <td colSpan={cols} className="p-0 font-ui">
        {parts}
      </td>
    </tr>
  );
}

interface RowProps {
  l: DiffLine;
  path: string;
  lang: string;
  ctx: ReviewContext;
  addons: ReviewAddon[];
  gutter: ReviewAddon[];
  cols: number;
  nowrap?: boolean;
  marks: Marks;
  stage?: StageHooks;
}

const matches = (l: DiffLine | null, m: Marks) => (m.find && l?.text.toLowerCase().includes(m.find) ? "" : undefined);

function UnifiedRow({ l, path, lang, ctx, addons, gutter, cols, nowrap, marks, stage }: RowProps) {
  const a = anchorOf(path, l);
  return (
    <>
      <tr
        className={cn("review-line group/line", rowTone(l.kind))}
        data-anchor={anchorKey(a)}
        data-match={matches(l, marks)}
      >
        <StageCell l={l} stage={stage} />
        <Num n={l.old} />
        <Num n={l.new} />
        <GutterCell a={a} l={l} ctx={ctx} gutter={gutter} />
        <td
          className={cn(
            "review-code pr-3 align-top",
            nowrap ? "whitespace-pre" : "whitespace-pre-wrap pl-[1.4em] -indent-[1.4em] [overflow-wrap:anywhere]",
          )}
        >
          <span className="review-sign inline-block w-[1.4em] select-none indent-0 text-center">{sign(l.kind)}</span>
          <Code l={l} lang={lang} pieces={marks.words.get(l)} />
        </td>
      </tr>
      <Below a={a} l={l} ctx={ctx} addons={addons} cols={cols} />
    </>
  );
}

// Pairs each run of removed lines with the added lines that follow it, row by row; unchanged lines sit on both sides.
export function pairLines(lines: DiffLine[]): [DiffLine | null, DiffLine | null][] {
  const rows: [DiffLine | null, DiffLine | null][] = [];
  let i = 0;
  while (i < lines.length) {
    const l = lines[i];
    if (l.kind === "context") {
      rows.push([l, l]);
      i++;
      continue;
    }
    const dels: DiffLine[] = [];
    const adds: DiffLine[] = [];
    while (i < lines.length && lines[i].kind === "del") dels.push(lines[i++]);
    while (i < lines.length && lines[i].kind === "add") adds.push(lines[i++]);
    for (let k = 0; k < Math.max(dels.length, adds.length); k++) rows.push([dels[k] ?? null, adds[k] ?? null]);
  }
  return rows;
}

function SplitRows({
  hunk,
  path,
  lang,
  ctx,
  addons,
  gutter,
  cols,
  nowrap,
  marks,
  stage,
}: Omit<RowProps, "l"> & { hunk: Hunk }) {
  const wrap = nowrap ? "whitespace-pre" : "whitespace-pre-wrap [overflow-wrap:anywhere]";
  return (
    <>
      {pairLines(hunk.lines).map(([left, right], i) => {
        const la = left
          ? left.kind === "context"
            ? { path, side: "old" as const, line: left.old ?? 0, other: left.new }
            : anchorOf(path, left)
          : null;
        const ra = right ? anchorOf(path, right) : null;
        const leftKind = left ? (left.kind === "context" ? "context" : "del") : "empty";
        const rightKind = right ? (right.kind === "context" ? "context" : "add") : "empty";
        return (
          <Fragment key={i}>
            <tr className="review-line group/line" data-match={matches(left, marks) ?? matches(right, marks)}>
              <StageCell l={left} stage={stage} />
              <Num n={left?.old} />
              <GutterCell a={la} l={left} ctx={ctx} gutter={gutter} />
              <td
                className={cn("review-code border-r border-border pl-3 pr-2 align-top", wrap, rowTone(leftKind))}
                data-anchor={la ? anchorKey(la) : undefined}
              >
                {left && <Code l={left} lang={lang} pieces={marks.words.get(left)} />}
              </td>
              <StageCell l={right} stage={stage} />
              <Num n={right?.new} />
              <GutterCell a={ra} l={right} ctx={ctx} gutter={gutter} />
              <td
                className={cn("review-code pl-3 pr-2 align-top", wrap, rowTone(rightKind))}
                data-anchor={ra ? anchorKey(ra) : undefined}
              >
                {right && <Code l={right} lang={lang} pieces={marks.words.get(right)} />}
              </td>
            </tr>
            {left && left.kind === "del" && la && <Below a={la} l={left} ctx={ctx} addons={addons} cols={cols} />}
            {right && ra && <Below a={ra} l={right} ctx={ctx} addons={addons} cols={cols} />}
          </Fragment>
        );
      })}
    </>
  );
}
