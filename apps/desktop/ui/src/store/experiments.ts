// The Research workbench's experiments (the backend's `experiments` command; docs/workbenches.md#research): pages of
// canvas blocks with a status, kept with the open session's project so every chat in it shares them. The list is
// read when the Experiments view or an experiment's tab shows, after each of the agent's tool calls (it may have
// changed one) and after each change made here. An experiment's page is read again whenever its version changes.
import { create } from "zustand";
import { invoke } from "@/lib/transport";
import type { CanvasBlock } from "@/components/side/Canvas";
import { useApp } from "@/store/app";
import { toast } from "@/store/toast";

export type XStatus = "planned" | "running" | "done" | "failed";
export const STATUSES: XStatus[] = ["planned", "running", "done", "failed"];
export const STATUS_LABEL: Record<XStatus, string> = {
  planned: "Planned",
  running: "Running",
  done: "Done",
  failed: "Failed",
};

export interface Experiment {
  id: string;
  title: string;
  question: string;
  status: XStatus;
  note?: string;
  runs?: { done: number; total: number };
  version: number;
  created: number;
  updated: number;
  started?: number;
  finished?: number;
  by: string; // a chat's session id, or "you"
  chats: string[]; // the chats that changed it
}

export interface ExperimentPage extends Experiment {
  blocks: CanvasBlock[];
}

interface Xp {
  list: Experiment[] | null;
  project: string; // the project the list is of
  error: string | null;
  pages: Record<string, ExperimentPage>; // by id, read when its tab shows
}

export const useXp = create<Xp>(() => ({ list: null, project: "", error: null, pages: {} }));

const project = () => useApp.getState().projectId || "";

const xp = <T>(action: string, args: Record<string, unknown> = {}) =>
  invoke<T>("experiments", { action, args: { project: project(), ...args } });

let gen = 0;
export async function loadExperiments() {
  const pr = project();
  const mine = ++gen;
  if (!pr) return useXp.setState({ list: [], project: "", error: null });
  if (useXp.getState().project !== pr) useXp.setState({ list: null, project: pr, pages: {} });
  try {
    const r = await xp<{ experiments: Experiment[] }>("list");
    if (mine === gen) useXp.setState({ list: r.experiments, project: pr, error: null });
  } catch (e) {
    if (mine === gen) useXp.setState({ error: String(e) });
  }
}

export async function loadExperiment(id: string) {
  try {
    const p = await xp<ExperimentPage>("get", { id });
    useXp.setState((s) => ({ pages: { ...s.pages, [id]: p } }));
  } catch (e) {
    toast(String(e));
  }
}

function replace(x: Experiment) {
  useXp.setState((s) => ({
    list: s.list ? s.list.map((y) => (y.id === x.id ? x : y)) : s.list,
    pages: s.pages[x.id] ? { ...s.pages, [x.id]: { ...s.pages[x.id], ...x } } : s.pages,
  }));
}

export async function createExperiment(title: string, question: string): Promise<Experiment | null> {
  if (!project()) {
    toast("Experiments belong to a project, and this chat has none.");
    return null;
  }
  try {
    const x = await xp<Experiment>("create", { title, question });
    await loadExperiments();
    return x;
  } catch (e) {
    toast(String(e));
    return null;
  }
}

export async function setExperimentStatus(x: Experiment, status: XStatus) {
  if (x.status === status) return;
  replace({ ...x, status });
  try {
    replace(await xp<Experiment>("status", { id: x.id, status }));
  } catch (e) {
    toast(String(e));
  }
  await loadExperiments();
}

export async function editExperiment(id: string, title: string, question: string) {
  try {
    replace(await xp<Experiment>("edit", { id, title, question }));
  } catch (e) {
    toast(String(e));
  }
  await loadExperiments();
}

export async function removeExperiment(id: string) {
  try {
    await xp("remove", { id });
  } catch (e) {
    toast(String(e));
  }
  await loadExperiments();
}

// "7 of 12 runs", "9 runs", "0 runs".
export function runsText(x: Experiment): string {
  const r = x.runs;
  if (r?.total) return `${r.done} of ${r.total} runs`;
  const n = r?.done || 0;
  return `${n} ${n === 1 ? "run" : "runs"}`;
}

// How many chats changed it: "2 chats" (none when only the person did).
export function chatsText(x: Experiment): string {
  const n = x.chats.length;
  return n ? `${n} ${n === 1 ? "chat" : "chats"}` : "";
}
