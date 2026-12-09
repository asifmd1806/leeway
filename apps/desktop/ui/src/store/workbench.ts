// Workbenches in the window: the workbench panel on the right of a session shows the views of one of the session's
// workbenches at a time, laid out as the workbench asks (`layout`: tabs or stacked), with a switcher when the session
// has several. A panel is a command in the workbench folder that prints JSON (leeway_core::workbench); the window
// draws it with one of the views it already has: `list`, `markdown` and `structure`. The `files` view is the app's own
// (store/files.ts): it lists and edits the session's files and runs no command. The `review`
// view is the app's own too (store/compare.ts): it reads the repository through the backend. Workbench code never
// runs in
// the window. The workbenches' starter prompts show in a new session's empty chat.

import { create } from "zustand";
import { invoke } from "@/lib/transport";
import type { Opened, PanelInfo, WorkbenchInfo } from "@/lib/types";
import { onSessionActivity, onSessionOpened, setRightPanel, useApp } from "./app";
import { refreshReview } from "./compare";

const CURRENT_KEY = "leeway-workbench";
const OLD_TAB_KEY = "leeway-side-tab"; // before the split: "activity" or a workbench's name
export const SHOW_KEY = "leeway-workbench-show";

interface Wb {
  session: WorkbenchInfo[]; // the open session's workbenches
  opened: Opened | null; // the open session as new_session or resume_session returned it
  current: string; // the workbench shown in the panel
  panel: Record<string, string>; // workbench name -> the panel shown in its tab
  data: Record<string, unknown>; // "workbench/panel" -> the panel's last output
  errors: Record<string, string>;
  loading: Record<string, boolean>;
  picked: Record<string, string>; // "workbench/panel" -> the structure shown
}

export const useWb = create<Wb>(() => ({
  session: [],
  opened: null,
  current: localStorage.getItem(CURRENT_KEY) || localStorage.getItem(OLD_TAB_KEY) || "",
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

// The workbench the panel shows: the one picked, or the session's first.
export function currentWorkbench(): WorkbenchInfo | null {
  const s = get();
  return wbInfo(s.current) || s.session[0] || null;
}

// The panels on screen: every panel of a stacked workbench, or the chosen tab's.
export function shownPanels(): { w: WorkbenchInfo; panels: PanelInfo[] } | null {
  const w = currentWorkbench();
  if (!w || !w.panels.length) return null;
  if (w.layout === "stack") return { w, panels: w.panels };
  const picked = get().panel[w.name];
  const p = w.panels.find((x) => x.id === picked) || w.panels[0];
  return { w, panels: [p] };
}

export function showWorkbench(name: string, keep = true) {
  set({ current: name });
  if (keep) localStorage.setItem(CURRENT_KEY, name);
  void refreshPanels();
  schedulePoll();
}

export function choosePanel(workbench: string, panel: string) {
  set((s) => ({ panel: { ...s.panel, [workbench]: panel } }));
  void refreshPanels();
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
  if (wanted && wbInfo(wanted)) {
    // Just installed from Settings: show it.
    localStorage.removeItem(SHOW_KEY);
    set({ current: wanted });
    if (useApp.getState().right !== "workbench") setRightPanel("workbench");
  }
  // A session with no workbench shows no workbench panel; the choice stays for the next session that has one.
  void refreshPanels();
  schedulePoll();
}

const panelShown = () => useApp.getState().right === "workbench";

// Views the app fills itself, from its own commands (`APP_VIEWS` in leeway_core::workbench): their panels have no
// command to run.
export const APP_VIEWS = ["files", "review"];

// Runs the panels on screen again.
export async function refreshPanels() {
  const cur = shownPanels();
  if (!cur || !panelShown()) return;
  await Promise.all(
    cur.panels.map((p) => {
      if (p.view === "review") return refreshReview();
      return APP_VIEWS.includes(p.view) ? undefined : runPanel(cur.w.name, p.id);
    }),
  );
}

async function runPanel(workbench: string, panel: string) {
  const key = panelKey(workbench, panel);
  if (get().loading[key]) return;
  set((s) => ({ loading: { ...s.loading, [key]: true } }));
  const mine = gen;
  try {
    const data = await invoke("workbench_panel", { workbench, panel });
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

// A panel with poll_s is run again every few seconds while the agent works, so a job queue moves as jobs do. With
// several panels on screen, the shortest poll_s sets the pace.
function schedulePoll() {
  clearInterval(timer);
  timer = 0;
  const cur = shownPanels();
  const app = useApp.getState();
  const polls = (cur?.panels || []).map((p) => p.poll_s || 0).filter((n) => n > 0);
  if (!cur || !panelShown() || !app.busy || !polls.length) return;
  timer = window.setInterval(() => {
    if (!useApp.getState().busy || !panelShown()) return schedulePoll();
    void refreshPanels();
  }, Math.max(1, Math.min(...polls)) * 1000);
}

let started = false;
export function startWorkbenches() {
  if (started) return;
  started = true;
  onSessionOpened((o) => void opened(o));
  onSessionActivity((kind) => {
    if (!panelShown()) return;
    if (kind === "tool_end" || kind === "idle") void refreshPanels();
    schedulePoll();
  });
  // The workbench panel opening runs its panels again.
  useApp.subscribe((s, prev) => {
    if (s.right === prev.right) return;
    if (s.right === "workbench") void refreshPanels();
    schedulePoll();
  });
}
