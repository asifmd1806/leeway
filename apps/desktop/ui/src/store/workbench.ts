// The side panel on the right of a session shows views as tabs in its bar. The person opens a view from the + menu in
// the bar or from the strip of icons down the panel's right edge. Every session has the app's own three, Files,
// Artifacts and Terminal, always on the right; a session in a project with a workbench also has that workbench's views
// (Dev: Git, Tests). Each workbench view has a side: the workbench says which (`side` on its panel) and Settings >
// Workbenches can move it. A view on the left has an icon on the rail and shows in the left column in place of the
// list of conversations (`left`); a view on the right opens as a tab in the side panel. A
// session has one workbench at most: its project picks it, and a chat with no project has none. Most views open once;
// terminals, open files, file diffs and artifacts open as many tabs as the person wants. The backend fills a
// workbench's panel (`workbench_panel`, see the leeway-workbench crate) and the window draws it with one of the views
// it has: `list`, `markdown` and `structure`. Four views are the app's own and run nothing in the workbench: `files`
// (store/files.ts) browses the session's files, `artifacts` (store/artifacts.ts) lists what the agent kept, `terminal`
// (store/terminal.ts) opens terminals, and `review` (store/compare.ts) is the Git view a workbench can name. Workbench
// code never runs in the window.

import { create } from "zustand";
import { invoke } from "@/lib/transport";
import type { Artifact, Opened, PanelInfo, PanelPrefs, TerminalInfo, WorkbenchInfo } from "@/lib/types";
import { useArt } from "./artifacts";
import { onSessionActivity, onSessionOpened, setRightPanel, showPage, useApp } from "./app";
import { refreshReview } from "./compare";
import { closeDoc, openFile, useFiles, type Doc } from "./files";
import { closeTerminal, openTerminal, useTerm } from "./terminal";
import { toast } from "./toast";

const TABS_KEY = "leeway-panel-tabs";
export const SHOW_KEY = "leeway-workbench-show";

// A tab's id says what it shows:
//   p:WORKBENCH/PANEL  one of a workbench's panels (p:WORKBENCH/* for a workbench whose layout is `stack`)
//   f:ROOT:PATH        an open file, by its key in store/files.ts
//   v:ROOT:PATH        an open Markdown file's preview, in a tab of its own (Settings > Workbenches > Markdown preview)
//   t:ID               a terminal
//   d:PATH             one file's diff in the Git view's comparison
//   a:ID               one of the session's artifacts, or of the project's other chats (store/artifacts.ts)
interface Wb {
  session: WorkbenchInfo[]; // the open session's workbench (one at most)
  opened: Opened | null; // the open session as new_session or resume_session returned it
  order: string[]; // the tabs, in the order they were opened
  active: string | null; // the tab shown
  left: string | null; // the view on the left shown in place of the conversations (its ViewKind id), if any
  data: Record<string, unknown>; // "workbench/panel" -> the panel's last output
  errors: Record<string, string>;
  loading: Record<string, boolean>;
  picked: Record<string, string>; // "workbench/panel" -> the structure shown
}

function saved(): { order: string[]; active: string | null; left: string | null } {
  try {
    const v = JSON.parse(localStorage.getItem(TABS_KEY) || "{}");
    return {
      order: Array.isArray(v.order) ? v.order.filter((x: unknown) => typeof x === "string") : [],
      active: typeof v.active === "string" ? v.active : null,
      left: typeof v.left === "string" ? v.left : null,
    };
  } catch {
    return { order: [], active: null, left: null };
  }
}

export const useWb = create<Wb>(() => ({
  session: [],
  opened: null,
  ...saved(),
  data: {},
  errors: {},
  loading: {},
  picked: {},
}));

const get = useWb.getState;
const set = useWb.setState;

// Panel, diff and artifact tabs are kept for the next session and a reload (an artifact tab shows only in the session
// that has it); files and terminals come back from their stores.
function keep() {
  const { order, active, left } = get();
  localStorage.setItem(TABS_KEY, JSON.stringify({ order: order.filter((t) => t.startsWith("p:") || t.startsWith("d:") || t.startsWith("a:")), active, left }));
}

let gen = 0; // bumped when the session changes, so late answers are dropped
let timer = 0;

export const panelKey = (w: string, p: string) => `${w}/${p}`;
const wbInfo = (name: string) => get().session.find((w) => w.name === name);

// ---- what can be opened ------------------------------------------------------------------------------------------

// A view the + menu and the icon strip offer: a workbench's panel, or a stacked workbench as one view.
export interface ViewKind {
  id: string; // the tab id it opens (for a terminal, "p:WORKBENCH/PANEL"; each terminal gets its own tab)
  workbench: WorkbenchInfo;
  panel: PanelInfo | null; // null: the whole stacked workbench
  title: string;
  view: string;
  side: "left" | "right";
}

type Sides = PanelPrefs["sides"];

// The panels the person moved in Settings > Workbenches, as saved.
export const savedSides = (): Sides => useApp.getState().info?.settings?.panels?.sides || {};
// The same, kept current in a component.
export const useSides = (): Sides | undefined => useApp((s) => s.info?.settings?.panels?.sides);

// Where a workbench's panel shows: where the person put it, else where its workbench does.
export function sideOf(w: WorkbenchInfo, p: PanelInfo, sides: Sides = savedSides()): "left" | "right" {
  const moved = sides[w.name]?.[p.id];
  return moved === "left" || moved === "right" ? moved : p.side === "left" ? "left" : "right";
}

// The app's own views, in every session's panel: they belong to no workbench (name "" is never a workbench's).
export const APP_BENCH: WorkbenchInfo = {
  name: "",
  title: "Leeway",
  panels: [
    { id: "files", title: "Files", view: "files" },
    { id: "artifacts", title: "Artifacts", view: "artifacts" },
    { id: "terminal", title: "Terminal", view: "terminal" },
  ],
};
const appKinds: ViewKind[] = APP_BENCH.panels.map((p) => ({ id: `p:/${p.id}`, workbench: APP_BENCH, panel: p, title: p.title, view: p.view, side: "right" }));

// Every view a session has: the app's Files, Artifacts and Terminal, then its workbench's views, each with its side.
export function viewKinds(session: WorkbenchInfo[], sides: Sides = savedSides()): ViewKind[] {
  return [...appKinds, ...benchKinds(session, sides)];
}

// The views the side panel on the right offers.
export const rightKinds = (session: WorkbenchInfo[], sides?: Sides) => viewKinds(session, sides).filter((k) => k.side === "right");
// The views on the left: icons on the rail, each shown in place of the conversations.
export const leftKinds = (session: WorkbenchInfo[], sides?: Sides) => viewKinds(session, sides).filter((k) => k.side === "left");

// A stacked workbench is one view, on the left when its first panel is.
function benchKinds(session: WorkbenchInfo[], sides: Sides): ViewKind[] {
  return session.flatMap((w): ViewKind[] =>
    w.layout === "stack"
      ? w.panels.length
        ? [{ id: `p:${w.name}/*`, workbench: w, panel: null, title: w.title, view: "stack", side: sideOf(w, w.panels[0], sides) }]
        : []
      : w.panels.map((p) => ({ id: `p:${w.name}/${p.id}`, workbench: w, panel: p, title: p.title, view: p.view, side: sideOf(w, p, sides) })),
  );
}

// A view's name with its workbench's, for a tip: "Dev: Git". The app's own views (Files, Terminal) go by their name.
export function viewTip(k: ViewKind, title = k.title): string {
  return !k.workbench.name || k.workbench.title === title ? title : `${k.workbench.title}: ${title}`;
}

// ---- the tabs ----------------------------------------------------------------------------------------------------

export type Tab =
  | { id: string; kind: "panel"; view: ViewKind }
  | { id: string; kind: "file"; doc: Doc }
  | { id: string; kind: "preview"; doc: Doc }
  | { id: string; kind: "terminal"; term: TerminalInfo }
  | { id: string; kind: "diff"; path: string }
  | { id: string; kind: "artifact"; art: Artifact };

// The tabs as they stand: the ones opened that still exist, then any file or terminal opened some other way (a
// terminal the backend still had after a reload).
// A view that is on the left has no tab here; Git on the left still opens each file's diff here.
export function tabsOf(order: string[], session: WorkbenchInfo[], docs: Doc[], terms: TerminalInfo[], arts: Artifact[], sides: Sides = savedSides()): Tab[] {
  const all = viewKinds(session, sides);
  const kinds = new Map(all.filter((k) => k.view !== "terminal" && k.side === "right").map((k) => [k.id, k]));
  const docMap = new Map(docs.map((d) => [`f:${d.key}`, d]));
  const termMap = new Map(terms.map((t) => [`t:${t.id}`, t]));
  const artMap = new Map(arts.map((a) => [`a:${a.id}`, a]));
  const git = all.some((k) => k.view === "review");
  const out: Tab[] = [];
  const seen = new Set<string>();
  const add = (id: string) => {
    if (seen.has(id)) return;
    const view = kinds.get(id);
    const doc = docMap.get(id);
    const shown = id.startsWith("v:") ? docMap.get(`f:${id.slice(2)}`) : undefined;
    const term = termMap.get(id);
    const art = artMap.get(id);
    if (view) out.push({ id, kind: "panel", view });
    else if (doc) out.push({ id, kind: "file", doc });
    else if (shown) out.push({ id, kind: "preview", doc: shown });
    else if (term) out.push({ id, kind: "terminal", term });
    else if (art) out.push({ id, kind: "artifact", art });
    else if (id.startsWith("d:") && git) out.push({ id, kind: "diff", path: id.slice(2) });
    else return;
    seen.add(id);
  };
  order.forEach(add);
  docMap.forEach((_, id) => add(id));
  termMap.forEach((_, id) => add(id));
  return out;
}

// The tabs and the one shown, kept current as files and terminals open and close.
export function usePanelTabs(): { tabs: Tab[]; active: Tab | null } {
  const order = useWb((s) => s.order);
  const session = useWb((s) => s.session);
  const activeId = useWb((s) => s.active);
  const docs = useFiles((s) => s.docs);
  const terms = useTerm((s) => s.list);
  const own = useArt((s) => s.list);
  const others = useArt((s) => s.others);
  const sides = useSides();
  const tabs = tabsOf(order, session, docs, terms, [...own, ...others], sides || {});
  return { tabs, active: tabs.find((t) => t.id === activeId) || tabs[tabs.length - 1] || null };
}

function currentTabs() {
  const a = useArt.getState();
  return tabsOf(get().order, get().session, useFiles.getState().docs, useTerm.getState().list, [...a.list, ...a.others]);
}

function activeTab(): Tab | null {
  const tabs = currentTabs();
  return tabs.find((t) => t.id === get().active) || tabs[tabs.length - 1] || null;
}

// Shows a tab, adding it after the others when it is new.
export function showTab(id: string) {
  set((s) => ({ order: s.order.includes(id) ? s.order : [...s.order, id], active: id }));
  keep();
  if (id.startsWith("f:")) useFiles.setState({ active: id.slice(2) });
  const app = useApp.getState();
  if (app.page) showPage(null);
  if (app.right !== "workbench") setRightPanel("workbench");
  void refreshPanels();
  schedulePoll();
}

export async function closeTab(id: string) {
  const tabs = currentTabs();
  const i = tabs.findIndex((t) => t.id === id);
  if (id.startsWith("f:")) await closeDoc(id.slice(2));
  else if (id.startsWith("t:")) await closeTerminal(Number(id.slice(2)));
  // A file with unsaved changes asks first; it stays open when the person says no.
  if (id.startsWith("f:") && useFiles.getState().docs.some((d) => `f:${d.key}` === id)) return;
  set((s) => {
    const order = s.order.filter((t) => t !== id);
    if (s.active !== id) return { order };
    const rest = tabs.filter((t) => t.id !== id);
    return { order, active: (rest[Math.min(i, rest.length - 1)] || rest[i - 1])?.id ?? null };
  });
  keep();
  void refreshPanels();
  schedulePoll();
}

// Opens a view from the + menu, the icon strip or the rail. A terminal view opens a new terminal each time from the
// menu (`fresh`); from the strip it shows the last terminal, or opens one when there is none. A view on the left shows
// in the left column.
export async function openView(kind: ViewKind, fresh = false) {
  if (kind.view === "terminal") return openTerminalTab(fresh);
  if (kind.side === "left") return showLeft(kind.id);
  showTab(kind.id);
}

// ---- the view on the left ----------------------------------------------------------------------------------------

// The view on the left that is showing, if one is: it shows beside the chat while the left column is open.
export function leftView(): ViewKind | null {
  const id = get().left;
  return (id && leftKinds(get().session).find((k) => k.id === id)) || null;
}

const leftShown = () => {
  const a = useApp.getState();
  return !a.page && a.sidebarOpen && !!leftView();
};

// Shows a view on the left, in place of the list of conversations.
export function showLeft(id: string) {
  set({ left: id });
  keep();
  const app = useApp.getState();
  if (app.page) showPage(null);
  if (!app.sidebarOpen) useApp.setState({ sidebarOpen: true });
  void refreshPanels();
  schedulePoll();
}

// Back to the list of conversations on the left.
export function closeLeft() {
  if (!get().left) return;
  set({ left: null });
  keep();
  schedulePoll();
}

// Opens a file in a tab of its own (the Files view is the browser; each file it opens gets a tab).
export async function openFileTab(root: number, path: string) {
  await openFile(root, path);
  const doc = useFiles.getState().docs.find((d) => d.root === root && d.path === path);
  if (doc) showTab(`f:${doc.key}`);
}

// Opens an open Markdown file's preview in a tab of its own.
export function openPreviewTab(key: string) {
  showTab(`v:${key}`);
}

// Opens one of the session's artifacts, or one of the project's other chats', in a tab of its own.
export function openArtifactTab(id: string) {
  showTab(`a:${id}`);
}

// Opens one file's diff, in the Git view's current comparison, in a tab of its own.
export function openDiffTab(path: string) {
  showTab(`d:${path}`);
}

// Every open session has terminals: they are the app's own, with or without a workbench.
export const hasTerminals = (s: Wb) => !!s.opened;

// Shows a terminal: a new one with `fresh`, else the last one opened (or a new one when there is none).
export async function openTerminalTab(fresh = false) {
  if (!hasTerminals(get())) {
    toast("Open a session to use its terminals.", 6000);
    return;
  }
  const list = useTerm.getState().list;
  if (!fresh && list.length) {
    const open = currentTabs().filter((t) => t.kind === "terminal");
    return showTab(open.find((t) => t.id === get().active)?.id || open[open.length - 1]?.id || `t:${list[list.length - 1].id}`);
  }
  const t = await openTerminal(useApp.getState().projectId);
  if (t) showTab(`t:${t.id}`);
}

// Ctrl+`: a terminal, or, pressed on one, the panel hidden.
export function toggleTerminalTab() {
  const app = useApp.getState();
  if (!app.page && app.right === "workbench" && activeTab()?.kind === "terminal") return setRightPanel(null);
  void openTerminalTab();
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
  const w = wanted ? wbInfo(wanted) : null;
  if (w) {
    // Just installed from Settings: show its first view.
    localStorage.removeItem(SHOW_KEY);
    const first = viewKinds([w]).find((k) => k.workbench.name === w.name);
    if (first) void openView(first);
    else if (useApp.getState().right !== "workbench") setRightPanel("workbench");
  }
  // A tab of a workbench this session doesn't have stays saved for the next session that has it.
  void refreshPanels();
  schedulePoll();
}

const panelShown = () => useApp.getState().right === "workbench";

// Views the app fills itself, from its own commands (`ViewKind::app_drawn` in the leeway-workbench crate): the
// backend has nothing to run for their panels.
export const APP_VIEWS = ["files", "artifacts", "review", "terminal"];

// The workbench panels a view draws: one, or every panel of a stacked workbench.
const panelsOf = (k: ViewKind): { w: WorkbenchInfo; panels: PanelInfo[] } => ({ w: k.workbench, panels: k.panel ? [k.panel] : k.workbench.panels });

// The workbench panels on screen: the shown tab's, when the side panel is open, and the view on the left's.
function shownPanels(): { w: WorkbenchInfo; panels: PanelInfo[] }[] {
  const out = [];
  const t = panelShown() ? activeTab() : null;
  if (t?.kind === "panel") out.push(panelsOf(t.view));
  const l = leftShown() ? leftView() : null;
  if (l) out.push(panelsOf(l));
  return out;
}

// Runs the panels on screen again.
export async function refreshPanels() {
  const diff = panelShown() && activeTab()?.kind === "diff";
  const shown = shownPanels();
  const review = diff || shown.some((c) => c.panels.some((p) => p.view === "review"));
  await Promise.all([
    review ? refreshReview() : undefined,
    ...shown.flatMap((cur) => cur.panels.map((p) => (APP_VIEWS.includes(p.view) ? undefined : runPanel(cur.w.name, p.id)))),
  ]);
}

// Runs the view on the left again (its Refresh button).
export async function refreshLeft() {
  const l = leftView();
  if (!l) return;
  const cur = panelsOf(l);
  await Promise.all(cur.panels.map((p) => (p.view === "review" ? refreshReview() : APP_VIEWS.includes(p.view) ? undefined : runPanel(cur.w.name, p.id))));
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
  const app = useApp.getState();
  const polls = shownPanels()
    .flatMap((c) => c.panels)
    .map((p) => p.poll_s || 0)
    .filter((n) => n > 0);
  if (!app.busy || !polls.length) return;
  timer = window.setInterval(() => {
    if (!useApp.getState().busy || !shownPanels().length) return schedulePoll();
    void refreshPanels();
  }, Math.max(1, Math.min(...polls)) * 1000);
}

let started = false;
export function startWorkbenches() {
  if (started) return;
  started = true;
  onSessionOpened((o) => void opened(o));
  onSessionActivity((kind) => {
    if (!panelShown() && !leftShown()) return;
    if (kind === "tool_end" || kind === "idle") void refreshPanels();
    schedulePoll();
  });
  // The side panel opening, the left column coming back or a panel moving to the other side runs the panels again.
  useApp.subscribe((s, prev) => {
    const moved = s.info?.settings?.panels?.sides !== prev.info?.settings?.panels?.sides;
    if (s.right === prev.right && s.sidebarOpen === prev.sidebarOpen && s.page === prev.page && !moved) return;
    if (s.right !== prev.right && s.right !== "workbench" && !moved) return schedulePoll();
    void refreshPanels();
    schedulePoll();
  });
}
