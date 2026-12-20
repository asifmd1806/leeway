// An SBOM imported into the project (a CycloneDX file; store/security.ts), shown in the Vulnerabilities view: its
// components with their versions and package URLs, what each depends on and what uses it, and the vulnerabilities
// known for each, from the file and from the database, read again each time it opens.
import { ArrowLeft, ChevronRight, LoaderCircle, Search, Trash2 } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Empty, Segmented } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { ask } from "@/store/app";
import { dismissed, loadSbom, removeSbom, type SbomBrief, type SbomKnown, type SbomRow } from "@/store/security";
import { toast } from "@/store/toast";
import { Severity } from "./AssessmentsView";

const COLS = "grid-cols-[minmax(0,1.2fr)_110px_minmax(0,1.3fr)_14px] gap-x-2.5";
const STATE_LABEL: Record<string, string> = {
  not_affected: "Not affected",
  false_positive: "False positive",
  resolved: "Resolved",
  resolved_with_pedigree: "Resolved",
  exploitable: "Exploitable",
  in_triage: "In triage",
};

const vulnerable = (r: SbomRow) => r.known.some((k) => !dismissed(k));

export function SbomView({
  id,
  onBack,
  onOpenEntry,
  onRemoved,
}: {
  id: string;
  onBack: () => void;
  onOpenEntry: (id: string) => void;
  onRemoved: () => void;
}) {
  const [data, setData] = useState<{ sbom: SbomBrief; rows: SbomRow[] } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const [only, setOnly] = useState<"vulnerable" | "all" | null>(null);
  const [open, setOpen] = useState<string | null>(null);

  useEffect(() => {
    setData(null);
    loadSbom(id)
      .then((d) => {
        setData(d);
        setError(null);
      })
      .catch((e) => setError(String(e)));
  }, [id]);

  const show = only || (data && data.sbom.vulnerable === 0 ? "all" : "vulnerable");
  const q = filter.trim().toLowerCase();
  const rows = (data?.rows || []).filter(
    (r) =>
      (show === "all" || vulnerable(r)) &&
      (!q ||
        r.name.toLowerCase().includes(q) ||
        (r.group || "").toLowerCase().includes(q) ||
        (r.purl || "").toLowerCase().includes(q)),
  );

  const remove = async () => {
    if (!data) return;
    if (
      !(await ask(
        `Remove ${data.sbom.name}?`,
        "The import leaves the project. Entries it added to the database stay.",
        "Remove",
      ))
    )
      return;
    try {
      await removeSbom(id);
      onRemoved();
    } catch (e) {
      toast(String(e));
    }
  };

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex items-center gap-2 border-b border-border px-3 py-2">
        <Tip label="Back">
          <Button variant="ghost" size="act" aria-label="Back" onClick={onBack}>
            <ArrowLeft />
          </Button>
        </Tip>
        <span className="min-w-0 flex-1 truncate text-[13px]">
          <span className="font-medium">{data?.sbom.name || id}</span>
          {data && (
            <span className="text-text-3">
              {" "}
              · {data.sbom.file} · {data.sbom.format}
            </span>
          )}
        </span>
        <Tip label="Remove import">
          <Button variant="ghost" size="act" aria-label="Remove import" disabled={!data} onClick={() => void remove()}>
            <Trash2 />
          </Button>
        </Tip>
      </div>
      <div className="flex flex-wrap items-center gap-2 px-3 pb-2 pt-3">
        <label className="relative min-w-[160px] flex-1">
          <Search className="pointer-events-none absolute left-2.5 top-1/2 size-4 -translate-y-1/2 text-text-3" />
          <input
            type="search"
            aria-label="Filter components"
            className="field w-full pl-8"
            placeholder="Component"
            value={filter}
            spellCheck={false}
            onChange={(e) => setFilter(e.target.value)}
          />
        </label>
        <Segmented
          label="Components"
          value={show}
          onChange={setOnly}
          options={[
            { value: "vulnerable", label: "Vulnerable" },
            { value: "all", label: "All" },
          ]}
        />
      </div>
      <div className="@container/sl min-h-0 flex-1 overflow-y-auto px-3 pb-3">
        {error && <p className="mb-2 text-[12.5px] text-[var(--change-del)]">{error}</p>}
        {!data ? (
          !error && <LoaderCircle className="size-4 animate-spin text-text-3" />
        ) : (
          <>
            <div className="mb-1.5 text-[12px] text-text-3">
              {data.sbom.vulnerable} of {data.sbom.components} component{data.sbom.components === 1 ? "" : "s"} with
              known vulnerabilities
              {q && ` · ${rows.length} shown`}
            </div>
            {rows.length ? (
              <div className="overflow-hidden rounded-md border border-border" role="table" aria-label="Components">
                <div
                  role="row"
                  className={cn(
                    COLS,
                    "hidden border-b border-border bg-surface px-3 py-1.5 text-[11.5px] text-text-3 @[560px]/sl:grid",
                  )}
                >
                  <span role="columnheader">Component</span>
                  <span role="columnheader">Version</span>
                  <span role="columnheader">Vulnerabilities</span>
                  <span />
                </div>
                {rows.map((r) => (
                  <Row
                    key={r.ref}
                    r={r}
                    open={open === r.ref}
                    onToggle={() => setOpen(open === r.ref ? null : r.ref)}
                    onOpenEntry={onOpenEntry}
                  />
                ))}
              </div>
            ) : (
              <Empty>
                {show === "vulnerable" && !q
                  ? "No component has a known vulnerability. That means none is known to the database or the file, not that it's safe."
                  : "No component matches."}
              </Empty>
            )}
          </>
        )}
      </div>
    </div>
  );
}

function Worst({ known }: { known: SbomKnown[] }) {
  const live = known.filter((k) => !dismissed(k));
  if (!known.length) return <span className="text-[12.5px] text-text-3">–</span>;
  if (!live.length) return <span className="text-[12.5px] text-text-3">{known.length} dismissed</span>;
  const top = live[0];
  return (
    <span className="flex min-w-0 items-center gap-2">
      {top.severity ? <Severity s={top.severity} /> : <span className="text-[12.5px] text-text-3">Not scored</span>}
      <span className="min-w-0 truncate text-[12.5px] text-text-2">
        <span className="font-code text-[12px]">{top.id}</span>
        {live.length > 1 && ` +${live.length - 1}`}
      </span>
      {live.some((k) => k.known_exploited) && (
        <i
          aria-label="Known exploited"
          title="Known exploited"
          className="size-[7px] shrink-0 rounded-full bg-[var(--change-del)]"
        />
      )}
    </span>
  );
}

function Row({
  r,
  open,
  onToggle,
  onOpenEntry,
}: {
  r: SbomRow;
  open: boolean;
  onToggle: () => void;
  onOpenEntry: (id: string) => void;
}) {
  return (
    <div className="border-b border-border last:border-b-0">
      <button
        type="button"
        role="row"
        aria-expanded={open}
        onClick={onToggle}
        className={cn("w-full px-3 py-2 text-left hover:bg-surface", open && "bg-surface")}
      >
        {/* Narrow: the name and version, then the worst vulnerability. */}
        <span className="grid grid-cols-[minmax(0,1fr)_14px] gap-x-2 @[560px]/sl:hidden">
          <span className="min-w-0">
            <span className="block truncate text-[13px]">
              <span className="font-medium">{r.name}</span> <span className="text-text-2">{r.version}</span>
              {r.group && <span className="text-text-3"> · {r.group}</span>}
            </span>
            {r.known.length > 0 && (
              <span className="mt-0.5 block">
                <Worst known={r.known} />
              </span>
            )}
          </span>
          <ChevronRight
            aria-hidden
            className={cn("mt-0.5 size-3.5 text-text-3 transition-transform", open && "rotate-90")}
          />
        </span>
        {/* Wide: the table's columns. */}
        <span className={cn(COLS, "hidden items-center @[560px]/sl:grid")}>
          <span role="cell" className="min-w-0 truncate text-[13px]" title={r.purl || r.name}>
            <span className="font-medium">{r.name}</span>
            {r.group && <span className="text-text-3"> · {r.group}</span>}
          </span>
          <span role="cell" className="min-w-0 truncate text-[12.5px] text-text-2">
            {r.version || "–"}
          </span>
          <span role="cell" className="min-w-0">
            <Worst known={r.known} />
          </span>
          <ChevronRight aria-hidden className={cn("size-3.5 text-text-3 transition-transform", open && "rotate-90")} />
        </span>
      </button>
      {open && <Detail r={r} onOpenEntry={onOpenEntry} />}
    </div>
  );
}

const Label = ({ children }: { children: ReactNode }) => (
  <div className="mb-1 mt-3 text-[11px] font-medium tracking-wide text-text-3 first:mt-0">{children}</div>
);

function Names({ list }: { list: string[] }) {
  if (!list.length) return <p className="text-text-3">None</p>;
  return <p className="[overflow-wrap:anywhere]">{list.join(", ")}</p>;
}

function Detail({ r, onOpenEntry }: { r: SbomRow; onOpenEntry: (id: string) => void }) {
  return (
    <div className="border-t border-border bg-surface/50 px-3 pb-3 pt-2.5 text-[13px]">
      <Label>VULNERABILITIES</Label>
      {r.known.length ? (
        <ul className="flex flex-col">
          {r.known.map((k) => (
            <li key={k.id} className="flex flex-wrap items-center gap-x-3 gap-y-0.5 py-0.5">
              <button
                type="button"
                className="font-code text-[12px] underline decoration-border-strong underline-offset-2 hover:decoration-text"
                onClick={() => onOpenEntry(k.id)}
              >
                {k.id}
              </button>
              {k.severity ? <Severity s={k.severity} /> : <span className="text-[12.5px] text-text-3">Not scored</span>}
              {k.known_exploited && (
                <span className="inline-flex items-center gap-1.5 whitespace-nowrap text-[12.5px] font-medium">
                  <i aria-hidden className="size-[7px] rounded-full bg-[var(--change-del)]" />
                  Known exploited
                </span>
              )}
              {k.exploit && (
                <span className="whitespace-nowrap rounded-full border border-border-strong px-2 text-[11.5px] font-medium leading-5">
                  Public exploit
                </span>
              )}
              {k.fixed.length > 0 && <span className="text-[12.5px] text-text-2">Fixed in {k.fixed.join(", ")}</span>}
              {k.state && (
                <span className={cn("text-[12.5px]", dismissed(k) ? "text-text-3" : "text-text-2")}>
                  {STATE_LABEL[k.state] || k.state}
                </span>
              )}
            </li>
          ))}
        </ul>
      ) : (
        <p className="text-text-3">None known</p>
      )}
      {r.purl && (
        <>
          <Label>PACKAGE URL</Label>
          <p className="font-code text-[12px] [overflow-wrap:anywhere]">{r.purl}</p>
        </>
      )}
      <Label>DEPENDS ON</Label>
      <Names list={r.depends_on} />
      <Label>USED BY</Label>
      <Names list={r.used_by} />
      {r.scope && r.scope !== "required" && (
        <>
          <Label>SCOPE</Label>
          <p>{r.scope[0].toUpperCase() + r.scope.slice(1)}</p>
        </>
      )}
    </div>
  );
}
