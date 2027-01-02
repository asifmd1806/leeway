import { workspaceScope, workspaceKey } from "@/lib/workspace";
// The Security workbench's engagement (the backend's `security` command; docs/workbenches.md#security): the open
// session's project's engagement.md, which the person and the agent both write, and the targets read from it. Read
// when the Engagement view shows.
import { create } from "zustand";
import { invoke } from "@/lib/transport";
import type { CanvasBlock } from "@/components/side/Canvas";
import { useApp } from "@/store/app/state";

export const KIND_LABEL: Record<string, string> = {
  web: "Web app",
  api: "API",
  host: "Host",
  network: "Network",
  repository: "Code repository",
};

export interface Target {
  value: string;
  kind: string;
  in_scope: boolean;
  notes?: string;
}

export interface Engagement {
  text: string; // engagement.md as written; empty when there is none yet
  file: string; // relative to the project folder
  targets: Target[];
}

interface Sec {
  engagement: Engagement | null;
  project: string; // the project the engagement is of
  error: string | null;
}

export const useSec = create<Sec>(() => ({
  engagement: null,
  project: "",
  error: null,
}));

const project = () => workspaceKey(useApp.getState());

const sec = <T>(action: string, args: Record<string, unknown> = {}) =>
  invoke<T>("security", {
    action,
    args: { ...args, ...(workspaceScope(useApp.getState()) ?? {}) },
  });

let gen = 0;
export async function loadEngagement() {
  const pr = project();
  const mine = ++gen;
  if (!pr) return useSec.setState({ engagement: null, project: "", error: null });
  if (useSec.getState().project !== pr) useSec.setState({ engagement: null, project: pr });
  try {
    const r = await sec<Engagement>("get");
    if (mine === gen) useSec.setState({ engagement: r, project: pr, error: null });
  } catch (e) {
    if (mine === gen) useSec.setState({ error: String(e) });
  }
}

// Starts engagement.md from the template, and returns it.
export async function createEngagement() {
  const owner = project();
  const r = await sec<Engagement>("create");
  if (project() === owner) {
    gen++;
    useSec.setState({ engagement: r, project: owner, error: null });
  }
  return r;
}

// ---- assessments ----------------------------------------------------------------------------------------------------
// The project's assessment and finding files (assessments/ and assessments/findings/ in its folder), which the agent
// writes with its file tools and the person may edit by hand. Read when the Assessments view shows.

export interface Assessment {
  id: string;
  file: string; // relative to the project folder
  target: string;
  assessed: string;
  status: string;
  by: string;
  updated: string;
  fields: Record<string, string>;
  text: string;
}

export interface Finding {
  id: string;
  file: string;
  title: string;
  severity: string;
  target: string;
  verified: string;
  found_in: string;
  confirmed_in: string;
  cvss: string;
  cve: string;
  evidence: string[];
  by: string;
  updated: string;
  fields: Record<string, string>;
  text: string;
}

export interface Work {
  assessments: Assessment[];
  findings: Finding[]; // worst first
  targets: Target[];
}

interface Asm {
  work: Work | null;
  project: string;
  error: string | null;
}

export const useAsm = create<Asm>(() => ({
  work: null,
  project: "",
  error: null,
}));

let agen = 0;
export async function loadAssessments() {
  const pr = project();
  const mine = ++agen;
  if (!pr) return useAsm.setState({ work: null, project: "", error: null });
  if (useAsm.getState().project !== pr) useAsm.setState({ work: null, project: pr, error: null });
  try {
    const w = await sec<Work>("assessments");
    if (mine === agen) useAsm.setState({ work: w, project: pr, error: null });
  } catch (e) {
    if (mine === agen) useAsm.setState({ error: String(e) });
  }
}

// How bad a severity is, 4 (critical) to 0 (info); -1 for anything else.
export const SEVERITY = ["info", "low", "medium", "high", "critical"];
export const rank = (s: string) => SEVERITY.indexOf(s.trim().toLowerCase());

// An assessment's findings: those found or confirmed in it, worst first.
export const findingsOf = (w: Work, id: string) => w.findings.filter((f) => f.found_in === id || f.confirmed_in === id);

// ---- reports ---------------------------------------------------------------------------------------------------------
// The project's reports (files in reports/, docs/workbenches.md#the-security-workbench): pages of canvas blocks, some
// of them live parts drawn from the engagement and the assessment files. `stale` names the live blocks that no longer
// show what the files say; Update writes them again and leaves the hand-written blocks alone.

export interface LivePart {
  part: "counts" | "findings" | "finding" | "assessments" | "engagement";
  target?: string;
  finding?: string;
}

export interface ReportBrief {
  id: string;
  title: string;
  file: string;
  version: number;
  live: Record<string, LivePart>;
  stale: string[];
  created: number;
  updated: number;
  by: string;
  chats: string[];
}

export interface Report extends ReportBrief {
  blocks: CanvasBlock[];
}

interface Rep {
  list: ReportBrief[] | null;
  pages: Record<string, Report>;
  project: string;
  error: string | null;
}

export const useRep = create<Rep>(() => ({
  list: null,
  pages: {},
  project: "",
  error: null,
}));

let rgen = 0;
export async function loadReports() {
  const pr = project();
  const mine = ++rgen;
  if (!pr) return useRep.setState({ list: null, pages: {}, project: "", error: null });
  if (useRep.getState().project !== pr) useRep.setState({ list: null, pages: {}, project: pr, error: null });
  try {
    const r = await sec<{ reports: ReportBrief[] }>("reports");
    if (mine === rgen) useRep.setState({ list: r.reports, project: pr, error: null });
  } catch (e) {
    if (mine === rgen) useRep.setState({ error: String(e) });
  }
}

const keep = (pr: string, r: Report) => {
  if (useRep.getState().project !== pr) return;
  useRep.setState((s) => ({
    pages: { ...s.pages, [r.id]: r },
    list: s.list?.map((b) => (b.id === r.id ? { ...b, ...r } : b)) || s.list,
  }));
};

export async function loadReport(id: string) {
  const pr = project();
  keep(pr, await sec<Report>("report", { id }));
}

// The person's Update: the report's live parts written again from the files as they are now.
export async function updateReport(id: string) {
  const pr = project();
  keep(pr, await sec<Report>("report_update", { id }));
}

// ---- the vulnerability database ---------------------------------------------------------------------------------------
// Known vulnerabilities and pointers to public exploits by product and version (the backend's `vulns_*` actions),
// shared by every security project. It's filled from NVD, CISA's known exploited list and ExploitDB's index (Update
// now, and once a day when the panel opens), and from entries people add. It holds pointers, never exploit code.

export interface VulnRange {
  vendor?: string;
  product: string;
  version?: string;
  start?: string;
  start_excl?: boolean;
  end?: string;
  end_excl?: boolean;
  text?: string;
  fixed?: string;
  // Filled in by the backend.
  versions?: string;
  name?: string;
  fixed_in?: string;
}

export interface VulnLink {
  url: string;
  kind?: string;
}

export interface VulnExploit {
  source: string;
  id: string;
  title?: string;
  verified?: boolean;
  url?: string;
  label?: string;
}

export interface Vuln {
  id: string;
  title?: string;
  summary?: string;
  severity?: string;
  cvss?: number;
  vector?: string;
  published?: string;
  affected?: VulnRange[];
  references?: VulnLink[];
  exploits?: VulnExploit[];
  known_exploited?: {
    cve: string;
    name?: string;
    added?: string;
    due?: string;
    ransomware?: boolean;
  };
  notes?: string;
  checked?: number;
  source?: string;
  by?: string;
  ghsa?: string[];
  nvd: string;
  headline: string;
  fixed: string[];
}

export interface VulnSource {
  name: "nvd" | "kev" | "exploitdb" | "github";
  updated: number;
  count: number;
  error?: string;
  partial?: boolean;
}

export interface VulnStatus {
  sources: VulnSource[];
  running: boolean;
  step?: string;
  phase?: "downloading" | "processing" | "indexing";
  downloaded?: number;
}

export interface VulnQuery {
  query: string;
  version: string;
  severity: string[];
  known_exploited: boolean;
  exploit: boolean;
}

export interface VulnChange {
  id?: string;
  title?: string;
  summary?: string;
  severity?: string;
  cvss?: number;
  affected?: VulnRange[];
  references?: VulnLink[];
  exploits?: { source: string; id: string; title?: string }[];
  notes?: string;
}

type Vul = {
  status: VulnStatus | null;
  products: { key: string; count: number }[];
  empty: boolean;
  found: { entries: Vuln[]; total: number; products: string[] } | null;
  searching: boolean;
  refreshing: boolean;
  refreshCompleted: number;
  error: string | null;
};

export const useVul = create<Vul>(() => ({
  status: null,
  products: [],
  empty: false,
  found: null,
  searching: false,
  refreshing: false,
  refreshCompleted: 0,
  error: null,
}));

let vulnStatusGeneration = 0;
let vulnStatusReading = false;
let vulnStatusReload = false;
export async function loadVulnStatus() {
  if (useVul.getState().refreshing) return;
  if (vulnStatusReading) {
    vulnStatusReload = true;
    return;
  }
  vulnStatusReading = true;
  const mine = ++vulnStatusGeneration;
  try {
    const r = await sec<{
      status: VulnStatus;
      products: { key: string; count: number }[];
      empty: boolean;
    }>("vulns_status");
    if (mine === vulnStatusGeneration)
      useVul.setState({
        status: r.status,
        products: r.products,
        empty: r.empty,
        error: null,
      });
  } catch (e) {
    if (mine === vulnStatusGeneration) useVul.setState({ error: String(e) });
  } finally {
    vulnStatusReading = false;
    if (vulnStatusReload) {
      vulnStatusReload = false;
      void loadVulnStatus();
    }
  }
}

let vgen = 0;
export async function searchVulns(q: VulnQuery) {
  const mine = ++vgen;
  const blank = !q.query.trim() && !q.known_exploited && !q.exploit;
  if (blank) return useVul.setState({ found: null, searching: false });
  useVul.setState({ searching: true });
  try {
    const r = await sec<{ entries: Vuln[]; total: number; products: string[] }>("vulns_search", { ...q, limit: 100 });
    if (mine === vgen) useVul.setState({ found: r, searching: false, error: null });
  } catch (e) {
    if (mine === vgen) useVul.setState({ searching: false, error: String(e) });
  }
}

// The person's new entry (`add`) or change to one; the entry as it reads now.
export async function writeVuln(change: VulnChange, add: boolean) {
  const v = await sec<Vuln>("vuln_write", { change, add });
  useVul.setState((s) => ({
    empty: false,
    found: s.found
      ? {
          ...s.found,
          entries: s.found.entries.some((x) => x.id === v.id)
            ? s.found.entries.map((x) => (x.id === v.id ? v : x))
            : [v, ...s.found.entries],
        }
      : { entries: [v], total: 1, products: [] },
  }));
  return v;
}

export async function updateVulns() {
  if (useVul.getState().refreshing || useVul.getState().status?.running) return;
  const mine = ++vulnStatusGeneration;
  useVul.setState({ refreshing: true, error: null });
  let finished = false;
  try {
    const r = await sec<{ status: VulnStatus }>("vulns_update");
    if (mine === vulnStatusGeneration) {
      finished = !r.status.running;
      useVul.setState((s) => ({
        status: r.status,
        // An immediate completion has no running-to-idle transition for the view to observe.
        refreshCompleted: s.refreshCompleted + (finished ? 1 : 0),
      }));
    }
  } catch (e) {
    if (mine === vulnStatusGeneration) useVul.setState({ error: String(e) });
  } finally {
    useVul.setState({ refreshing: false });
    // A small import can finish before the command returns. Refresh the list even without a running -> idle poll.
    if (finished) void loadVulnStatus();
  }
}

// Vulnerability catalog is intentionally machine-wide, but engagement, reports
// and assessments are owned by the active Space or legacy Project.
useApp.subscribe((next, previous) => {
  const owner = workspaceKey(next);
  if (owner === workspaceKey(previous)) return;
  gen++;
  agen++;
  rgen++;
  useSec.setState({ project: owner, engagement: null, error: null });
  useAsm.setState({ project: owner, work: null, error: null });
  useRep.setState({ project: owner, list: null, pages: {}, error: null });
});
