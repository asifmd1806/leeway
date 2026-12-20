// The Research workbench's paper editor (the backend's `paper` command; docs/workbenches.md#research): a LaTeX file
// opened in a Research session gets Source, Split and Preview, a Build button and the build's errors and warnings.
// A build runs Tectonic on the paper the file is part of; its PDF shows in the preview. Saving builds again while the
// preview shows. `\cite{` completes from the library.
import { create } from "zustand";
import { invoke } from "@/lib/transport";
import { useWb } from "@/store/workbench";

export type PaperMode = "source" | "split" | "preview";

export interface BuildIssue {
  kind: "error" | "warning" | string;
  file?: string; // relative to the root's folder
  line?: number;
  message: string;
}

export interface Build {
  ok: boolean;
  summary: string;
  root?: string; // the root's path in its folder
  pdf?: string; // the PDF's path in its folder
  issues: BuildIssue[];
  bib: { file?: string; added: string[]; missing: string[] };
  log: string;
  secs: number;
  at: number;
}

export interface Citable {
  key: string;
  title: string;
  authors: string;
  year?: number;
}

interface PaperState {
  mode: Record<string, PaperMode>; // by doc key
  builds: Record<string, Build>; // by doc key: the last build started from that file
  building: Record<string, boolean>;
  errors: Record<string, string>; // a build that couldn't run at all
  existing: Record<string, string | null>; // a PDF found next to the file before any build
  cites: Citable[] | null;
  tectonic: boolean | null; // whether Tectonic is downloaded yet
}

export const usePaper = create<PaperState>(() => ({
  mode: {},
  builds: {},
  building: {},
  errors: {},
  existing: {},
  cites: null,
  tectonic: null,
}));
const set = usePaper.setState;
const get = usePaper.getState;

const paper = <T>(action: string, args: Record<string, unknown> = {}) => invoke<T>("paper", { action, args });

// Whether the open session has the Research workbench.
export const useResearch = () => useWb((s) => s.session.some((w) => w.name === "research"));

export const isTex = (path: string) => /\.tex$/i.test(path);

export function setMode(key: string, mode: PaperMode) {
  set((s) => ({ mode: { ...s.mode, [key]: mode } }));
}

export const modeOf = (key: string) => get().mode[key] || "split";

export async function buildPaper(key: string, root: number, path: string) {
  if (get().building[key]) return;
  set((s) => ({ building: { ...s.building, [key]: true }, errors: { ...s.errors, [key]: "" } }));
  try {
    const b = await paper<Build>("build", { root, path });
    set((s) => ({ builds: { ...s.builds, [key]: b }, tectonic: true }));
  } catch (e) {
    set((s) => ({ errors: { ...s.errors, [key]: String(e) } }));
  } finally {
    set((s) => ({ building: { ...s.building, [key]: false } }));
  }
}

export async function loadCites(force = false) {
  if (get().cites && !force) return;
  try {
    const r = await paper<{ papers: Citable[] }>("cites");
    set({ cites: r.papers || [] });
  } catch {
    set({ cites: [] });
  }
}

export async function loadTectonic() {
  if (get().tectonic != null) return;
  try {
    const r = await paper<{ ready: boolean }>("tectonic");
    set({ tectonic: r.ready });
  } catch {
    set({ tectonic: false });
  }
}

// A PDF already next to the file (`main.pdf` beside `main.tex`), shown before the first build here.
export async function findExisting(key: string, root: number, path: string) {
  if (key in get().existing) return;
  set((s) => ({ existing: { ...s.existing, [key]: null } }));
  const dir = path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "";
  const pdf = path.replace(/\.tex$/i, ".pdf");
  try {
    const r = await invoke<{ entries?: { name: string; kind: string }[] }>("files", {
      action: "list",
      args: { root, path: dir },
    });
    const name = pdf.split("/").pop();
    if ((r.entries || []).some((e) => e.name === name && e.kind === "file"))
      set((s) => ({ existing: { ...s.existing, [key]: pdf } }));
  } catch {
    // No listing: the preview waits for a build.
  }
}

// When the last build was, as the bar says it: "Built 3 s ago · 1 warning".
export function buildLine(b: Build, now: number): string {
  const ago = Math.max(0, Math.round(now / 1000 - b.at));
  const when =
    ago < 60 ? `${ago} s ago` : ago < 3600 ? `${Math.round(ago / 60)} min ago` : `${Math.round(ago / 3600)} h ago`;
  const rest = b.summary.split(" · ").slice(1);
  return [b.ok ? `Built ${when}` : `Build failed ${when}`, ...rest].join(" · ");
}

// The `\cite{` being typed before the caret, if any: where its current key starts and what's typed of it.
export function citeAt(text: string, caret: number): { from: number; typed: string } | null {
  const line = text.slice(text.lastIndexOf("\n", caret - 1) + 1, caret);
  const m = /\\[A-Za-z]*cite[A-Za-z]*\*?(?:\s*\[[^\]]*\])*\s*\{([^{}]*)$/.exec(line);
  if (!m) return null;
  const inside = m[1];
  const typed = inside.slice(inside.lastIndexOf(",") + 1).replace(/^\s+/, "");
  if (/\s/.test(typed)) return null;
  return { from: caret - typed.length, typed };
}
