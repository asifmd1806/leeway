// A canvas in its tab: the page of blocks the agent wrote with canvas_write and canvas_edit (leeway-core's canvas.rs),
// read-only. The backend's `artifacts canvas` gives the page with each media block's artifact, each table that comes
// from a CSV artifact with its text, and each plan block with the chat's live plan. The page is asked for again
// whenever the artifact's hash changes, which it does with every edit.

import { AlertTriangle, CheckCircle2, Circle, CircleDot, Info, MinusCircle, XCircle } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { cn } from "@/lib/cn";
import { CodeBlock, Markdown } from "@/lib/markdown";
import { invoke, mediaUrl } from "@/lib/transport";
import type { Artifact, ArtifactKind, PlanStep } from "@/lib/types";
import { openArtifactTab } from "@/store/workbench";
import { kindIcon, parseTable, timeText } from "./Artifacts";

type Tone = "info" | "pass" | "warn" | "fail";
type State = "todo" | "doing" | "done" | "pass" | "fail" | "skip";

interface Media {
  session: string;
  kind: ArtifactKind;
  title: string;
  mime: string;
  gone: boolean;
}

export interface CanvasBlock {
  id: string;
  type: string;
  v: number;
  title?: string;
  text?: string;
  tone?: Tone;
  lang?: string;
  items?: {
    id?: string;
    text?: string;
    state?: State;
    evidence?: string;
    label?: string;
    value?: string;
  }[];
  columns?: string[];
  rows?: string[][];
  artifact?: string;
  caption?: string;
  media?: Media;
  steps?: PlanStep[];
}

export interface CanvasPage {
  id: string;
  title: string;
  kind: string;
  template?: string;
  version: number;
  blocks: CanvasBlock[];
  created: number;
  updated: number;
  chat: string | null;
}

export function canvasPage(session: string, id: string): Promise<CanvasPage> {
  return invoke<CanvasPage>("artifacts", {
    action: "canvas",
    args: { session, id },
  });
}

const KIND_LABEL: Record<string, string> = {
  plan: "Plan",
  report: "Report",
  notes: "Notes",
  design: "Design",
  doc: "Document",
};

export function CanvasBody({
  a,
  session,
  onFail,
  onOpenMedia,
}: {
  a: Artifact;
  session: string;
  onFail: () => void;
  onOpenMedia?: (session: string, id: string) => void;
}) {
  const [page, setPage] = useState<CanvasPage | null>(null);
  useEffect(() => {
    let live = true;
    canvasPage(session, a.id).then(
      (p) => live && setPage(p),
      () => live && onFail(),
    );
    return () => {
      live = false;
    };
  }, [session, a.id, a.hash]);
  if (!page) return <p className="m-0 px-5 py-4 text-[13px] text-text-3">Loading…</p>;
  return (
    <article className="min-h-full bg-bg px-6 py-5">
      <div className="mx-auto flex max-w-[760px] flex-col gap-4">
        <header className="flex flex-col gap-1 border-b border-border pb-3">
          <span className="text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">
            {KIND_LABEL[page.kind] || page.kind}
          </span>
          <h1 className="m-0 font-chat text-[22px] font-semibold leading-tight text-text">{page.title}</h1>
          <span className="text-[12px] text-text-3">
            Version {page.version} · {timeText(page.updated || page.created)}
          </span>
        </header>
        {page.blocks.map((b) => (
          <section key={b.id} data-block={b.id} className="flex flex-col gap-1.5">
            {b.title && <h2 className="m-0 text-[13px] font-semibold text-text">{b.title}</h2>}
            <BlockBody b={b} onOpenMedia={onOpenMedia} />
          </section>
        ))}
      </div>
    </article>
  );
}

export function BlockBody({ b, onOpenMedia }: { b: CanvasBlock; onOpenMedia?: (session: string, id: string) => void }) {
  switch (b.type) {
    case "markdown":
      return (
        <div className="font-chat text-[14px] leading-[1.6]">
          <Markdown text={b.text || ""} />
        </div>
      );
    case "callout":
      return <Callout tone={b.tone || "info"} text={b.text || ""} />;
    case "code":
      return (
        <div className="md text-[13px]">
          <CodeBlock code={b.text || ""} lang={b.lang} />
        </div>
      );
    case "checklist":
      return (
        <ul className="m-0 flex list-none flex-col gap-1 p-0">
          {(b.items || []).map((it, i) => (
            <li key={it.id || i} className="flex items-start gap-2 text-[13.5px] leading-[1.5]">
              <StateIcon state={it.state || "todo"} />
              <span className="flex min-w-0 flex-col">
                <span
                  className={cn("text-text", it.state === "skip" && "text-text-3 line-through decoration-text-3/60")}
                >
                  {it.text}
                </span>
                {it.evidence && <span className="text-[12px] text-text-3 [overflow-wrap:anywhere]">{it.evidence}</span>}
              </span>
            </li>
          ))}
        </ul>
      );
    case "facts":
      return (
        <dl className="m-0 grid grid-cols-[max-content_1fr] gap-x-4 gap-y-1 text-[13px]">
          {(b.items || []).map((f, i) => (
            <div key={i} className="contents">
              <dt className="text-text-3">{f.label}</dt>
              <dd className="m-0 text-text [overflow-wrap:anywhere]">{f.value}</dd>
            </div>
          ))}
        </dl>
      );
    case "table": {
      if (b.artifact) {
        if (!b.media || b.media.gone || b.text == null) return <Missing b={b} />;
        const sep = b.media.mime.startsWith("text/tab-separated-values") ? "\t" : ",";
        const rows = parseTable(b.text, sep);
        return <Table columns={rows[0] || []} rows={rows.slice(1)} />;
      }
      return <Table columns={b.columns || []} rows={b.rows || []} />;
    }
    case "plan":
      return <PlanSteps steps={b.steps || []} />;
    default:
      return <MediaBlock b={b} onOpenMedia={onOpenMedia} />;
  }
}

const TONE: Record<Tone, { icon: ReactNode; cls: string }> = {
  info: { icon: <Info />, cls: "text-text-2" },
  pass: { icon: <CheckCircle2 />, cls: "change-add" },
  warn: { icon: <AlertTriangle />, cls: "change-mod" },
  fail: { icon: <XCircle />, cls: "change-del" },
};

function Callout({ tone, text }: { tone: Tone; text: string }) {
  const t = TONE[tone] || TONE.info;
  return (
    <div className="flex items-start gap-2.5 rounded-[6px] border border-border bg-surface px-3 py-2.5">
      <span className={cn("mt-[3px] shrink-0 [&>svg]:size-4", t.cls)}>{t.icon}</span>
      <div className="min-w-0 flex-1 font-chat text-[13.5px] leading-[1.55]">
        <Markdown text={text} />
      </div>
    </div>
  );
}

function StateIcon({ state }: { state: State }) {
  const box = "mt-[3px] shrink-0 [&>svg]:size-4";
  switch (state) {
    case "done":
      return (
        <span className={cn(box, "text-text")}>
          <CheckCircle2 />
        </span>
      );
    case "pass":
      return (
        <span className={cn(box, "change-add")}>
          <CheckCircle2 />
        </span>
      );
    case "fail":
      return (
        <span className={cn(box, "change-del")}>
          <XCircle />
        </span>
      );
    case "doing":
      return (
        <span className={cn(box, "text-text")}>
          <CircleDot />
        </span>
      );
    case "skip":
      return (
        <span className={cn(box, "text-text-3")}>
          <MinusCircle />
        </span>
      );
    default:
      return (
        <span className={cn(box, "text-text-3")}>
          <Circle />
        </span>
      );
  }
}

function PlanSteps({ steps }: { steps: PlanStep[] }) {
  if (!steps.length) return <p className="m-0 text-[13px] text-text-3">No plan yet.</p>;
  return (
    <ul className="m-0 flex list-none flex-col gap-1 p-0">
      {steps.map((s, i) => (
        <li key={i} className="flex items-start gap-2 text-[13.5px] leading-[1.5]">
          <StateIcon state={s.status === "done" ? "done" : s.status === "in_progress" ? "doing" : "todo"} />
          <span className={cn("text-text", s.status === "done" && "text-text-2")}>{s.text}</span>
        </li>
      ))}
    </ul>
  );
}

const TABLE_ROWS = 1000;

// A run's state in a table's Status column, drawn with its mark: done, running, queued, failed, skipped.
const RUN_STATE: Record<string, State> = {
  done: "done",
  passed: "pass",
  pass: "pass",
  ok: "pass",
  running: "doing",
  doing: "doing",
  queued: "todo",
  planned: "todo",
  todo: "todo",
  waiting: "todo",
  failed: "fail",
  fail: "fail",
  error: "fail",
  skipped: "skip",
  skip: "skip",
};

function Cell({ text, status }: { text: string; status: boolean }) {
  const state = status ? RUN_STATE[text.trim().toLowerCase()] : undefined;
  if (!state) return <>{text}</>;
  return (
    <span className="inline-flex items-start gap-1.5 whitespace-nowrap [&>span]:mt-[2px] [&>span>svg]:size-3.5">
      <StateIcon state={state} />
      {text}
    </span>
  );
}

// The table fits its panel: short columns (numbers, rates, run states) get a width from their longest value, not their
// header, and columns of text share what is left. Every cell stays on one line with an ellipsis and the whole value on
// hover. Only when even that can't fit does the table scroll, with a scrollbar showing.
function Table({ columns, rows }: { columns: string[]; rows: string[][] }) {
  const shown = rows.slice(0, TABLE_ROWS);
  const count = columns.length || Math.max(0, ...shown.map((r) => r.length));
  const status = Array.from({ length: count }, (_, j) => /^(status|state)$/i.test((columns[j] || "").trim()));
  let text = Array.from({ length: count }, (_, j) => shown.some((r) => /\s/.test((r[j] || "").trim())));
  if (count && !text.some(Boolean)) text = text.map((_, j) => j === count - 1);
  const widths = Array.from({ length: count }, (_, j) => {
    if (text[j]) return undefined;
    // Sized to the values; a longer header gives way with an ellipsis (whole on hover) rather than widen the column.
    const longest = Math.max(Math.min((columns[j] || "").length, 4), ...shown.map((r) => (r[j] || "").trim().length));
    return status[j] ? `calc(${Math.min(longest, 10)}ch + 38px)` : `calc(${Math.min(longest, 14)}ch + 18px)`;
  });
  const fixed = widths.filter(Boolean);
  const minWidth = `calc(${[...fixed, ...text.filter(Boolean).map(() => "3.5rem")].join(" + ") || "0px"})`;
  const pad = { padding: "7px 8px" };
  return (
    <div className="md overflow-x-auto text-[13px] [scrollbar-width:thin]">
      <table style={{ tableLayout: "fixed", minWidth }}>
        <colgroup>
          {widths.map((w, j) => (
            <col key={j} style={w ? { width: w } : undefined} />
          ))}
        </colgroup>
        {!!columns.length && (
          <thead>
            <tr>
              {columns.map((c, i) => (
                <th key={i} style={pad} className="truncate" title={c}>
                  {c}
                </th>
              ))}
            </tr>
          </thead>
        )}
        <tbody>
          {shown.map((r, i) => (
            <tr key={i}>
              {r.map((c, j) => (
                <td key={j} style={pad} className="truncate" title={c || undefined}>
                  <Cell text={c} status={!!status[j]} />
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
      {rows.length > TABLE_ROWS && (
        <p className="m-0 mt-2 text-[12px] text-text-3">
          Showing the first {TABLE_ROWS} rows of {rows.length}.
        </p>
      )}
    </div>
  );
}

function MediaBlock({ b, onOpenMedia }: { b: CanvasBlock; onOpenMedia?: (session: string, id: string) => void }) {
  const m = b.media;
  const [failed, setFailed] = useState(false);
  if (!m || m.gone || !b.artifact) return <Missing b={b} />;
  const src = mediaUrl(m.session, b.artifact);
  const open = () => (onOpenMedia ? onOpenMedia(m.session, b.artifact!) : openArtifactTab(b.artifact!));
  const caption = b.caption && <figcaption className="text-[12px] text-text-3">{b.caption}</figcaption>;
  if (b.type === "image" && m.kind === "image" && !failed)
    return (
      <figure className="m-0 flex flex-col gap-1.5">
        <button type="button" onClick={open} className="block self-start" aria-label={`Open ${m.title}`}>
          <img
            src={src}
            alt={b.caption || m.title}
            onError={() => setFailed(true)}
            className="block max-h-[420px] max-w-full rounded-[4px] border border-border bg-surface"
          />
        </button>
        {caption}
      </figure>
    );
  if (b.type === "video" && m.kind === "video" && !failed)
    return (
      <figure className="m-0 flex flex-col gap-1.5">
        <video
          src={src}
          controls
          preload="metadata"
          onError={() => setFailed(true)}
          className="max-h-[420px] max-w-full rounded-[4px] bg-black"
        />
        {caption}
      </figure>
    );
  if (b.type === "audio" && m.kind === "audio" && !failed)
    return (
      <figure className="m-0 flex flex-col gap-1.5">
        <audio src={src} controls preload="metadata" onError={() => setFailed(true)} className="w-full max-w-[420px]" />
        {caption}
      </figure>
    );
  return (
    <figure className="m-0 flex flex-col gap-1.5">
      <button
        type="button"
        onClick={open}
        className="flex items-center gap-2.5 self-start rounded-[6px] border border-border bg-surface px-3 py-2 text-left hover:bg-surface-2"
      >
        <span className="text-text-3 [&>svg]:size-4">{kindIcon(m.kind)}</span>
        <span className="text-[13px] text-text">{m.title}</span>
      </button>
      {caption}
    </figure>
  );
}

function Missing({ b }: { b: CanvasBlock }) {
  return (
    <div className="rounded-[6px] border border-dashed border-border px-3 py-2 text-[12.5px] text-text-3">
      {b.media?.title || b.artifact} is gone.
    </div>
  );
}
