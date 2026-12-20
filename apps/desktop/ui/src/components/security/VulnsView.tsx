// The Security workbench's Vulnerabilities (view "vulns", the app's own; store/security.ts): a database of known
// vulnerabilities and pointers to public exploits, searched by product and version or by CVE. Every security project
// shares it. It's filled from NVD, GitHub's advisories, CISA's known exploited list and ExploitDB's index, and from
// entries the person and the agent add. It holds pointers to public sources, never exploit code, and runs nothing. SBOMs (CycloneDX files)
// are imported into the project here too: their vulnerabilities join the database, and SbomView shows each one's
// components with what's known about them.
import { ChevronRight, ExternalLink, LoaderCircle, Plus, RefreshCw, Search, ShieldCheck, Upload } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Empty } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { cn } from "@/lib/cn";
import {
  importSbom,
  loadSboms,
  loadVulnStatus,
  searchVulns,
  updateVulns,
  useVul,
  writeVuln,
  type SbomBrief,
  type Vuln,
  type VulnChange,
  type VulnQuery,
  type VulnRange,
  type VulnStatus,
} from "@/store/security";
import { toast } from "@/store/toast";
import { Severity } from "./AssessmentsView";
import { SbomView } from "./SbomView";

const ALL = "all";
const SOURCE_LABEL: Record<string, string> = { nvd: "NVD", github: "GitHub", kev: "CISA KEV", exploitdb: "ExploitDB" };

export function VulnsView() {
  const status = useVul((s) => s.status);
  const empty = useVul((s) => s.empty);
  const found = useVul((s) => s.found);
  const searching = useVul((s) => s.searching);
  const error = useVul((s) => s.error);
  const products = useVul((s) => s.products);
  const [query, setQuery] = useState("");
  const [version, setVersion] = useState("");
  const [severity, setSeverity] = useState(ALL);
  const [exploited, setExploited] = useState(ALL);
  const [open, setOpen] = useState<string | null>(null);
  const [edit, setEdit] = useState<Vuln | "new" | null>(null);
  const [sboms, setSboms] = useState<SbomBrief[]>([]);
  const [sbom, setSbom] = useState<string | null>(null);
  const [importing, setImporting] = useState(false);
  const file = useRef<HTMLInputElement>(null);

  const reloadSboms = () =>
    loadSboms()
      .then(setSboms)
      .catch(() => setSboms([]));
  useEffect(() => {
    void loadVulnStatus();
    void reloadSboms();
  }, []);

  const pick = async (f: File | undefined) => {
    if (!f) return;
    setImporting(true);
    try {
      const r = await importSbom(f.name, await f.text());
      toast(
        `Imported ${r.sbom.name}: ${r.sbom.components} components, ${r.sbom.vulnerable} with known vulnerabilities`,
      );
      await reloadSboms();
      void run();
      setSbom(r.sbom.id);
    } catch (e) {
      toast(String(e));
    } finally {
      setImporting(false);
      if (file.current) file.current.value = "";
    }
  };
  // While an update runs, read its progress, and search again when it's done.
  const running = !!status?.running;
  const was = useRef(running);
  useEffect(() => {
    if (!running) {
      if (was.current) void run();
      was.current = false;
      return;
    }
    was.current = true;
    const t = setInterval(() => void loadVulnStatus(), 1500);
    return () => clearInterval(t);
  }, [running]);

  const q: VulnQuery = {
    query,
    version,
    severity: severity === ALL ? [] : [severity],
    known_exploited: exploited === "kev",
    exploit: exploited === "public",
  };
  const run = () => searchVulns(q);
  // Search as the person types, a moment after they stop.
  useEffect(() => {
    const t = setTimeout(() => void run(), 250);
    return () => clearTimeout(t);
  }, [query, version, severity, exploited]);

  const browsing = !found;
  if (sbom)
    return (
      <SbomView
        id={sbom}
        onBack={() => {
          setSbom(null);
          void reloadSboms();
        }}
        onRemoved={() => {
          setSbom(null);
          void reloadSboms();
        }}
        onOpenEntry={(id) => {
          setSbom(null);
          setVersion("");
          setQuery(id);
          setOpen(id);
        }}
      />
    );
  return (
    <div className="@container/vh flex h-full min-h-0 flex-col">
      <div className="flex flex-col gap-2 px-3 pb-2 pt-3">
        <div className="flex items-center gap-2">
          <label className="relative min-w-0 flex-1">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 size-4 -translate-y-1/2 text-text-3" />
            <input
              type="search"
              aria-label="Search by product, CVE or GHSA"
              className="field w-full pl-8"
              placeholder="Product, CVE or GHSA"
              value={query}
              spellCheck={false}
              onChange={(e) => setQuery(e.target.value)}
            />
          </label>
          <Button size="sm" variant="outline" disabled={importing} onClick={() => file.current?.click()}>
            {importing ? <LoaderCircle className="animate-spin" /> : <Upload />} Import SBOM
          </Button>
          <input
            ref={file}
            type="file"
            hidden
            accept=".json,.xml,application/json,text/xml"
            onChange={(e) => void pick(e.target.files?.[0])}
          />
          <Button size="sm" variant="outline" onClick={() => setEdit("new")}>
            <Plus /> Add entry
          </Button>
        </div>
        <div className="grid grid-cols-2 gap-2 @[620px]/vh:grid-cols-[120px_minmax(0,1fr)_minmax(0,1fr)]">
          <input
            aria-label="Version"
            className="field col-span-2 w-full @[620px]/vh:col-span-1"
            placeholder="Version"
            value={version}
            spellCheck={false}
            onChange={(e) => setVersion(e.target.value)}
          />
          <Select
            size="sm"
            label="Severity"
            value={severity}
            onChange={setSeverity}
            options={[
              { value: ALL, label: "All severities" },
              { value: "critical", label: "Critical" },
              { value: "high", label: "High" },
              { value: "medium", label: "Medium" },
              { value: "low", label: "Low" },
            ]}
          />
          <Select
            size="sm"
            label="Exploited"
            value={exploited}
            onChange={setExploited}
            options={[
              { value: ALL, label: "Exploited: any" },
              { value: "kev", label: "Known exploited" },
              { value: "public", label: "Public exploit" },
            ]}
          />
        </div>
        <Sources status={status} />
      </div>
      <div className="@container/vl min-h-0 flex-1 overflow-y-auto px-3 pb-3">
        {error && <p className="mb-2 text-[12.5px] text-[var(--change-del)]">{error}</p>}
        {browsing && <Imported list={sboms} onOpen={setSbom} />}
        {empty && browsing ? (
          <div className="flex flex-col items-start gap-3 pt-2">
            <Empty>
              The database is empty. Update now reads NVD, GitHub's advisories, CISA's known exploited list and
              ExploitDB's index.
            </Empty>
            <Button size="sm" disabled={running} onClick={() => void updateVulns()}>
              {running ? <LoaderCircle className="animate-spin" /> : <RefreshCw />}{" "}
              {running ? "Updating" : "Update now"}
            </Button>
          </div>
        ) : browsing ? (
          <Browse products={products} onPick={(p) => setQuery(p)} />
        ) : (
          <>
            <div className="mb-1.5 flex items-center gap-2 text-[12px] text-text-3">
              {searching && <LoaderCircle className="size-3 animate-spin" />}
              {caption(found.total, found.entries.length, query, version)}
            </div>
            {found.entries.length ? (
              <div
                className="overflow-hidden rounded-md border border-border"
                role="table"
                aria-label="Vulnerabilities"
              >
                <div
                  role="row"
                  className={cn(
                    WIDE,
                    "hidden border-b border-border bg-surface px-3 py-1.5 text-[11.5px] text-text-3 @[620px]/vl:grid",
                  )}
                >
                  <span role="columnheader">Product</span>
                  <span role="columnheader">Affected</span>
                  <span role="columnheader">ID</span>
                  <span role="columnheader">Severity</span>
                  <span role="columnheader">Exploited</span>
                  <span role="columnheader">Exploit</span>
                  <span />
                </div>
                {found.entries.map((v) => (
                  <Row
                    key={v.id}
                    v={v}
                    open={open === v.id}
                    onToggle={() => setOpen(open === v.id ? null : v.id)}
                    onEdit={() => setEdit(v)}
                  />
                ))}
              </div>
            ) : (
              !searching && (
                <Empty>
                  No entry matches. That means nothing is known to the database, not that the version is safe.
                </Empty>
              )
            )}
          </>
        )}
        <div className="mt-3 flex items-center gap-1.5 text-[12px] text-text-3 [&_svg]:size-3.5">
          <ShieldCheck /> Pointers to public sources only. The database stores no exploit code and runs nothing.
        </div>
      </div>
      {edit && <Editor v={edit === "new" ? null : edit} onClose={() => setEdit(null)} onSaved={(v) => setOpen(v.id)} />}
    </div>
  );
}

function caption(total: number, shown: number, query: string, version: string) {
  const what = query.trim() ? `${query.trim()}${version.trim() ? ` ${version.trim()}` : ""}` : "";
  const n = `${total} entr${total === 1 ? "y" : "ies"}`;
  const head = what ? `${n} ${version.trim() ? `affect${total === 1 ? "s" : ""}` : "for"} ${what}` : n;
  return shown < total ? `${head}, the first ${shown} shown` : head;
}

// When each source was read, and Update now.
function Sources({ status }: { status: VulnStatus | null }) {
  if (!status) return null;
  const running = status.running;
  const read = status.sources.filter((s) => s.updated > 0);
  const failed = status.sources.filter((s) => s.error);
  const partial = status.sources.filter((s) => s.partial && !s.error);
  const last = read.length ? Math.min(...read.map((s) => s.updated)) : 0;
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-start gap-1.5 text-[12px] leading-[18px] text-text-3 [&_svg]:mt-[2px] [&_svg]:size-3.5">
        {running ? <LoaderCircle className="shrink-0 animate-spin" /> : <RefreshCw className="shrink-0" />}
        <span className="min-w-0 flex-1">
          {running
            ? `Reading ${status.step || "the sources"}`
            : read.length
              ? `${read.map((s) => SOURCE_LABEL[s.name]).join(", ")} · updated ${when(last)}`
              : "Not read yet"}
        </span>
        {!running && read.length > 0 && (
          <button type="button" className="shrink-0 text-text-2 hover:text-text" onClick={() => void updateVulns()}>
            Update now
          </button>
        )}
      </div>
      {!running &&
        failed.map((s) => (
          <p key={s.name} className="text-[12px] text-[var(--change-del)] [overflow-wrap:anywhere]">
            {SOURCE_LABEL[s.name]} couldn't be read: {s.error}
          </p>
        ))}
      {!running &&
        partial.map((s) => (
          <p key={s.name} className="text-[12px] text-text-3">
            {SOURCE_LABEL[s.name]} read in part. The next update carries on.
          </p>
        ))}
    </div>
  );
}

function when(t: number) {
  const d = new Date(t * 1000);
  const today = new Date();
  const time = d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
  if (d.toDateString() === today.toDateString()) return `today ${time}`;
  return d.toLocaleDateString(undefined, {
    day: "numeric",
    month: "short",
    year: d.getFullYear() === today.getFullYear() ? undefined : "numeric",
  });
}

// A "YYYY-MM-DD" day as words, "23 Jan 2025", like the rest of the workbench.
function day(iso: string) {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(iso);
  if (!m) return iso;
  const month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][+m[2] - 1];
  return month ? `${+m[3]} ${month} ${m[1]}` : iso;
}

// The SBOMs imported into this project, newest first.
function Imported({ list, onOpen }: { list: SbomBrief[]; onOpen: (id: string) => void }) {
  if (!list.length) return null;
  return (
    <div className="mb-4">
      <div className="mb-1.5 text-[11.5px] font-medium tracking-wide text-text-3">IMPORTED</div>
      <div className="overflow-hidden rounded-md border border-border">
        {list.map((b) => (
          <button
            key={b.id}
            type="button"
            className="grid w-full grid-cols-[minmax(0,1fr)_auto_14px] items-center gap-x-3 border-b border-border px-3 py-2 text-left last:border-b-0 hover:bg-surface"
            onClick={() => onOpen(b.id)}
          >
            <span className="min-w-0 truncate text-[13px]">
              <span className="font-medium">{b.name}</span>
              <span className="text-text-3"> · {b.file}</span>
            </span>
            <span className="text-[12px] text-text-3">
              {b.vulnerable ? `${b.vulnerable} of ${b.components} vulnerable` : `${b.components} components`}
            </span>
            <ChevronRight aria-hidden className="size-3.5 text-text-3" />
          </button>
        ))}
      </div>
    </div>
  );
}

// The products with the most entries.
function Browse({ products, onPick }: { products: { key: string; count: number }[]; onPick: (q: string) => void }) {
  if (!products.length) return <Empty>Search for a product, service or server, with its version, or a CVE.</Empty>;
  return (
    <div>
      <div className="mb-1.5 text-[11.5px] font-medium tracking-wide text-text-3">BROWSE BY PRODUCT</div>
      <div className="overflow-hidden rounded-md border border-border">
        {products.map((p) => {
          const [vendor, product] = p.key.split(":");
          const name = product.replace(/_/g, " ");
          return (
            <button
              key={p.key}
              type="button"
              className="grid w-full grid-cols-[minmax(0,1fr)_auto_14px] items-center gap-x-3 border-b border-border px-3 py-2 text-left last:border-b-0 hover:bg-surface"
              onClick={() => onPick(vendor && vendor !== product ? `${vendor} ${name}` : name)}
            >
              <span className="min-w-0 truncate text-[13px]">
                <span className="font-medium">{name}</span>
                {vendor && vendor !== product && <span className="text-text-3"> · {vendor.replace(/_/g, " ")}</span>}
              </span>
              <span className="text-[12px] text-text-3">
                {p.count} entr{p.count === 1 ? "y" : "ies"}
              </span>
              <ChevronRight aria-hidden className="size-3.5 text-text-3" />
            </button>
          );
        })}
      </div>
    </div>
  );
}

const WIDE = "grid-cols-[minmax(0,1fr)_minmax(0,1.15fr)_128px_84px_72px_58px_14px] gap-x-2.5";

function Row({ v, open, onToggle, onEdit }: { v: Vuln; open: boolean; onToggle: () => void; onEdit: () => void }) {
  const a = v.affected?.[0];
  const more = (v.affected?.length || 0) - 1;
  const exploits = v.exploits?.length || 0;
  // An entry known only from ExploitDB has no product list: its exploit's title names what it's for.
  const what = a?.name || v.headline.split(" - ")[0];
  return (
    <div className="border-b border-border last:border-b-0">
      <button
        type="button"
        role="row"
        aria-expanded={open}
        onClick={onToggle}
        className={cn("w-full px-3 py-2 text-left hover:bg-surface", open && "bg-surface")}
      >
        {/* Narrow: the id and marks, the name, then what it affects. */}
        <span className="grid grid-cols-[minmax(0,1fr)_14px] gap-x-2 @[620px]/vl:hidden">
          <span className="min-w-0">
            <span className="flex flex-wrap items-center gap-x-3 gap-y-0.5">
              <span className="font-code text-[12px]">{v.id}</span>
              {v.severity ? <Severity s={v.severity} /> : <span className="text-[12.5px] text-text-3">Not scored</span>}
              {v.known_exploited && <Exploited />}
              {exploits > 0 && <Public />}
            </span>
            <span className="mt-0.5 block text-[13px] [overflow-wrap:break-word]">{v.headline}</span>
            {a && (
              <span className="block text-[12px] text-text-3 [overflow-wrap:break-word]">
                {a.name} {a.versions}
                {more > 0 && ` and ${more} more`}
                {v.fixed.length > 0 && ` · fixed in ${v.fixed.join(", ")}`}
              </span>
            )}
          </span>
          <ChevronRight
            aria-hidden
            className={cn("mt-0.5 size-3.5 text-text-3 transition-transform", open && "rotate-90")}
          />
        </span>
        {/* Wide: the table's columns. */}
        <span className={cn(WIDE, "hidden items-center @[620px]/vl:grid")}>
          <span
            role="cell"
            className={cn("min-w-0 truncate text-[13px] font-medium", !a && "text-text-2")}
            title={what}
          >
            {what || "–"}
          </span>
          <span role="cell" className="min-w-0 truncate text-[12.5px] text-text-2" title={a?.versions}>
            {a?.versions || (a ? "" : "–")}
            {more > 0 && <span className="text-text-3"> +{more}</span>}
          </span>
          <span role="cell" className="truncate font-code text-[12px]">
            {v.id}
          </span>
          <span role="cell">
            {v.severity ? (
              <Severity s={v.severity} />
            ) : (
              <span className="text-[12.5px] text-text-3" title="Not scored">
                –
              </span>
            )}
          </span>
          <span role="cell">
            {v.known_exploited ? (
              <Exploited short />
            ) : (
              <span className="text-[12.5px] text-text-3" title="Not on CISA's known exploited list">
                –
              </span>
            )}
          </span>
          <span role="cell" className={cn("text-[12.5px]", exploits ? "font-medium" : "text-text-3")}>
            {exploits ? "Public" : "–"}
          </span>
          <ChevronRight aria-hidden className={cn("size-3.5 text-text-3 transition-transform", open && "rotate-90")} />
        </span>
      </button>
      {open && <Detail v={v} onEdit={onEdit} />}
    </div>
  );
}

const Exploited = ({ short }: { short?: boolean }) => (
  <span className="inline-flex items-center gap-1.5 whitespace-nowrap text-[12.5px] font-medium">
    <i aria-hidden className="size-[7px] rounded-full bg-[var(--change-del)]" />
    {short ? "Yes" : "Known exploited"}
  </span>
);

const Public = () => (
  <span className="whitespace-nowrap rounded-full border border-border-strong px-2 text-[11.5px] font-medium leading-5">
    Public exploit
  </span>
);

const Label = ({ children }: { children: ReactNode }) => (
  <div className="mb-1 mt-3 text-[11px] font-medium tracking-wide text-text-3 first:mt-0">{children}</div>
);

function openLink(url: string) {
  window.open(url, "_blank", "noopener,noreferrer");
}

function Ref({ url, children }: { url: string; children: ReactNode }) {
  return (
    <button
      type="button"
      title={url}
      onClick={() => openLink(url)}
      className="inline-flex max-w-full items-center gap-1.5 rounded-md border border-border bg-bg px-2 py-1 text-[12.5px] hover:border-border-strong [&_svg]:size-3 [&_svg]:shrink-0"
    >
      <ExternalLink />
      <span className="min-w-0 truncate">{children}</span>
    </button>
  );
}

function Detail({ v, onEdit }: { v: Vuln; onEdit: () => void }) {
  const k = v.known_exploited;
  const sev = v.severity ? `${v.severity[0].toUpperCase()}${v.severity.slice(1)}` : "Not scored";
  return (
    <div className="border-t border-border bg-surface/50 px-3 pb-3 pt-2.5 text-[13px]">
      <Label>SUMMARY</Label>
      <p className="[overflow-wrap:break-word]">{v.summary || v.headline}</p>
      <p className="mt-1 text-text-2">
        {sev}
        {v.cvss !== undefined && v.cvss !== null && `, CVSS ${v.cvss.toFixed(1)}`}
        {v.fixed.length > 0 && `. Fixed in ${v.fixed.join(", ")}`}.
      </p>
      {(v.affected?.length || 0) > 0 && (
        <>
          <Label>AFFECTED</Label>
          <ul className="flex flex-col gap-0.5">
            {v.affected!.map((a, i) => (
              <li key={i} className="[overflow-wrap:break-word]">
                <span className="font-medium">{a.name}</span> <span className="text-text-2">{a.versions}</span>
              </li>
            ))}
          </ul>
        </>
      )}
      <Label>KNOWN EXPLOITED</Label>
      <p>
        {k
          ? `On CISA's Known Exploited Vulnerabilities list${k.added ? ` since ${day(k.added)}` : ""}${k.ransomware ? ", used in ransomware campaigns" : ""}.`
          : "Not on CISA's Known Exploited Vulnerabilities list."}
      </p>
      <Label>REFERENCES</Label>
      <div className="flex flex-wrap gap-1.5">
        {v.nvd && <Ref url={v.nvd}>NVD</Ref>}
        {v.references?.map((r) => {
          const ghsa = r.url.match(/^https:\/\/github\.com\/advisories\/(GHSA-[\w-]+)$/i)?.[1];
          return (
            <Ref key={r.url} url={r.url}>
              {ghsa ? (
                <>
                  GitHub <span className="font-code text-[11.5px] text-text-3">{ghsa}</span>
                </>
              ) : (
                r.kind || host(r.url)
              )}
            </Ref>
          );
        })}
        {k && (
          <Ref
            url={`https://www.cisa.gov/known-exploited-vulnerabilities-catalog?search_api_fulltext=${encodeURIComponent(v.id)}`}
          >
            CISA KEV
          </Ref>
        )}
        {v.exploits?.map((e) =>
          e.url ? (
            <Ref key={e.source + e.id} url={e.url}>
              {e.source === "exploitdb" ? "ExploitDB" : e.source === "metasploit" ? "Metasploit" : e.source}{" "}
              <span className="font-code text-[11.5px] text-text-3">{e.label}</span>
            </Ref>
          ) : (
            <span
              key={e.source + e.id}
              className="inline-flex items-center gap-1.5 rounded-md border border-border px-2 py-1 text-[12.5px]"
            >
              {e.source} <span className="font-code text-[11.5px] text-text-3">{e.label}</span>
            </span>
          ),
        )}
        {!v.nvd && !v.references?.length && !k && !v.exploits?.length && <span className="text-text-3">None</span>}
      </div>
      {v.notes && (
        <>
          <Label>NOTES</Label>
          <p className="whitespace-pre-wrap [overflow-wrap:break-word]">{v.notes}</p>
        </>
      )}
      <div className="mt-3 flex items-center gap-3 text-[12px] text-text-3">
        <span className="min-w-0 flex-1">
          {v.checked
            ? `Checked ${when(v.checked)}${v.by ? ` by ${v.by === "you" ? "you" : "a chat"}` : ""}`
            : v.source === "nvd"
              ? "From NVD"
              : v.source === "exploitdb"
                ? "From ExploitDB"
                : v.source === "github"
                  ? "From GitHub"
                  : v.source?.startsWith("cyclonedx:")
                    ? `From ${v.source.slice(10)}`
                    : ""}
        </span>
        <Button size="sm" variant="outline" onClick={onEdit}>
          Edit
        </Button>
      </div>
    </div>
  );
}

const host = (u: string) => {
  try {
    return new URL(u).host;
  } catch {
    return u;
  }
};

// ---- adding and changing entries --------------------------------------------------------------------------------------

const lines = (s: string) =>
  s
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);

function Editor({ v, onClose, onSaved }: { v: Vuln | null; onClose: () => void; onSaved: (v: Vuln) => void }) {
  const a = v?.affected?.[0];
  const [id, setId] = useState(v?.id || "");
  const [title, setTitle] = useState(v?.title || "");
  const [vendor, setVendor] = useState(a?.vendor || "");
  const [product, setProduct] = useState(a?.product || "");
  const [from, setFrom] = useState(a?.version && a.version !== "*" ? a.version : a?.start || "");
  const [to, setTo] = useState(a?.end_excl ? "" : a?.end || "");
  const [fixed, setFixed] = useState(a?.fixed_in || "");
  const [severity, setSeverity] = useState(v?.severity || "");
  const [summary, setSummary] = useState(v?.summary || "");
  const [refs, setRefs] = useState("");
  const [edb, setEdb] = useState("");
  const [msf, setMsf] = useState("");
  const [notes, setNotes] = useState(v?.notes || "");
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const first = useRef<HTMLInputElement>(null);

  const rangeChanged =
    !v ||
    product !== (a?.product || "") ||
    vendor !== (a?.vendor || "") ||
    from !== (a?.version && a.version !== "*" ? a.version : a?.start || "") ||
    to !== (a?.end_excl ? "" : a?.end || "") ||
    fixed !== (a?.fixed_in || "");

  const save = async () => {
    const range: VulnRange = { vendor: vendor.trim(), product: product.trim() };
    if (from.trim() && !to.trim() && !fixed.trim()) range.version = from.trim();
    else {
      if (from.trim()) range.start = from.trim();
      if (to.trim()) range.end = to.trim();
      else if (fixed.trim()) {
        range.end = fixed.trim();
        range.end_excl = true;
      }
      if (to.trim() && fixed.trim()) range.fixed = fixed.trim();
    }
    const change: VulnChange = {
      id: id.trim() || undefined,
      title: title.trim(),
      summary: summary.trim(),
      severity,
      notes: notes.trim(),
      references: lines(refs).map((url) => ({ url })),
      exploits: [
        ...lines(edb).map((x) => ({ source: "exploitdb", id: x.replace(/^EDB-/i, "") })),
        ...lines(msf).map((x) => ({ source: "metasploit", id: x })),
      ],
    };
    if (rangeChanged && product.trim()) change.affected = [range];
    setBusy(true);
    try {
      const saved = await writeVuln(change, !v);
      onSaved(saved);
      onClose();
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(false);
    }
  };

  const field = (
    label: string,
    value: string,
    set: (s: string) => void,
    opts: { ref?: typeof first; mono?: boolean; placeholder?: string; disabled?: boolean } = {},
  ) => (
    <label className="flex min-w-0 flex-col gap-1.5">
      <span className="text-[12.5px] text-text-2">{label}</span>
      <input
        ref={opts.ref}
        className={cn("field w-full", opts.mono && "font-code")}
        value={value}
        placeholder={opts.placeholder}
        disabled={opts.disabled}
        spellCheck={false}
        onChange={(e) => set(e.target.value)}
      />
    </label>
  );
  const area = (label: string, value: string, set: (s: string) => void, rows = 2, placeholder?: string) => (
    <label className="flex flex-col gap-1.5">
      <span className="text-[12.5px] text-text-2">{label}</span>
      <textarea
        className="field w-full resize-y py-1.5"
        rows={rows}
        value={value}
        placeholder={placeholder}
        onChange={(e) => set(e.target.value)}
      />
    </label>
  );

  return (
    <Dialog
      open
      onClose={onClose}
      title={v ? `Edit ${v.id}` : "Add an entry"}
      initialFocus={first}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button
            disabled={busy || (!v && (!product.trim() || (!title.trim() && !summary.trim())))}
            onClick={() => void save()}
          >
            {v ? "Save" : "Add"}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        <div className="grid grid-cols-2 gap-3">
          {field("CVE", id, setId, { ref: first, mono: true, placeholder: "CVE-2024-0001", disabled: !!v })}
          <label className="flex min-w-0 flex-col gap-1.5">
            <span className="text-[12.5px] text-text-2">Severity</span>
            <Select
              value={severity || "none-set"}
              onChange={(s) => setSeverity(s === "none-set" ? "" : s)}
              options={[
                { value: "none-set", label: "Not set" },
                { value: "critical", label: "Critical" },
                { value: "high", label: "High" },
                { value: "medium", label: "Medium" },
                { value: "low", label: "Low" },
              ]}
            />
          </label>
        </div>
        {field("Title", title, setTitle)}
        <div className="grid grid-cols-2 gap-3">
          {field("Vendor", vendor, setVendor)}
          {field("Product", product, setProduct)}
        </div>
        <div className="grid grid-cols-3 gap-3">
          {field("Affected from", from, setFrom, { mono: true })}
          {field("Affected to", to, setTo, { mono: true })}
          {field("Fixed in", fixed, setFixed, { mono: true })}
        </div>
        {area("Summary", summary, setSummary, 3)}
        {area("Add references", refs, setRefs, 2, "One web address a line")}
        <div className="grid grid-cols-2 gap-3">
          {area("Add ExploitDB ids", edb, setEdb, 2, "EDB-49766")}
          {area("Add Metasploit modules", msf, setMsf, 2, "exploit/multi/http/…")}
        </div>
        {area("Notes", notes, setNotes, 3)}
        {err && <p className="text-[12.5px] text-[var(--change-del)]">{err}</p>}
      </div>
    </Dialog>
  );
}
