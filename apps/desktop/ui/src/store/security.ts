// The Security workbench's engagement (the backend's `security` command; docs/workbenches.md#security): the targets,
// scope and rules of engagement of the open session's project. Only the person changes it, here; the agent reads it
// and Leeway stops any tool call that names a target outside it. Read when the Engagement view shows and after each
// save made here.
import { create } from "zustand";
import { invoke } from "@/lib/transport";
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

const sec = <T>(action: string, args: Record<string, unknown> = {}) => invoke<T>("security", { action, args: { project: project(), ...args } });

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
export const blank = (e: Engagement) => !e.name && !e.client && !e.targets.length && !e.scope && !e.allowed.length && !e.not_allowed.length && !e.rules;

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
