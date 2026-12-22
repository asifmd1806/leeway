// The Security workbench's engagement (the backend's `security` command; docs/workbenches.md#security): the targets,
// scope and rules of engagement of the open session's project. The person changes it here; the agent reads it, adds
// targets, and Leeway stops any tool call that names a target outside it. Read when the Engagement view shows and after
// each save made here.
import { create } from "zustand";
import { invoke } from "@/lib/transport";
import type { CanvasBlock } from "@/components/side/Canvas";
import { useApp } from "@/store/app";

export type TargetKind = "web" | "api" | "host" | "network" | "repository" | "other";
export const KIND_LABEL: Record<TargetKind, string> = {
  web: "Web app",
  api: "API",
  host: "Host",
  network: "Network",
  repository: "Code repository",
  other: "Other",
};

export interface Target {
  value: string;
  kind: TargetKind;
  in_scope: boolean;
  notes?: string;
}

export interface Contact {
  name: string;
  role?: string;
}

export interface Engagement {
  name: string;
  client: string;
  starts: string;
  ends: string;
  type: string;
  window: string;
  scope: string;
  targets: Target[];
  allowed: string[];
  not_allowed: string[];
  rules: string;
  contacts: Contact[];
  authorisation: string;
  version: number;
  updated: number;
}

interface Sec {
  engagement: Engagement | null;
  project: string; // the project the engagement is of
  error: string | null;
}

export const useSec = create<Sec>(() => ({ engagement: null, project: "", error: null }));

const project = () => useApp.getState().projectId || "";

const sec = <T>(action: string, args: Record<string, unknown> = {}) =>
  invoke<T>("security", { action, args: { project: project(), ...args } });

let gen = 0;
export async function loadEngagement() {
  const pr = project();
  const mine = ++gen;
  if (!pr) return useSec.setState({ engagement: null, project: "", error: null });
  if (useSec.getState().project !== pr) useSec.setState({ engagement: null, project: pr });
  try {
    const r = await sec<{ engagement: Engagement }>("get");
    if (mine === gen) useSec.setState({ engagement: r.engagement, project: pr, error: null });
  } catch (e) {
    if (mine === gen) useSec.setState({ error: String(e) });
  }
}

// Saves the engagement as edited from `version`. Throws the backend's words when someone changed it in between.
export async function saveEngagement(e: Engagement, version: number) {
  const r = await sec<{ engagement: Engagement }>("save", { engagement: e, version });
  gen++;
  useSec.setState({ engagement: r.engagement, project: project(), error: null });
  return r.engagement;
}

// Whether nothing has been filled in yet.
export const blank = (e: Engagement) =>
  !e.name && !e.client && !e.targets.length && !e.scope && !e.allowed.length && !e.not_allowed.length && !e.rules;

// ---- assessments ----------------------------------------------------------------------------------------------------
// The project's assessment and finding files (assessments/ and assessments/findings/ in its folder), which the agent
// writes with its tools and the person may edit by hand. Read when the Assessments view shows.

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

export const useAsm = create<Asm>(() => ({ work: null, project: "", error: null }));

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

export const useRep = create<Rep>(() => ({ list: null, pages: {}, project: "", error: null }));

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
  known_exploited?: { cve: string; name?: string; added?: string; due?: string; ransomware?: boolean };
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
  error: string | null;
};

export const useVul = create<Vul>(() => ({
  status: null,
  products: [],
  empty: false,
  found: null,
  searching: false,
  error: null,
}));

export async function loadVulnStatus() {
  try {
    const r = await sec<{ status: VulnStatus; products: { key: string; count: number }[]; empty: boolean }>(
      "vulns_status",
    );
    useVul.setState({ status: r.status, products: r.products, empty: r.empty, error: null });
  } catch (e) {
    useVul.setState({ error: String(e) });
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
  const r = await sec<{ status: VulnStatus }>("vulns_update");
  useVul.setState({ status: r.status });
}

// ---- imported SBOMs --------------------------------------------------------------------------------------------------
// CycloneDX files imported into the project (the backend's `sbom*` actions): their components, versions, package URLs
// and dependencies, each checked against the database when read. Importing one also adds its vulnerabilities to the
// database.

export interface SbomBrief {
  id: string;
  name: string;
  file: string;
  format: string;
  imported: number;
  by: string;
  components: number;
  vulnerable: number;
  vulnerabilities: number;
}

export interface SbomKnown {
  id: string;
  severity: string;
  cvss?: number;
  known_exploited: boolean;
  exploit: boolean;
  fixed: string[];
  in_file: boolean;
  state?: string;
}

export interface SbomRow {
  ref: string;
  kind?: string;
  group?: string;
  name: string;
  version?: string;
  purl?: string;
  scope?: string;
  depends_on: string[];
  used_by: string[];
  known: SbomKnown[];
}

// The file's word that a vulnerability doesn't apply.
export const dismissed = (k: SbomKnown) =>
  ["not_affected", "false_positive", "resolved", "resolved_with_pedigree"].includes(k.state || "");

export const loadSboms = () => sec<{ sboms: SbomBrief[] }>("sboms").then((r) => r.sboms);
export const loadSbom = (id: string) => sec<{ sbom: SbomBrief; rows: SbomRow[] }>("sbom", { id });
export const importSbom = (name: string, text: string) =>
  sec<{ sbom: SbomBrief; added: number; known: number }>("sbom_import", { name, text });
export const removeSbom = (id: string) => sec<object>("sbom_remove", { id });
