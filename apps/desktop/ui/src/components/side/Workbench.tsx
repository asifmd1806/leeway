import { Atom, ChevronDown, FileText, FlaskConical, FolderTree, GitBranch, GitCompareArrows, List, ListChecks, PanelRight, RotateCw, SquareTerminal } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { ReviewSummary } from "@/components/review/ReviewSummary";
import { TerminalsView } from "@/components/terminal/Terminals";
import { Menu, MenuCheck, MenuContent, MenuTrigger } from "@/components/ui/menu";
import { Button } from "@/components/ui/button";
import { CopyButton, OpenFolderButton, Tag } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { parentDir } from "@/lib/format";
import { Markdown } from "@/lib/markdown";
import type { PanelInfo, WorkbenchInfo } from "@/lib/types";
import { fillInput, useApp } from "@/store/app";
import { openReview } from "@/store/compare";
import { APP_VIEWS, choosePanel, currentWorkbench, panelKey, pickStructure, refreshPanels, showWorkbench, useWb } from "@/store/workbench";
import { ReviewBar } from "@/components/review/ReviewBar";
import { ReviewDiff } from "@/components/review/ReviewDiff";
import type { DiffSpec } from "@/store/review";
import { FilesView } from "./files/FilesView";
import { PanelFrame } from "./SidePanel";
import { Select } from "@/components/ui/select";

const Empty = ({ children }: { children: ReactNode }) => <p className="my-0.5 text-[12.5px] text-text-3">{children}</p>;

// Label and value pairs on a two-column grid (a structure's facts, a workbench's card in Settings).
export function Facts({ rows, mono }: { rows: [string, ReactNode][]; mono?: boolean }) {
  const shown = rows.filter(([, v]) => v != null && v !== "");
  if (!shown.length) return null;
  return (
    <div className="mb-1 mt-0.5 grid grid-cols-[auto_1fr] gap-x-2.5 gap-y-[3px] text-[12px]">
      {shown.map(([k, v]) => (
        <div key={k} className="contents">
          <span className="whitespace-nowrap text-text-3">{k}</span>
          <span className={cn("min-w-0 text-text [overflow-wrap:anywhere]", mono && "font-code text-[11.5px] text-text-2")}>{v}</span>
        </div>
      ))}
    </div>
  );
}

// A panel's icon in the bar: by its view, or for a list by what its id says it holds.
function panelIcon(p: PanelInfo): ReactNode {
  switch (p.view) {
    case "files":
      return <FolderTree />;
    case "review":
      return <GitCompareArrows />;
    case "terminal":
      return <SquareTerminal />;
    case "structure":
      return <Atom />;
    case "markdown":
      return <FileText />;
  }
  if (/change|diff|git/.test(p.id)) return <GitBranch />;
  if (/test/.test(p.id)) return <FlaskConical />;
  if (/job|queue|run/.test(p.id)) return <ListChecks />;
  return <List />;
}

// The workbench panel: one of the session's workbenches at a time. Its panels are the tabs in the bar above it
// (Files, Changes, Review, Tests and Terminal for Dev); a workbench whose `layout` is `stack` shows them all, one
// under another, instead. When the session has several workbenches, a menu at the start of the bar switches.
export function WorkbenchPanel() {
  const list = useWb((s) => s.session);
  useWb((s) => s.current);
  const picked = useWb((s) => s.panel);
  const w = currentWorkbench();
  const stack = w?.layout === "stack";
  const tab = w && !stack ? w.panels.find((p) => p.id === picked[w.name]) || w.panels[0] : undefined;
  // Files and Terminal have nothing to refresh; Review reads the repository again.
  const refreshable = stack ? !!w?.panels.length : !!tab && (tab.view === "review" || !APP_VIEWS.includes(tab.view));
  return (
    <PanelFrame
      label="Workbench"
      lead={list.length > 1 && w ? <WorkbenchMenu list={list} current={w} /> : null}
      tabs={
        w && !stack
          ? w.panels.map((p) => ({
              id: p.id,
              label: p.title,
              icon: panelIcon(p),
              tip: p.title,
              selected: p.id === tab?.id,
              onSelect: () => choosePanel(w.name, p.id),
            }))
          : w && list.length < 2
            ? [{ id: w.name, label: w.title, icon: <PanelRight />, tip: `Workbench: ${w.title}`, selected: true, onSelect: () => {} }]
            : []
      }
      tools={
        refreshable ? (
          <Tip label="Refresh">
            <Button variant="ghost" size="icon" aria-label="Refresh the panels" onClick={() => void refreshPanels()}>
              <RotateCw />
            </Button>
          </Tip>
        ) : null
      }
      closeLabel="Hide the workbench panel"
      fill={!!tab && FILL_VIEWS.includes(tab.view)}
    >
      {w ? <Body w={w} tab={tab} /> : <div className="px-4 py-3"><Empty>This session has no workbench. Add one in Settings, under Workbenches.</Empty></div>}
    </PanelFrame>
  );
}

// The views that fill the panel edge to edge and scroll themselves.
const FILL_VIEWS = ["files", "terminal"];

// The switcher between the session's workbenches, at the start of the panel's bar.
function WorkbenchMenu({ list, current }: { list: WorkbenchInfo[]; current: WorkbenchInfo }) {
  return (
    <Menu>
      <Tip label="Switch workbench">
        <MenuTrigger asChild>
          <button
            type="button"
            aria-label={`Workbench: ${current.title}. Switch workbench`}
            className="flex h-7 max-w-[120px] shrink-0 items-center gap-1 rounded-sm px-1.5 text-[12.5px] font-semibold text-text hover:bg-surface-2 [&_svg]:size-3.5 [&_svg]:shrink-0"
          >
            <span className="truncate">{current.title}</span>
            <ChevronDown className="text-text-3" />
          </button>
        </MenuTrigger>
      </Tip>
      <MenuContent align="start">
        {list.map((x) => (
          <MenuCheck key={x.name} checked={x.name === current.name} onSelect={() => showWorkbench(x.name)}>
            {x.title}
          </MenuCheck>
        ))}
      </MenuContent>
    </Menu>
  );
}

function Body({ w, tab }: { w: WorkbenchInfo; tab?: PanelInfo }) {
  const missing = (w.requires || []).filter((r) => !r.found).map((r) => r.program);
  const stack = w.layout === "stack";
  const fill = !!tab && FILL_VIEWS.includes(tab.view);
  const note = !!missing.length && (
    <p className={cn("m-0 rounded-sm bg-surface px-2.5 py-2 text-[12.5px] text-text-2", fill && "mx-3 mt-2")}>
      {w.title} needs {missing.join(", ")}, which is not on this computer's PATH, so its panels may fail.
    </p>
  );
  if (fill && tab) {
    return (
      <div className="flex h-full min-h-0 flex-col">
        {note}
        <div className="min-h-0 flex-1">
          <Panel workbench={w.name} panel={tab.id} view={tab.view} />
        </div>
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-3 px-4 pb-[18px] pt-3">
      {note}
      {!w.panels.length && <Empty>{w.title} has no panels to show.</Empty>}
      {stack
        ? w.panels.map((p) => (
            <section key={p.id} className="flex flex-col gap-1.5">
              <h3 className="m-0 text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">{p.title}</h3>
              <Panel workbench={w.name} panel={p.id} view={p.view} />
            </section>
          ))
        : tab && <Panel workbench={w.name} panel={tab.id} view={tab.view} />}
    </div>
  );
}

function Panel({ workbench, panel, view }: { workbench: string; panel: string; view: string }) {
  if (view === "files") return <FilesView />;
  if (view === "review") return <ReviewSummary />;
  if (view === "terminal") return <TerminalsView />;
  return <CommandPanel workbench={workbench} panel={panel} view={view} />;
}

// A panel whose data comes from its command.
function CommandPanel({ workbench, panel, view }: { workbench: string; panel: string; view: string }) {
  const key = panelKey(workbench, panel);
  const data = useWb((s) => s.data[key]) as Record<string, unknown> | string | undefined;
  const error = useWb((s) => s.errors[key]);
  if (error) return <p className="m-0 whitespace-pre-wrap rounded-sm border border-border-strong px-2.5 py-2 font-code text-[11.5px]">{error}</p>;
  if (data == null) return <Empty>Loading…</Empty>;
  if (view === "structure") return <StructureView data={data as StructureData} pkey={key} />;
  if (view === "markdown") return <MarkdownView data={data} />;
  return <ListView data={data as ListData} pkey={key} />;
}

// ---- view: list ----------------------------------------------------------------------------------------------------

interface ListItem {
  title?: string;
  detail?: string;
  badge?: string;
  status?: string;
  path?: string;
  body?: string;
  format?: string;
  review?: { path?: string; old_path?: string | null }; // a diff item with review comments (docs/review-comments.md)
}
interface ListData {
  review?: DiffSpec; // the diff the items show, when they take review comments
  note?: string;
  empty?: string;
  items?: ListItem[];
  // A button that puts `prompt` in the message box, or with `open: "review"` opens the review of the changes.
  actions?: { label?: string; prompt?: string; open?: string }[];
}

const openRows = new Set<string>();

function Diff({ text }: { text: string }) {
  return (
    <pre className="m-0 max-h-[260px] overflow-auto border-t border-border p-2.5 font-code text-[11.5px] leading-normal">
      {String(text)
        .split("\n")
        .map((line, i) => (
          <span
            key={i}
            className={cn(
              "block min-h-[1.5em] whitespace-pre-wrap",
              line.startsWith("@@") ? "italic text-text-3" : line.startsWith("+") ? "bg-surface-2 text-text" : line.startsWith("-") ? "text-text-3 line-through decoration-border-strong" : "text-text-2",
            )}
          >
            {line}
          </span>
        ))}
    </pre>
  );
}

function StatusDot({ status }: { status?: string }) {
  const s = status && ["ok", "fail", "running"].includes(status) ? status : null;
  return <span className={cn("wb-dot", s)} title={s ? { ok: "Done", fail: "Failed", running: "Running" }[s] : undefined} />;
}

function ListRow({ it, pkey, review }: { it: ListItem; pkey: string; review?: DiffSpec }) {
  const id = `${pkey}/${it.title}`;
  const [open, setOpen] = useState(openRows.has(id));
  const head = (
    <div className="group/row flex min-w-0 items-start gap-2 py-1.5 pl-2.5 pr-1.5">
      {it.status && <StatusDot status={it.status} />}
      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 items-center gap-2">
          <span className="min-w-0 truncate font-code text-[12px] font-medium" title={String(it.title ?? "")}>
            {String(it.title ?? "")}
          </span>
          {it.badge && <Tag>{String(it.badge)}</Tag>}
        </div>
        {it.detail && <div className="mt-px text-[11.5px] text-text-3">{String(it.detail)}</div>}
      </div>
      {it.path && (
        <span
          className="inline-flex shrink-0 items-center opacity-0 transition-opacity duration-100 group-hover/row:opacity-100 group-focus-within/row:opacity-100 [&_button]:opacity-100"
          onClick={(e) => e.stopPropagation()}
        >
          <OpenFolderButton path={parentDir(it.path)} label="Open the folder it's in" />
          <CopyButton value={it.path} />
        </span>
      )}
    </div>
  );
  if (!it.body) return <div className="min-w-0 rounded-sm border border-border bg-bg">{head}</div>;
  const toggle = () => {
    const next = !open;
    setOpen(next);
    if (next) openRows.add(id);
    else openRows.delete(id);
  };
  return (
    <div className="min-w-0 rounded-sm border border-border bg-bg">
      <div
        role="button"
        tabIndex={0}
        aria-expanded={open}
        onClick={toggle}
        onKeyDown={(e) => {
          if ((e.key === "Enter" || e.key === " ") && e.target === e.currentTarget) {
            e.preventDefault();
            toggle();
          }
        }}
        className="cursor-pointer rounded-sm hover:bg-surface"
      >
        {head}
      </div>
      {open &&
        (it.format === "diff" && review && it.review?.path ? (
          <ReviewDiff path={it.review.path} oldPath={it.review.old_path} text={it.body} diff={review} className="border-t border-border" />
        ) : it.format === "diff" ? (
          <Diff text={it.body} />
        ) : (
          <pre className="m-0 max-h-[260px] overflow-y-auto whitespace-pre-wrap border-t border-border p-2.5 font-code text-[11.5px] leading-normal text-text-2 [overflow-wrap:anywhere]">
            {String(it.body)}
          </pre>
        ))}
    </div>
  );
}

function ListView({ data, pkey }: { data: ListData; pkey: string }) {
  const items = Array.isArray(data.items) ? data.items : [];
  const actions = (Array.isArray(data.actions) ? data.actions : []).filter((a) => a && a.label && (a.prompt || a.open === "review"));
  const review = data.review && typeof data.review.base === "string" ? { base: data.review.base, head: data.review.head ?? null } : undefined;
  return (
    <div className="flex flex-col gap-1.5">
      {data.note && <p className="m-0 font-code text-[12px] text-text-2">{String(data.note)}</p>}
      {review && <ReviewBar diff={review} files={items.map((it) => it.review?.path).filter((p): p is string => !!p)} />}
      {!items.length && <Empty>{String(data.empty || "Nothing to show yet.")}</Empty>}
      {items.map((it, i) => (
        <ListRow key={`${it.title}-${i}`} it={it} pkey={pkey} review={review} />
      ))}
      {!!actions.length && (
        <div className="mt-1 flex flex-wrap gap-1.5">
          {actions.map((a, i) =>
            a.open === "review" ? (
              <Button key={i} size="sm" onClick={openReview}>
                <GitCompareArrows />
                {String(a.label)}
              </Button>
            ) : (
              <Button key={i} size="sm" title="Put this in the message box" onClick={() => fillInput(String(a.prompt))}>
                {String(a.label)}
              </Button>
            ),
          )}
        </div>
      )}
    </div>
  );
}

// ---- view: markdown ------------------------------------------------------------------------------------------------

function MarkdownView({ data }: { data: unknown }) {
  const d = data as { markdown?: string; empty?: string } | string;
  const text = typeof d === "string" ? d : d.markdown;
  if (!text) return <Empty>{String((typeof d === "object" && d.empty) || "Nothing to show yet.")}</Empty>;
  return (
    <div className="text-[13px]">
      <Markdown text={String(text)} />
    </div>
  );
}

// ---- view: structure -----------------------------------------------------------------------------------------------
// Alpha-carbon traces drawn on a canvas: drag to turn, scroll or pinch to zoom, double-click to reset. Predicted
// structures are coloured by pLDDT in the bands AlphaFold DB uses; experimental ones in grey by depth. Each
// structure is [[chain, residue number, residue name, x, y, z, pLDDT or B-factor], ...].

type AtomRow = [string, number, string, number, number, number, number];
interface Structure {
  name: string;
  title?: string;
  source?: string;
  path?: string;
  confidence?: string;
  atoms: AtomRow[];
  summary?: {
    residues?: number;
    chains?: string[];
    mean_plddt?: number;
    share_below_70?: number;
    low_confidence?: string[];
    radius_of_gyration?: number;
  };
}
interface StructureData {
  empty?: string;
  structures?: Structure[];
}

const PLDDT_BANDS = [
  { min: 90, color: "#0053d6", label: "Very high (≥ 90)" },
  { min: 70, color: "#65cbf3", label: "Confident (70–90)" },
  { min: 50, color: "#ffdb13", label: "Low (50–70)" },
  { min: -Infinity, color: "#ff7d45", label: "Very low (< 50)" },
];
const plddtColor = (b: number) => PLDDT_BANDS.find((x) => b >= x.min)!.color;

function StructureView({ data, pkey }: { data: StructureData; pkey: string }) {
  const picked = useWb((s) => s.picked[pkey]);
  const list = Array.isArray(data.structures) ? data.structures.filter((s) => Array.isArray(s.atoms) && s.atoms.length) : [];
  if (!list.length) return <Empty>{String(data.empty || "No structures yet.")}</Empty>;
  const name = list.some((s) => s.name === picked) ? picked : list[0].name;
  const s = list.find((x) => x.name === name)!;
  const sum = s.summary || {};
  return (
    <div className="flex flex-col gap-2">
      {list.length > 1 ? (
        <Select
          label="Structure"
          size="sm"
          value={name}
          onChange={(v) => pickStructure(pkey, v)}
          options={list.map((x) => ({ value: x.name, label: x.title && x.title !== x.name ? `${x.title} (${x.name})` : x.name }))}
        />
      ) : (
        <div className="text-[13px] font-semibold">{s.title || s.name}</div>
      )}
      <Viewer s={s} />
      <p className="m-0 text-[11.5px] text-text-3">Drag to turn, scroll to zoom, double-click to reset.</p>
      {s.confidence === "plddt" && (
        <div className="grid grid-cols-2 gap-x-2.5 gap-y-[3px] text-[11.5px] text-text-2">
          {PLDDT_BANDS.map((b) => (
            <span key={b.label} className="flex items-center gap-1.5">
              <span className="size-2.5 shrink-0 rounded-[2px]" style={{ background: b.color }} />
              {b.label}
            </span>
          ))}
        </div>
      )}
      <div>
        <Facts
          rows={[
            ["Source", s.source],
            ["Residues", sum.residues],
            ["Chains", (sum.chains || []).join(", ")],
            ["Mean pLDDT", sum.mean_plddt != null ? `${sum.mean_plddt} (${Math.round(100 * (sum.share_below_70 || 0))}% below 70)` : null],
            ["Low confidence", sum.low_confidence ? (sum.low_confidence.length ? sum.low_confidence.join(", ") : "none") : null],
            ["Radius of gyration", sum.radius_of_gyration != null ? `${sum.radius_of_gyration} Å` : null],
          ]}
        />
        {s.path && (
          <div className="group/row flex min-w-0 items-center gap-1">
            <code className="tail-cut min-w-0 flex-1 font-code text-[11.5px]" title={s.path}>
              <bdi>{s.path}</bdi>
            </code>
            <span className="inline-flex shrink-0 items-center opacity-0 transition-opacity duration-100 group-hover/row:opacity-100 group-focus-within/row:opacity-100 [&_button]:opacity-100">
              <OpenFolderButton path={parentDir(s.path)} label="Open the folder it's in" />
              <CopyButton value={s.path} />
            </span>
          </div>
        )}
      </div>
    </div>
  );
}

function Viewer({ s }: { s: Structure }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const tip = useRef<HTMLDivElement>(null);
  const theme = useApp((st) => st.info?.settings.appearance);
  useEffect(() => {
    const c = canvas.current;
    const t = tip.current;
    if (!c || !t) return;
    return drawStructure(c, t, s);
  }, [s, theme]);
  return (
    <div className="relative rounded-sm border border-border bg-bg">
      <canvas ref={canvas} role="img" aria-label={`${s.title || s.name}: alpha-carbon trace`} className="block h-[280px] w-full cursor-grab touch-none active:cursor-grabbing" />
      <div ref={tip} hidden className="pointer-events-none absolute whitespace-nowrap rounded bg-text px-1.5 py-0.5 font-code text-[11px] text-bg" />
    </div>
  );
}

// Draws the trace and wires its pointer handlers; returns a function that takes them off again.
function drawStructure(canvas: HTMLCanvasElement, tip: HTMLDivElement, s: Structure) {
  const atoms = s.atoms.map((a) => ({ chain: a[0], resi: a[1], resn: a[2], x: a[3], y: a[4], z: a[5], b: a[6] }));
  const n = atoms.length;
  const cx = atoms.reduce((t, a) => t + a.x, 0) / n;
  const cy = atoms.reduce((t, a) => t + a.y, 0) / n;
  const cz = atoms.reduce((t, a) => t + a.z, 0) / n;
  for (const a of atoms) {
    a.x -= cx;
    a.y -= cy;
    a.z -= cz;
  }
  // Fit the bulk of the structure, not a stray tail: the distance that 95% of residues are within.
  const dists = atoms.map((a) => Math.hypot(a.x, a.y, a.z)).sort((p, q) => p - q);
  const radius = Math.max(1, dists[Math.min(n - 1, Math.floor(0.95 * n))]);
  // Bonds between neighbouring residues of a chain; a gap in the model breaks the trace.
  const bonds: [number, number][] = [];
  for (let i = 1; i < n; i++) {
    const p = atoms[i - 1];
    const q = atoms[i];
    if (p.chain === q.chain && Math.hypot(p.x - q.x, p.y - q.y, p.z - q.z) < 4.6) bonds.push([i - 1, i]);
  }
  const chains = [...new Set(atoms.map((a) => a.chain))];
  const plddt = s.confidence === "plddt";
  const view = { yaw: 0.6, pitch: -0.35, zoom: 1 };
  let shown: { i: number; sx: number; sy: number; z: number }[] = [];

  function draw() {
    const dpr = window.devicePixelRatio || 1;
    const w = canvas.clientWidth || 280;
    const h = canvas.clientHeight || 280;
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
    }
    const g = canvas.getContext("2d");
    if (!g) return;
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.clearRect(0, 0, w, h);
    const text = getComputedStyle(document.documentElement).getPropertyValue("--text").trim() || "#111";
    const cyaw = Math.cos(view.yaw),
      syaw = Math.sin(view.yaw);
    const cp = Math.cos(view.pitch),
      sp = Math.sin(view.pitch);
    const scale = (0.46 * Math.min(w, h) * view.zoom) / radius;
    shown = atoms.map((a, i) => {
      const x1 = a.x * cyaw + a.z * syaw;
      const z1 = -a.x * syaw + a.z * cyaw;
      const y2 = a.y * cp - z1 * sp;
      const z2 = a.y * sp + z1 * cp;
      return { i, sx: w / 2 + x1 * scale, sy: h / 2 - y2 * scale, z: z2 };
    });
    const segs = bonds.map(([i, j]) => ({ i, j, z: (shown[i].z + shown[j].z) / 2 }));
    segs.sort((p, q) => p.z - q.z);
    g.lineCap = "round";
    for (const seg of segs) {
      const a = shown[seg.i];
      const b = shown[seg.j];
      const depth = (seg.z / radius + 1) / 2; // 0 far .. 1 near
      g.globalAlpha = 0.35 + 0.65 * Math.max(0, Math.min(1, depth));
      g.lineWidth = Math.max(1.2, (1.4 + 2.2 * depth) * Math.min(1.6, Math.sqrt(view.zoom)));
      if (plddt) {
        g.strokeStyle = plddtColor(Math.min(atoms[seg.i].b, atoms[seg.j].b));
      } else {
        // Chains in steps of grey; the theme's text colour for the first.
        const k = chains.indexOf(atoms[seg.i].chain);
        g.strokeStyle = text;
        g.globalAlpha *= 1 - 0.45 * ((k % 3) / 2);
      }
      g.beginPath();
      g.moveTo(a.sx, a.sy);
      g.lineTo(b.sx, b.sy);
      g.stroke();
    }
    g.globalAlpha = 1;
    // A lone residue (or a structure with no bonds) still shows as dots.
    if (!bonds.length) {
      g.fillStyle = text;
      for (const a of shown) {
        g.beginPath();
        g.arc(a.sx, a.sy, 2, 0, 2 * Math.PI);
        g.fill();
      }
    }
  }

  let drag: { x: number; y: number; yaw: number; pitch: number } | null = null;
  const down = (e: PointerEvent) => {
    drag = { x: e.clientX, y: e.clientY, yaw: view.yaw, pitch: view.pitch };
    canvas.setPointerCapture(e.pointerId);
    tip.hidden = true;
  };
  const move = (e: PointerEvent) => {
    if (drag) {
      view.yaw = drag.yaw + (e.clientX - drag.x) * 0.01;
      view.pitch = Math.max(-1.55, Math.min(1.55, drag.pitch + (e.clientY - drag.y) * 0.01));
      draw();
      return;
    }
    const r = canvas.getBoundingClientRect();
    const mx = e.clientX - r.left;
    const my = e.clientY - r.top;
    let best: (typeof shown)[number] | null = null;
    for (const p of shown) {
      const d = Math.hypot(p.sx - mx, p.sy - my);
      if (d < 7 && (!best || p.z > best.z)) best = p;
    }
    if (!best) {
      tip.hidden = true;
      return;
    }
    const a = atoms[best.i];
    tip.textContent = `${a.chain}:${a.resn} ${a.resi}  ·  ${plddt ? "pLDDT" : "B"} ${a.b}`;
    tip.style.left = `${Math.min(best.sx + 10, r.width - 140)}px`;
    tip.style.top = `${Math.max(best.sy - 26, 2)}px`;
    tip.hidden = false;
  };
  const end = () => (drag = null);
  const leave = () => (tip.hidden = true);
  const wheel = (e: WheelEvent) => {
    e.preventDefault();
    view.zoom = Math.max(0.3, Math.min(8, view.zoom * Math.exp(-e.deltaY * 0.0015)));
    draw();
  };
  const reset = () => {
    Object.assign(view, { yaw: 0.6, pitch: -0.35, zoom: 1 });
    draw();
  };
  canvas.addEventListener("pointerdown", down);
  canvas.addEventListener("pointermove", move);
  canvas.addEventListener("pointerup", end);
  canvas.addEventListener("pointercancel", end);
  canvas.addEventListener("pointerleave", leave);
  canvas.addEventListener("wheel", wheel, { passive: false });
  canvas.addEventListener("dblclick", reset);
  const ro = typeof ResizeObserver === "function" ? new ResizeObserver(draw) : null;
  ro?.observe(canvas);
  draw();
  return () => {
    canvas.removeEventListener("pointerdown", down);
    canvas.removeEventListener("pointermove", move);
    canvas.removeEventListener("pointerup", end);
    canvas.removeEventListener("pointercancel", end);
    canvas.removeEventListener("pointerleave", leave);
    canvas.removeEventListener("wheel", wheel);
    canvas.removeEventListener("dblclick", reset);
    ro?.disconnect();
  };
}
