import { workspaceScope, workspaceKey } from "@/lib/workspace";
// The Research workbench's experiments (the backend's `experiments` command; docs/workbenches.md#research): pages of
// canvas blocks with a status, kept with the open session's project so every chat in it shares them. The list is
// read when the Experiments view or an experiment's tab shows, after each of the agent's tool calls (it may have
// changed one) and after each change made here. An experiment's page is read again whenever its version changes.
import { create } from "zustand";
import { invoke } from "@/lib/transport";
import type { CanvasBlock } from "@/components/side/Canvas";
import { useApp } from "@/store/app/state";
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

const project = () => workspaceKey(useApp.getState());

const xp = <T>(action: string, args: Record<string, unknown> = {}) =>
  invoke<T>("experiments", { action, args: { ...args, ...(workspaceScope(useApp.getState()) ?? {}) } });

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
  const owner = project();
  try {
    const p = await xp<ExperimentPage>("get", { id });
    if (project() === owner) useXp.setState((s) => ({ pages: { ...s.pages, [id]: p } }));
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
  const owner = project();
  if (!owner) {
    toast("Experiments belong to a project, and this chat has none.");
    return null;
  }
  try {
    const x = await xp<Experiment>("create", { title, question });
    if (project() !== owner) return null;
    await loadExperiments();
    return project() === owner ? x : null;
  } catch (e) {
    toast(String(e));
    return null;
  }
}

export async function setExperimentStatus(x: Experiment, status: XStatus) {
  if (x.status === status) return;
  const owner = project();
  replace({ ...x, status });
  try {
    const result = await xp<Experiment>("status", { id: x.id, status });
    if (project() === owner) replace(result);
  } catch (e) {
    toast(String(e));
  }
  if (project() === owner) await loadExperiments();
}

export async function editExperiment(id: string, title: string, question: string) {
  const owner = project();
  try {
    const result = await xp<Experiment>("edit", { id, title, question });
    if (project() === owner) replace(result);
  } catch (e) {
    toast(String(e));
  }
  if (project() === owner) await loadExperiments();
}

export async function removeExperiment(id: string) {
  const owner = project();
  try {
    await xp("remove", { id });
  } catch (e) {
    toast(String(e));
  }
  if (project() === owner) await loadExperiments();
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

useApp.subscribe((next, previous) => {
  const owner = workspaceKey(next);
  if (owner === workspaceKey(previous)) return;
  gen++;
  useXp.setState({ project: owner, list: null, pages: {}, error: null });
});
