import { workspaceKey } from "@/lib/workspace";
// The Security workbench's Assessments (view "assessments", the app's own; store/security.ts): the project's assessment
// files as a table, or as a grid of what was assessed on which target. The agent writes them with its tools and the
// person may edit them by hand; this view only reads them. A row opens to the file as it was written and its findings.
import { Check, ChevronRight, FileText, Search } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Caption, Empty, Segmented } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { cn } from "@/lib/cn";
import { Markdown } from "@/lib/markdown";
import { useApp } from "@/store/app";
import {
  findingsOf,
  KIND_LABEL,
  loadAssessments,
  rank,
  useAsm,
  type Assessment,
  type Finding,
  type Target,
  type Work,
} from "@/store/security";
import { openFileTab } from "@/store/workbench";
import { breakable } from "./EngagementView";

type Mode = "table" | "coverage";

export function AssessmentsView() {
  const w = useAsm((s) => s.work);
  const error = useAsm((s) => s.error);
  const project = useApp(workspaceKey);
  const [mode, setMode] = useState<Mode>("table");
  const [open, setOpen] = useState<string | null>(null);

  useEffect(() => {
    setOpen(null);
    void loadAssessments();
  }, [project]);

  if (!project)
    return (
      <Pad>
        <Empty>Assessments belong to a project. Open a chat in a security project to see them.</Empty>
      </Pad>
    );
  if (error && !w)
    return (
      <Pad>
        <Empty>{error}</Empty>
      </Pad>
    );
  if (!w)
    return (
      <Pad>
        <Empty>Loading…</Empty>
      </Pad>
    );
  if (!w.assessments.length)
    return (
      <Pad>
        <Empty>
          No assessments yet. Ask the agent to record what it assessed on a target, and each one shows here as a row.
        </Empty>
      </Pad>
    );
  return (
    <div className="flex h-full min-h-0 flex-col">
      {mode === "table" ? (
        <Table w={w} open={open} setOpen={setOpen} mode={<ModeSwitch mode={mode} setMode={setMode} />} />
      ) : (
        <Coverage
          w={w}
          mode={<ModeSwitch mode={mode} setMode={setMode} />}
          onPick={(id) => {
            setOpen(id);
            setMode("table");
          }}
        />
      )}
    </div>
  );
}

const Pad = ({ children }: { children: ReactNode }) => (
  <div className="h-full overflow-y-auto px-4 pb-4 pt-3">{children}</div>
);

const ModeSwitch = ({ mode, setMode }: { mode: Mode; setMode: (m: Mode) => void }) => (
  <Segmented
    label="Show assessments as"
    value={mode}
    onChange={setMode}
    options={[
      { value: "table", label: "Table" },
      { value: "coverage", label: "Coverage" },
    ]}
  />
);

// ---- small marks ------------------------------------------------------------------------------------------------------

const SEV_LABEL = ["Info", "Low", "Medium", "High", "Critical"];
const cap = (s: string) => (s ? s[0].toUpperCase() + s.slice(1) : s);

// Four bars, as many filled as the severity is bad; critical in red.
export function Severity({ s, label = true }: { s: string; label?: boolean }) {
  const n = rank(s);
  const crit = n === 4;
  return (
    <span
      className={cn(
        "inline-flex items-center gap-1.5 whitespace-nowrap text-[12.5px] font-medium",
        crit && "text-[var(--change-del)]",
      )}
      title={`Severity: ${SEV_LABEL[n] || s}`}
    >
      <span className="inline-flex h-3 items-end gap-[2px]" aria-hidden>
        {[5, 7, 10, 12].map((h, i) => (
          <i
            key={i}
            style={{ height: h }}
            className={cn(
              "w-[3px] rounded-[1px]",
              crit ? "bg-[var(--change-del)]" : i < n ? "bg-text" : "bg-border-strong",
            )}
          />
        ))}
      </span>
      {label && (SEV_LABEL[n] || cap(s))}
    </span>
  );
}

// Done fills the dot, in progress half fills it, anything else (planned) is a dashed ring.
export function Dot({ status }: { status: string }) {
  const s = status.toLowerCase();
  return (
    <span
      aria-hidden
      className={cn(
        "inline-block size-[9px] shrink-0 rounded-full border-[1.5px]",
        s === "done"
          ? "border-text bg-text"
          : s === "in progress"
            ? "border-text-2 bg-[linear-gradient(90deg,var(--text-2)_50%,transparent_50%)]"
            : "border-dashed border-text-3",
      )}
    />
  );
}

const Status = ({ status }: { status: string }) => (
  <span className="inline-flex items-center gap-1.5 whitespace-nowrap text-[12.5px] text-text-2">
    <Dot status={status} />
    {cap(status) || "No status"}
  </span>
);

export function Verified({ v }: { v: string }) {
  const sure = v.toLowerCase() === "confirmed";
  return (
    <span
      className={cn(
        "inline-flex h-5 items-center gap-1 whitespace-nowrap rounded-full px-2 text-[11.5px] font-medium [&_svg]:size-[11px]",
        sure ? "bg-invert text-invert-text" : "border border-dashed border-border-strong text-text-3",
      )}
    >
      {sure && <Check strokeWidth={2.4} />}
      {cap(v) || "Not said"}
    </span>
  );
}

const planned = (a: Assessment) => a.status.toLowerCase() === "planned";

function Outcome({ a, fs }: { a: Assessment; fs: Finding[] }) {
  if (planned(a) && !fs.length) return <span className="text-[12.5px] text-text-3">Not started</span>;
  if (!fs.length)
    return (
      <span className="inline-flex items-center gap-1.5 whitespace-nowrap text-[12.5px] [&_svg]:size-[13px]">
        <Check strokeWidth={2.2} /> No findings
      </span>
    );
  return (
    <span className="inline-flex items-center gap-1.5 whitespace-nowrap text-[12.5px]">
      <Severity s={fs[0].severity} label={false} />
      {fs.length} finding{fs.length > 1 ? "s" : ""}
      {a.status.toLowerCase() === "in progress" && <span className="text-text-3">so far</span>}
    </span>
  );
}

// ---- table ------------------------------------------------------------------------------------------------------------

const ALL = "\u0000all";
// ID, what was assessed (with its target), status and outcome, and the opener. In a narrow panel (the side panel's
// usual width) the status and outcome go on a line under the target; from 512px they get a column of their own.
const COLS =
  "grid grid-cols-[38px_minmax(0,1fr)_14px] gap-x-2 @lg:grid-cols-[46px_minmax(0,1fr)_auto_14px] @lg:gap-x-2.5";

function Table({
  w,
  open,
  setOpen,
  mode,
}: {
  w: Work;
  open: string | null;
  setOpen: (id: string | null) => void;
  mode: ReactNode;
}) {
  const [query, setQuery] = useState("");
  const [target, setTarget] = useState(ALL);
  const [status, setStatus] = useState(ALL);

  const targets = useMemo(() => [...new Set(w.assessments.map((a) => a.target))], [w]);
  const statuses = useMemo(() => [...new Set(w.assessments.map((a) => a.status.toLowerCase()))], [w]);
  const q = query.trim().toLowerCase();
  const rows = w.assessments.filter((a) => {
    if (target !== ALL && a.target !== target) return false;
    if (status !== ALL && a.status.toLowerCase() !== status) return false;
    if (!q) return true;
    const hay = [
      a.id,
      a.target,
      a.assessed,
      a.status,
      a.text,
      ...findingsOf(w, a.id).flatMap((f) => [f.id, f.title, f.cve]),
    ]
      .join("\n")
      .toLowerCase();
    return hay.includes(q);
  });

  const count = (s: string) => w.assessments.filter((a) => a.status.toLowerCase() === s).length;
  const sub = [
    `${w.assessments.length} assessment${w.assessments.length === 1 ? "" : "s"}`,
    statuses.map((s) => `${count(s)} ${s}`).join(", "),
    `${w.findings.length} finding${w.findings.length === 1 ? "" : "s"}`,
  ];

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-col gap-2 px-3 pb-2 pt-3">
        <div className="flex items-center gap-2">
          {mode}
          <label className="relative min-w-0 flex-1">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 size-4 -translate-y-1/2 text-text-3" />
            <input
              type="search"
              aria-label="Search the assessments"
              className="field w-full pl-8"
              placeholder="Search"
              value={query}
              spellCheck={false}
              onChange={(e) => setQuery(e.target.value)}
            />
          </label>
        </div>
        <div className="grid grid-cols-2 gap-2">
          <Select
            size="sm"
            label="Target"
            value={target}
            onChange={setTarget}
            options={[{ value: ALL, label: "All targets" }, ...targets.map((t) => ({ value: t, label: t }))]}
          />
          <Select
            size="sm"
            label="Status"
            value={status}
            onChange={setStatus}
            options={[{ value: ALL, label: "All statuses" }, ...statuses.map((s) => ({ value: s, label: cap(s) }))]}
          />
        </div>
        <div className="text-[12px] text-text-3">{sub.join(" · ")}</div>
      </div>
      <div className="@container min-h-0 flex-1 overflow-y-auto px-3 pb-4">
        {rows.length ? (
          <div className="overflow-hidden rounded-md border border-border" role="table" aria-label="Assessments">
            <div
              role="row"
              className={cn(
                COLS,
                "hidden border-b border-border bg-surface px-3 py-1.5 text-[11.5px] text-text-3 @lg:grid",
              )}
            >
              <span role="columnheader">ID</span>
              <span role="columnheader">What was assessed</span>
              <span role="columnheader">Status and outcome</span>
              <span />
            </div>
            {rows.map((a) => (
              <Row key={a.id} w={w} a={a} open={open === a.id} onToggle={() => setOpen(open === a.id ? null : a.id)} />
            ))}
          </div>
        ) : (
          <Empty>No assessment matches.</Empty>
        )}
      </div>
    </div>
  );
}

function Row({ w, a, open, onToggle }: { w: Work; a: Assessment; open: boolean; onToggle: () => void }) {
  const fs = findingsOf(w, a.id);
  return (
    <div className={cn("border-b border-border last:border-b-0", open && "bg-surface/50")}>
      <button
        type="button"
        role="row"
        aria-expanded={open}
        onClick={onToggle}
        className={cn(
          COLS,
          "w-full items-start px-3 py-2 text-left",
          open ? "hover:bg-surface/30" : "hover:bg-surface",
        )}
      >
        <span role="cell" className="col-start-1 row-start-1 pt-px font-code text-[12px] text-text-3">
          {a.id}
        </span>
        <span role="cell" className="col-start-2 row-start-1 min-w-0">
          <span className="block text-[13px] [overflow-wrap:break-word]">{a.assessed || "Not said"}</span>
          <span className="block truncate font-code text-[11.5px] text-text-3" title={a.target}>
            {a.target}
          </span>
        </span>
        <span
          role="cell"
          className="col-start-2 row-start-2 mt-1 flex flex-wrap items-center gap-x-3 gap-y-0.5 @lg:col-start-3 @lg:row-start-1 @lg:mt-0 @lg:flex-col @lg:items-start @lg:gap-0.5 @lg:pt-px"
        >
          <Status status={a.status} />
          <Outcome a={a} fs={fs} />
        </span>
        <ChevronRight
          aria-hidden
          className={cn(
            "col-start-3 row-start-1 mt-0.5 size-3.5 text-text-3 transition-transform @lg:col-start-4",
            open && "rotate-90",
          )}
        />
      </button>
      {open && <Detail w={w} a={a} fs={fs} />}
    </div>
  );
}

function Detail({ w, a, fs }: { w: Work; a: Assessment; fs: Finding[] }) {
  return (
    <div className="flex flex-col gap-3 px-3 pb-3 pt-2.5">
      {!!fs.length && (
        <div className="flex flex-col gap-1.5">
          <Caption>Findings</Caption>
          <div className="overflow-hidden rounded-md border border-border">
            {fs.map((f) => (
              <FindingRow key={f.id} w={w} f={f} here={a.id} />
            ))}
          </div>
        </div>
      )}
      {a.text.trim() ? (
        <div className="text-[13px] [&_h1]:text-[14px] [&_h2]:text-[13.5px] [&_h3]:text-[13px]">
          <Markdown text={a.text} />
        </div>
      ) : (
        <Empty className="m-0 text-[12.5px]">The file has nothing below its first lines yet.</Empty>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" onClick={() => void openFileTab(0, a.file)}>
          <FileText /> Open {a.file.split("/").pop()}
        </Button>
        {a.updated && <span className="text-[12px] text-text-3">Updated {a.updated}</span>}
      </div>
    </div>
  );
}

// "Found in A-09 Access control in code, confirmed here"
function workBehind(w: Work, f: Finding, here: string): string {
  const name = (id: string) =>
    id === here ? "here" : `${id} ${w.assessments.find((a) => a.id === id)?.assessed || ""}`.trim();
  const parts = [`Found ${f.found_in === here ? "here" : `in ${name(f.found_in)}`}`];
  if (f.confirmed_in) parts.push(`confirmed ${f.confirmed_in === here ? "here" : `in ${name(f.confirmed_in)}`}`);
  return parts.join(", ");
}

function FindingRow({ w, f, here }: { w: Work; f: Finding; here: string }) {
  const extra = [
    f.cvss && `CVSS ${f.cvss}`,
    f.cve,
    f.evidence.length ? `${f.evidence.length} evidence file${f.evidence.length > 1 ? "s" : ""}` : "",
  ].filter(Boolean);
  return (
    <button
      type="button"
      onClick={() => void openFileTab(0, f.file)}
      title={`Open ${f.file}`}
      className="flex w-full items-start gap-2.5 border-b border-border px-2.5 py-2 text-left last:border-b-0 hover:bg-surface"
    >
      <span className="pt-0.5">
        <Severity s={f.severity} label={false} />
      </span>
      <span className="min-w-0 flex-1">
        <span className="block text-[13px] [overflow-wrap:break-word]">
          <span className="mr-1.5 font-code text-[12px] text-text-3">{f.id}</span>
          {f.title}
        </span>
        <span className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-[11.5px] text-text-3">
          <Verified v={f.verified} />
          <span className="[overflow-wrap:break-word]">{[workBehind(w, f, here), ...extra].join(" · ")}</span>
        </span>
      </span>
    </button>
  );
}

// ---- coverage ---------------------------------------------------------------------------------------------------------

// What was assessed (rows) on which target (columns). Areas are whatever the files say; targets are the engagement's,
// with any that only the files name after them. Out of scope targets are shaded. In a narrow panel the grid scrolls
// sideways with the areas kept in view, and a fade at the right edge says there's more.
function Coverage({ w, mode, onPick }: { w: Work; mode: ReactNode; onPick: (id: string) => void }) {
  const areas = useMemo(() => {
    const seen = new Map<string, string>();
    for (const a of w.assessments) {
      const k = a.assessed.trim().toLowerCase();
      if (k && !seen.has(k)) seen.set(k, a.assessed.trim());
    }
    return [...seen.entries()];
  }, [w]);
  const cols = useMemo(() => {
    const out: Target[] = [...w.targets];
    for (const a of w.assessments)
      if (a.target && !out.some((t) => t.value === a.target))
        out.push({ value: a.target, kind: "other", in_scope: false });
    return out;
  }, [w]);
  // Short column heads, or the whole value where two would read the same.
  const heads = useMemo(() => {
    const shorts = cols.map((t) => short(t.value));
    return shorts.map((h, i) => (shorts.filter((x) => x === h).length > 1 ? cols[i].value : h));
  }, [cols]);
  // A narrow, fixed Area column (long areas wrap) so that three targets fit at the side panel's usual width.
  const AREA = 112;
  const COL = 52;
  const tmpl = { gridTemplateColumns: `${AREA}px repeat(${cols.length}, minmax(${COL}px,1fr))` };
  const scroller = useRef<HTMLDivElement>(null);
  const [more, setMore] = useState(false);
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const check = () => setMore(el.scrollLeft + el.clientWidth < el.scrollWidth - 2);
    check();
    const ro = new ResizeObserver(check);
    ro.observe(el);
    el.addEventListener("scroll", check, { passive: true });
    return () => {
      ro.disconnect();
      el.removeEventListener("scroll", check);
    };
  }, [cols.length, areas.length]);
  const sticky = "sticky left-0 z-[1] border-r border-border";

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-col gap-2 px-3 pb-2 pt-3">
        <div className="flex items-center gap-2">{mode}</div>
        <div className="text-[12px] text-text-3">What was assessed on each target. Click a cell to open its row.</div>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto px-3 pb-4">
        <div className="relative">
          <div ref={scroller} className="overflow-x-auto rounded-md border border-border">
            <div
              className="text-[12.5px]"
              style={{ minWidth: AREA + cols.length * COL }}
              role="table"
              aria-label="Coverage"
            >
              <div role="row" className="grid border-b border-border bg-surface" style={tmpl}>
                <span
                  role="columnheader"
                  className={cn(sticky, "flex items-center bg-surface px-2.5 py-2 text-[12px] text-text-3")}
                >
                  Area
                </span>
                {cols.map((t, i) => (
                  <span
                    key={t.value}
                    role="columnheader"
                    className={cn(
                      "flex flex-col items-center justify-center gap-px px-1 py-1.5 text-center leading-tight",
                      i && "border-l border-border",
                    )}
                    title={`${t.value} · ${t.in_scope ? KIND_LABEL[t.kind] || t.kind : "out of scope"}`}
                  >
                    <span className="max-w-full font-code text-[11px] text-text-2 [overflow-wrap:break-word]">
                      {breakable(heads[i])}
                    </span>
                    <span className="text-[11px] text-text-3">{t.in_scope ? KIND_SHORT[t.kind] || t.kind : "Out"}</span>
                  </span>
                ))}
              </div>
              {areas.map(([key, label]) => (
                <div key={key} role="row" className="grid border-b border-border last:border-b-0" style={tmpl}>
                  <span
                    role="rowheader"
                    className={cn(
                      sticky,
                      "flex items-center bg-bg px-2.5 py-1.5 leading-snug [overflow-wrap:break-word]",
                    )}
                  >
                    {label}
                  </span>
                  {cols.map((t, i) => (
                    <Cell
                      key={t.value}
                      first={!i}
                      w={w}
                      t={t}
                      as={w.assessments.filter((a) => a.target === t.value && a.assessed.trim().toLowerCase() === key)}
                      onPick={onPick}
                    />
                  ))}
                </div>
              ))}
            </div>
          </div>
          {more && (
            <div
              aria-hidden
              className="pointer-events-none absolute inset-y-px right-px w-10 rounded-r-md"
              style={{ background: "linear-gradient(to left, var(--bg), transparent)" }}
            />
          )}
        </div>
        {more && (
          <div className="mt-1.5 text-[12px] text-text-3">
            Scroll sideways for all {cols.length} targets, or widen the panel.
          </div>
        )}
        <div className="mt-2.5 flex flex-wrap gap-x-4 gap-y-1 text-[12px] text-text-3 [&>span]:inline-flex [&>span]:items-center [&>span]:gap-1.5">
          <span>
            <Check className="size-[13px]" strokeWidth={2.2} /> Done, no findings
          </span>
          <span>
            <Severity s="high" label={false} /> Worst finding and count
          </span>
          <span>
            <Dot status="in progress" /> In progress
          </span>
          <span>
            <Dot status="planned" /> Planned
          </span>
          <span>· Not assessed</span>
        </div>
      </div>
    </div>
  );
}

const KIND_SHORT: Record<string, string> = {
  web: "Web",
  api: "API",
  host: "Host",
  network: "Network",
  repository: "Code",
  other: "Other",
};

// The part of a target worth a column head: a host's first name ("api" of api.northwind.example), a repository's
// name, or the value itself (addresses and ranges).
function short(v: string): string {
  const url = /^[a-z]+:\/\/([^/]+)/i.exec(v);
  const host = url ? url[1] : v;
  if (/^[\d.:/]+$/.test(host)) return host;
  if (/^[\w.-]+\/[\w.-]+$/.test(host)) return host.split("/")[1];
  return host.split(".")[0] || host;
}

function Cell({
  w,
  t,
  as,
  first,
  onPick,
}: {
  w: Work;
  t: Target;
  as: Assessment[];
  first: boolean;
  onPick: (id: string) => void;
}) {
  const base = cn("flex min-h-[38px] items-center justify-center gap-1.5 px-1.5", !first && "border-l border-border");
  if (!as.length)
    return (
      <span
        role="cell"
        className={cn(
          base,
          "text-text-3",
          !t.in_scope && "bg-[repeating-linear-gradient(135deg,transparent_0_6px,var(--surface)_6px_12px)]",
        )}
      >
        {t.in_scope ? "·" : "–"}
      </span>
    );
  const fs = [...new Map(as.flatMap((a) => findingsOf(w, a.id)).map((f) => [f.id, f])).values()].sort(
    (x, y) => rank(y.severity) - rank(x.severity),
  );
  const busy = as.some((a) => a.status.toLowerCase() === "in progress");
  const allPlanned = as.every(planned);
  return (
    <button
      type="button"
      role="cell"
      className={cn(base, "hover:bg-surface")}
      title={as.map((a) => `${a.id} · ${cap(a.status)}`).join("\n")}
      onClick={() => onPick(as[0].id)}
    >
      {allPlanned && !fs.length ? (
        <Dot status="planned" />
      ) : (
        <>
          {busy && <Dot status="in progress" />}
          {fs.length ? (
            <>
              <Severity s={fs[0].severity} label={false} />
              <span className="text-[12px] text-text-2">{fs.length}</span>
            </>
          ) : (
            !busy && <Check className="size-[15px]" strokeWidth={2.2} />
          )}
        </>
      )}
    </button>
  );
}
