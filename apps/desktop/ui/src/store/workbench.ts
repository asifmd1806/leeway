// Workbenches in the window: the side panel on the right gets a tab for each workbench the open session uses, next to
// Activity. A tab shows the workbench's starter prompts and its panels. A panel is a command in the workbench folder
// that prints JSON (leeway_core::workbench); the window draws it with one of three views it already has: `list`,
// `markdown` and `structure`. Workbench code never runs in the window.

import { create } from "zustand";
import { invoke } from "@/lib/transport";
import type { Opened, PanelInfo, WorkbenchInfo } from "@/lib/types";
import { onSessionActivity, onSessionOpened, refreshActivity, setActivityOpen, useApp } from "./app";

const TAB_KEY = "leeway-side-tab";
export const SHOW_KEY = "leeway-workbench-show";

interface Wb {
  session: WorkbenchInfo[]; // the open session's workbenches
  opened: Opened | null; // the open session as new_session or resume_session returned it
  tab: string; // "activity" or a workbench's name
  panel: Record<string, string>; // workbench name -> the panel shown in its tab
  data: Record<string, unknown>; // "workbench/panel" -> the panel's last output
  errors: Record<string, string>;
  loading: Record<string, boolean>;
  picked: Record<string, string>; // "workbench/panel" -> the structure shown
}

export const useWb = create<Wb>(() => ({
  session: [],
  opened: null,
  tab: localStorage.getItem(TAB_KEY) || "activity",
  panel: {},
  data: {},
  errors: {},
  loading: {},
  picked: {},
}));

const get = useWb.getState;
const set = useWb.setState;

let gen = 0; // bumped when the session changes, so late answers are dropped
let timer = 0;

export const panelKey = (w: string, p: string) => `${w}/${p}`;
const wbInfo = (name: string) => get().session.find((w) => w.name === name);

export function currentPanel(): { w: WorkbenchInfo; p: PanelInfo } | null {
  const s = get();
  const w = wbInfo(s.tab);
  if (!w || !w.panels.length) return null;
  const id = s.panel[w.name] && w.panels.some((p) => p.id === s.panel[w.name]) ? s.panel[w.name] : w.panels[0].id;
  return { w, p: w.panels.find((p) => p.id === id)! };
}

export function showSideTab(name: string, keep = true) {
  set({ tab: name });
  if (keep) localStorage.setItem(TAB_KEY, name);
  if (name === "activity") void refreshActivity();
  else void refreshPanel();
  schedulePoll();
}

export function choosePanel(workbench: string, panel: string) {
  set((s) => ({ panel: { ...s.panel, [workbench]: panel } }));
  void refreshPanel();
  schedulePoll();
}

export function pickStructure(key: string, name: string) {
  set((s) => ({ picked: { ...s.picked, [key]: name } }));
}

async function opened(o: Opened) {
  gen++;
  const mine = gen;
  set({ opened: o, session: [], data: {}, errors: {}, loading: {}, picked: {} });
  let list: WorkbenchInfo[] = [];
  if ((o.workbenches || []).length) {
    try {
      list = (await invoke<WorkbenchInfo[]>("session_workbenches")) || [];
    } catch {
      list = [];
    }
    if (mine !== gen) return;
  }
  set({ session: list });
  const wanted = localStorage.getItem(SHOW_KEY);
  const saved = localStorage.getItem(TAB_KEY);
  if (wanted && wbInfo(wanted)) {
    // Just installed from Settings: show it.
    localStorage.removeItem(SHOW_KEY);
    set({ tab: wanted });
    if (!useApp.getState().activityOpen) setActivityOpen(true);
  } else if (saved && (saved === "activity" || wbInfo(saved))) {
    set({ tab: saved });
  } else {
    set({ tab: "activity" });
  }
  if (get().tab !== "activity") void refreshPanel();
  schedulePoll();
}

export async function refreshPanel() {
  const cur = currentPanel();
  if (!cur || !useApp.getState().activityOpen) return;
  const key = panelKey(cur.w.name, cur.p.id);
  if (get().loading[key]) return;
  set((s) => ({ loading: { ...s.loading, [key]: true } }));
  const mine = gen;
  try {
    const data = await invoke("workbench_panel", { workbench: cur.w.name, panel: cur.p.id });
    if (mine !== gen) return;
    set((s) => {
      const errors = { ...s.errors };
      delete errors[key];
      return { data: { ...s.data, [key]: data }, errors };
    });
  } catch (e) {
    if (mine !== gen) return;
    set((s) => ({ errors: { ...s.errors, [key]: String(e) } }));
  } finally {
    if (mine === gen)
      set((s) => {
        const loading = { ...s.loading };
        delete loading[key];
        return { loading };
      });
  }
}

// A panel with poll_s is run again every few seconds while the agent works, so a job queue moves as jobs do.
function schedulePoll() {
  clearInterval(timer);
  timer = 0;
  const cur = currentPanel();
  const app = useApp.getState();
  if (!cur || !app.activityOpen || !app.busy || !cur.p.poll_s) return;
  timer = window.setInterval(() => {
    const a = useApp.getState();
    if (!a.busy || !a.activityOpen) return schedulePoll();
    void refreshPanel();
  }, Math.max(1, cur.p.poll_s) * 1000);
}

let started = false;
export function startWorkbenches() {
  if (started) return;
  started = true;
  onSessionOpened((o) => void opened(o));
  onSessionActivity((kind) => {
    if (!useApp.getState().activityOpen || get().tab === "activity") return;
    if (kind === "tool_end" || kind === "idle") void refreshPanel();
    schedulePoll();
  });
  // The side panel opening runs a workbench tab's panel again.
  useApp.subscribe((s, prev) => {
    if (s.activityOpen === prev.activityOpen) return;
    if (s.activityOpen && get().tab !== "activity") void refreshPanel();
    schedulePoll();
  });
}
