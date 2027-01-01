import { workspaceKey } from "@/lib/workspace";
// The Security workbench's Reports (view "reports", the app's own; store/security.ts): a flat list of the project's
// reports beside the one that is open, or, in a narrow panel, the list until a report is picked. A report is a page of
// canvas blocks written freely; its live parts (severity counts, findings and assessments tables, one finding, the
// scope and rules) are drawn from the engagement and the assessment files, and Update writes the ones that no longer
// match again. New report puts a request in the message box; the agent writes the report.
import { ArrowLeft, FileText, Layers, MessageSquare, Plus, RefreshCw } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { BlockBody, type CanvasBlock } from "@/components/side/Canvas";
import { Button } from "@/components/ui/button";
import { Caption, Empty } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { ago } from "@/lib/format";
import { fillInput, useApp } from "@/store/app";
import { loadReport, loadReports, updateReport, useRep, type Report, type ReportBrief } from "@/store/security";
import { toast } from "@/store/toast";
import { Dot, Severity, Verified } from "./AssessmentsView";

// From 680px wide the list and the open report sit side by side (the class names are written out whole so the
// stylesheet has them).

export function ReportsView() {
  const list = useRep((s) => s.list);
  const error = useRep((s) => s.error);
  const project = useApp(workspaceKey);
  const chat = useApp((s) => !!s.worker);
  const [sel, setSel] = useState<string | null>(null);

  useEffect(() => {
    setSel(null);
    void loadReports();
  }, [project]);

  const newReport = () => fillInput("Write a new report on ");
  if (!project)
    return (
      <Pad>
        <Empty>Reports belong to a project. Open a chat in a security project to see them.</Empty>
      </Pad>
    );
  if (error && !list)
    return (
      <Pad>
        <Empty>{error}</Empty>
      </Pad>
    );
  if (!list)
    return (
      <Pad>
        <Empty>Loading…</Empty>
      </Pad>
    );
  if (!list.length)
    return (
      <Pad>
        <Empty>No reports yet. Ask the agent to write one, for the whole engagement or any part of it.</Empty>
        <Button size="sm" className="mt-3" disabled={!chat} onClick={newReport}>
          <Plus /> New report
        </Button>
      </Pad>
    );
  const picked = list.find((r) => r.id === sel);
  // In a wide panel a report is always open: the one picked, or the first.
  const shown = picked || list[0];
  return (
    <div className="@container/rp h-full min-h-0">
      <div className={"grid h-full min-h-0 grid-cols-1 @[680px]/rp:grid-cols-[208px_minmax(0,1fr)]"}>
        <nav
          aria-label="Reports"
          className={cn(
            "min-h-0 flex-col overflow-y-auto border-border bg-side px-2 pb-3 pt-3 @[680px]/rp:border-r",
            picked ? "hidden @[680px]/rp:flex" : "flex",
          )}
        >
          <div className="mb-1.5 flex items-center gap-1 pl-2">
            <Caption className="flex-1">Reports</Caption>
            <Tip label="New report">
              <Button variant="ghost" size="act" aria-label="New report" disabled={!chat} onClick={newReport}>
                <Plus />
              </Button>
            </Tip>
          </div>
          {list.map((r) => (
            <Item key={r.id} r={r} on={r.id === shown.id} onPick={() => setSel(r.id)} />
          ))}
          <button
            type="button"
            disabled={!chat}
            onClick={newReport}
            className="mt-0.5 flex items-center gap-2 rounded-[7px] px-2 py-1.5 text-left text-[13px] text-text-3 hover:enabled:bg-surface-2 hover:enabled:text-text disabled:opacity-50 [&_svg]:size-3.5"
          >
            <Plus /> New report
          </button>
        </nav>
        <div className={cn("min-h-0 min-w-0 flex-col", picked ? "flex" : "hidden @[680px]/rp:flex")}>
          <Page brief={shown} onBack={() => setSel(null)} />
        </div>
      </div>
    </div>
  );
}

const Pad = ({ children }: { children: ReactNode }) => (
  <div className="h-full overflow-y-auto px-4 pb-4 pt-3">{children}</div>
);

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

function Item({ r, on, onPick }: { r: ReportBrief; on: boolean; onPick: () => void }) {
  const old = r.stale.length;
  return (
    <button
      type="button"
      onClick={onPick}
      aria-current={on || undefined}
      className={cn(
        "mb-0.5 flex w-full flex-col gap-0.5 rounded-[7px] px-2 py-1.5 text-left",
        on ? "bg-surface-2" : "hover:bg-surface-2/60",
      )}
    >
      <span className="flex min-w-0 items-center gap-2 text-[13px] font-medium text-text [&_svg]:size-3.5 [&_svg]:shrink-0 [&_svg]:text-text-2">
        <FileText />
        <span className="truncate" title={r.title}>
          {r.title}
        </span>
      </span>
      <span className="truncate pl-[22px] text-[11.5px] text-text-3">
        {old ? `${plural(old, "live part")} out of date` : `Edited ${ago(r.updated)}`}
      </span>
    </button>
  );
}

function Page({ brief, onBack }: { brief: ReportBrief; onBack: () => void }) {
  const page = useRep((s) => s.pages[brief.id]);
  const chat = useApp((s) => !!s.worker);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    void loadReport(brief.id).catch((e) => toast(String(e)));
  }, [brief.id, brief.version]);

  const r: Report | ReportBrief = page || brief;
  const old = r.stale.length;
  const live = Object.keys(r.live).length;
  const update = async () => {
    setBusy(true);
    try {
      await updateReport(brief.id);
    } catch (e) {
      toast(String(e));
    } finally {
      setBusy(false);
    }
  };
  // The bar's line, and a shorter one for a narrow panel.
  const line = !live
    ? "No live parts"
    : old
      ? `${plural(old, "live part")} out of date`
      : `${plural(live, "live part")}, up to date`;
  const short = !live ? "No live parts" : old ? `${old} out of date` : "Up to date";

  return (
    <>
      <div className="@container/bar flex items-center gap-2 border-b border-border bg-surface px-3 py-1.5 text-[12.5px] text-text-2">
        <Tip label="All reports">
          <Button variant="ghost" size="act" aria-label="All reports" className="@[680px]/rp:hidden" onClick={onBack}>
            <ArrowLeft />
          </Button>
        </Tip>
        <Layers className="hidden size-3.5 shrink-0 text-text-3 @[420px]/bar:block" aria-hidden />
        <span className="min-w-0 flex-1 truncate" title={`${line} · edited ${ago(r.updated)}`}>
          <span className="@[420px]/bar:hidden">{short}</span>
          <span className="hidden @[420px]/bar:inline">
            {line} · {ago(r.updated)}
          </span>
        </span>
        {chat && (
          <Tip label="Ask about this report">
            <Button
              variant="ghost"
              size="act"
              aria-label="Ask about this report"
              className="hidden @[360px]/bar:inline-flex"
              onClick={() => fillInput(`About the report "${r.title}" (${r.id}): `)}
            >
              <MessageSquare />
            </Button>
          </Tip>
        )}
        {!!live && (
          <Button
            size="sm"
            variant={old ? "primary" : "outline"}
            disabled={!old || busy}
            onClick={() => void update()}
            className="h-[26px] [&_svg]:size-3.5"
          >
            <RefreshCw className={cn(busy && "animate-spin")} /> Update
          </Button>
        )}
      </div>
      <div className="@container/sheet min-h-0 flex-1 overflow-y-auto bg-surface px-3 py-4 @[480px]/sheet:px-5 @[480px]/sheet:py-5">
        <article className="mx-auto max-w-[680px] rounded-[10px] border border-border bg-bg px-5 py-6 @[480px]/sheet:px-8 @[480px]/sheet:py-7">
          <div className="flex flex-col gap-4">
            <header className="flex flex-col gap-1">
              <Caption>Report</Caption>
              <h1 className="m-0 font-chat text-[22px] font-semibold leading-tight text-text">{r.title}</h1>
            </header>
            {!page ? (
              <p className="m-0 text-[13px] text-text-3">Loading…</p>
            ) : !page.blocks.length ? (
              <p className="m-0 text-[13px] text-text-3">Nothing in this report yet. Ask the agent to write it.</p>
            ) : (
              page.blocks.map((b) => <Block key={b.id} b={b} report={page} />)
            )}
          </div>
        </article>
      </div>
    </>
  );
}

function Block({ b, report }: { b: CanvasBlock; report: Report }) {
  const live = report.live[b.id];
  const old = report.stale.includes(b.id);
  return (
    <section data-block={b.id} className="flex flex-col gap-1.5">
      {(b.title || old) && (
        <div className="flex items-baseline gap-2">
          {b.title && <h2 className="m-0 min-w-0 flex-1 text-[15px] font-semibold text-text">{b.title}</h2>}
          {old && (
            <span className={cn("whitespace-nowrap text-[11.5px] text-text-3", !b.title && "ml-auto")}>
              Out of date
            </span>
          )}
        </div>
      )}
      {live?.part === "counts" && b.type === "facts" ? (
        <Counts b={b} />
      ) : live?.part === "findings" && b.type === "table" ? (
        <FindingRows b={b} />
      ) : live?.part === "assessments" && b.type === "table" ? (
        <AssessmentRows b={b} />
      ) : (
        <BlockBody b={b} />
      )}
    </section>
  );
}

// Severity counts as cards, worst first: the four from critical to low, info only when there is some, then how many
// were confirmed.
function Counts({ b }: { b: CanvasBlock }) {
  const items = b.items || [];
  const n = (label: string) => items.find((i) => i.label?.toLowerCase() === label)?.value || "0";
  const sev = ["critical", "high", "medium", "low", ...(n("info") !== "0" ? ["info"] : [])];
  const confirmed = items.find((i) => i.label?.toLowerCase() === "confirmed")?.value;
  return (
    <div className="flex flex-col gap-1.5">
      <div className="grid grid-cols-2 gap-2 @[420px]/sheet:grid-cols-4">
        {sev.map((s) => (
          <div key={s} className="rounded-[8px] border border-border px-3 py-2">
            <b
              className={cn(
                "block text-[21px] font-semibold leading-tight",
                s === "critical" && n(s) !== "0" ? "text-[var(--change-del)]" : "text-text",
              )}
            >
              {n(s)}
            </b>
            <Severity s={s} />
          </div>
        ))}
      </div>
      {confirmed && <span className="text-[12.5px] text-text-3">Confirmed: {confirmed}</span>}
    </div>
  );
}

// A live findings or assessments table as rows that wrap, so a narrow page keeps every word: the id and the title on
// one line, the rest under it. The cells are read by their column's name.
const cell = (b: CanvasBlock, row: string[], name: string) => {
  const i = (b.columns || []).indexOf(name);
  const v = i < 0 ? "" : row[i] || "";
  return v === "–" ? "" : v;
};

const Rows = ({ children }: { children: ReactNode }) => <ul className="m-0 flex list-none flex-col p-0">{children}</ul>;

function Row({ id, title, children }: { id: string; title: string; children: ReactNode }) {
  return (
    <li className="flex flex-col gap-1 border-t border-border py-2 first:border-t-0 first:pt-0">
      <span className="flex items-baseline gap-2 text-[13.5px] leading-snug">
        <span className="shrink-0 font-mono text-[12px] text-text-3">{id}</span>
        <span className="min-w-0 font-medium text-text">{title}</span>
      </span>
      <span className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[12.5px] text-text-2">{children}</span>
    </li>
  );
}

function FindingRows({ b }: { b: CanvasBlock }) {
  const rows = b.rows || [];
  if (!rows.length) return <p className="m-0 text-[13px] text-text-3">No findings.</p>;
  return (
    <Rows>
      {rows.map((row, i) => {
        const c = (n: string) => cell(b, row, n);
        return (
          <Row key={c("ID") || i} id={c("ID")} title={c("Finding")}>
            <Severity s={c("Severity")} />
            {c("Target") && <span className="font-mono text-[12px] [overflow-wrap:anywhere]">{c("Target")}</span>}
            <Verified v={c("Verified")} />
            {c("Assessments") && <span className="text-text-3">{c("Assessments")}</span>}
          </Row>
        );
      })}
    </Rows>
  );
}

function AssessmentRows({ b }: { b: CanvasBlock }) {
  const rows = b.rows || [];
  if (!rows.length) return <p className="m-0 text-[13px] text-text-3">No assessments.</p>;
  return (
    <Rows>
      {rows.map((row, i) => {
        const c = (n: string) => cell(b, row, n);
        return (
          <Row key={c("ID") || i} id={c("ID")} title={c("Assessed")}>
            {c("Target") && <span className="font-mono text-[12px] [overflow-wrap:anywhere]">{c("Target")}</span>}
            <span className="inline-flex items-center gap-1.5">
              <Dot status={c("Status")} />
              {c("Status") || "No status"}
            </span>
            {c("Findings") && <span className="text-text-3">Findings: {c("Findings")}</span>}
          </Row>
        );
      })}
    </Rows>
  );
}
