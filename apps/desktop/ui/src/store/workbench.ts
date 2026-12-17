// The side panel on the right of a session shows views as tabs in its bar. The person opens a view from the + menu in
// the bar or from the strip of icons down the panel's right edge. Every session has the app's own three, Files,
// Artifacts and Terminal; a session in a project with a workbench also has that workbench's views (Dev: Git, Tests). A
// session has one workbench at most: its project picks it, and a chat with no project has none. Most views open once;
// terminals, open files, file diffs and artifacts open as many tabs as the person wants. The backend fills a
// workbench's panel (`workbench_panel`, see the leeway-workbench crate) and the window draws it with one of the views
// it has: `list`, `markdown` and `structure`. Six views are the app's own and run nothing in the workbench: `files`
// (store/files.ts) browses the session's files, `artifacts` (store/artifacts.ts) lists what the agent kept, `terminal`
// (store/terminal.ts) opens terminals, `review` (store/compare.ts) is the Changes view a workbench can name, and
// `library` (store/library.ts) and `experiments` (store/experiments.ts) are the paper library and the project's
// experiments Research names, and `engagement`, `assessments` and `reports` (store/security.ts) are the project's
// targets, scope and rules, the assessments and findings made on them, and the reports that pull them in, and `vulns`
// the vulnerability database every security project shares, that Security names. Workbench code never runs in the
// window.

import { create } from "zustand";
import { forget, load, save, type Kept } from "@/lib/persisted";
import { invoke } from "@/lib/transport";
import type { Artifact, BrowserTab, Opened, PanelInfo, TerminalInfo, WorkbenchInfo } from "@/lib/types";
import { useArt } from "./artifacts";
import { closeBrowser, onBrowserOpened, openBrowser, useBrowser, WAITING_TAB } from "./browser";
import { loadExperiments, useXp, type Experiment } from "./experiments";
import { loadAssessments, loadEngagement, loadReports, loadVulnStatus } from "./security";
import { loadEdits, loadExports, loadMedia, showEdit } from "./studio";
import { loadLibrary, useLib, type Paper } from "./library";
import { onSessionActivity, onSessionOpened, openBot, setRightPanel, showPage, useApp, type BotView } from "./app";
import { refreshReview } from "./compare";
import { closeDoc, loadRoots, locateFile, openFile, useFiles, type Doc } from "./files";
import { closeTerminal, openTerminal, useTerm } from "./terminal";
import { toast } from "./toast";

interface Tabs {
  order: string[];
  active: string | null;
}
const TABS: Kept<Tabs> = {
  key: "leeway-panel-tabs",
  fallback: { order: [], active: null },
  read: (raw) => {
    const v = (raw && typeof raw === "object" ? raw : {}) as Partial<Record<keyof Tabs, unknown>>;
    return { order: Array.isArray(v.order) ? v.order.filter((x: unknown): x is string => typeof x === "string") : [], active: typeof v.active === "string" ? v.active : null };
  },
};
// A workbench just installed from Settings, whose first view shows when its session starts again. Plain text before
// values had versions.
const SHOW: Kept<string | null> = { key: "leeway-workbench-show", fallback: null, read: (raw) => (typeof raw === "string" && raw ? raw : null) };

export function showAfterInstall(name: string) {
  save(SHOW, name);
}

// A tab's id says what it shows:
//   p:WORKBENCH/PANEL  one of a workbench's panels (p:WORKBENCH/* for a workbench whose layout is `stack`)
//   f:ROOT:PATH        an open file, by its key in store/files.ts
//   v:ROOT:PATH        an open Markdown file's preview, in a tab of its own (Settings > Workbenches > Markdown preview)
//   t:ID               a terminal
//   d:PATH             one file's diff in the Changes view's comparison
//   l:ID               a paper from the library
//   x:ID               one of the project's experiments
//   a:ID               one of the session's artifacts, or of the project's other chats (store/artifacts.ts)
//   b:ID               a browser tab (store/browser.ts); b:new is a new one waiting for Chrome
interface Wb {
  session: WorkbenchInfo[]; // the open session's workbench (one at most)
  opened: Opened | null; // the open session as new_session or resume_session returned it
  order: string[]; // the tabs, in the order they were opened
  active: string | null; // the tab shown
  data: Record<string, unknown>; // "workbench/panel" -> the panel's last output
  errors: Record<string, string>;
  loading: Record<string, boolean>;
  picked: Record<string, string>; // "workbench/panel" -> the structure shown
  botTasks: BotView; // which of a bot's tasks its Tasks tab shows
}

const saved = (): Tabs => load(TABS);

export const useWb = create<Wb>(() => ({
  session: [],
  opened: null,
  ...saved(),
  data: {},
  errors: {},
  loading: {},
  picked: {},
  botTasks: "all",
}));

const get = useWb.getState;
const set = useWb.setState;

// Panel, diff and artifact tabs are kept for the next session and a reload (an artifact tab shows only in the session
// that has it); files and terminals come back from their stores.
function keep() {
  const { order, active } = get();
  save(TABS, { order: order.filter((t) => t.startsWith("p:") || t.startsWith("d:") || t.startsWith("a:")), active });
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
}

// The app's own views, in every session's panel: they belong to no workbench (name "" is never a workbench's).
export const APP_BENCH: WorkbenchInfo = {
  name: "",
  title: "Leeway",
  panels: [
    { id: "bot-tasks", title: "Tasks", view: "bot-tasks" },
    { id: "bot-routines", title: "Routines", view: "bot-routines" },
    { id: "bot-memory", title: "Memory", view: "bot-memory" },
    { id: "bot-artifacts", title: "Artifacts", view: "bot-artifacts" },
    { id: "files", title: "Files", view: "files" },
    { id: "artifacts", title: "Artifacts", view: "artifacts" },
    { id: "terminal", title: "Terminal", view: "terminal" },
    { id: "schedules", title: "Scheduled tasks", view: "schedules" },
    { id: "browser", title: "Browser", view: "browser" },
  ],
};
const appKinds: ViewKind[] = APP_BENCH.panels.map((p) => ({ id: `p:/${p.id}`, workbench: APP_BENCH, panel: p, title: p.title, view: p.view }));

// What a session's panel offers: the app's Files, Artifacts, Terminal and (in a project's chat) Scheduled tasks and
// Browser, then its workbench's views. A bot's chat has the bot's tasks, grouped by where they stand, and its routines,
// memory and artifacts, then Files, Terminal and Browser.
const BOT_ORDER = ["bot-tasks", "bot-routines", "bot-memory", "bot-artifacts", "files", "terminal", "browser"];
// The bot's views its chat's header opens, one button each; the + menu and the icon strip leave them out.
export const BOT_HEADER_VIEWS = ["bot-routines", "bot-memory", "bot-artifacts"];
const isBotView = (view: string) => view.startsWith("bot-");
// Whether a chat is a bot's: the bot's own chat, or a chat of the bot's project.
export const isBotChat = (session: string | null | undefined, project: string | null | undefined) =>
  useApp.getState().bots.some((b) => (!!session && b.chat === session) || (!!project && b.id === project));
export function viewKinds(session: WorkbenchInfo[]): ViewKind[] {
  const app = useApp.getState();
  const inProject = !!app.projectId;
  const bot = isBotChat(app.sessionId, app.projectId);
  const browser = !!useBrowser.getState().owner && useBrowser.getState().enabled;
  const shown = appKinds.filter((k) => (bot || !isBotView(k.view)) && (inProject || k.view !== "schedules") && (browser || k.view !== "browser"));
  if (!bot) return [...shown, ...benchKinds(session)];
  const ordered = shown.filter((k) => BOT_ORDER.includes(k.view)).sort((a, b) => BOT_ORDER.indexOf(a.view) - BOT_ORDER.indexOf(b.view));
  return [...ordered, ...benchKinds(session)];
}

function benchKinds(session: WorkbenchInfo[]): ViewKind[] {
  return session.flatMap((w): ViewKind[] =>
    w.layout === "stack"
      ? w.panels.length
        ? [{ id: `p:${w.name}/*`, workbench: w, panel: null, title: w.title, view: "stack" }]
        : []
      : w.panels.map((p) => ({ id: `p:${w.name}/${p.id}`, workbench: w, panel: p, title: p.title, view: p.view })),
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
  | { id: string; kind: "artifact"; art: Artifact }
  | { id: string; kind: "browser"; tab: BrowserTab | null } // null: waiting for Chrome
  | { id: string; kind: "paper"; paper: Paper }
  | { id: string; kind: "experiment"; exp: Experiment }
  | { id: string; kind: "chat"; session: string }; // another conversation: a thread, or another chat of the project

// The tabs as they stand: the ones opened that still exist, then any file or terminal opened some other way (a
// terminal the backend still had after a reload).
export function tabsOf(order: string[], session: WorkbenchInfo[], docs: Doc[], terms: TerminalInfo[], arts: Artifact[], pages: BrowserTab[] = [], waiting = false, papers: Paper[] = [], exps: Experiment[] = []): Tab[] {
  const kinds = new Map(viewKinds(session).filter((k) => k.view !== "terminal" && k.view !== "browser").map((k) => [k.id, k]));
  const pageMap = new Map(pages.map((t) => [`b:${t.id}`, t]));
  const docMap = new Map(docs.filter((d) => d.tab).map((d) => [`f:${d.key}`, d]));
  const allDocs = new Map(docs.map((d) => [d.key, d]));
  const termMap = new Map(terms.map((t) => [`t:${t.id}`, t]));
  const artMap = new Map(arts.map((a) => [`a:${a.id}`, a]));
  const paperMap = new Map(papers.map((p) => [`l:${p.id}`, p]));
  const expMap = new Map(exps.map((x) => [`x:${x.id}`, x]));
  const git = [...kinds.values()].some((k) => k.view === "review");
  const out: Tab[] = [];
  const seen = new Set<string>();
  const add = (id: string) => {
    if (seen.has(id)) return;
    const view = kinds.get(id);
    const doc = docMap.get(id);
    const shown = id.startsWith("v:") ? allDocs.get(id.slice(2)) : undefined;
    const term = termMap.get(id);
    const art = artMap.get(id);
    const paper = paperMap.get(id);
    const exp = expMap.get(id);
    const page = pageMap.get(id);
    if (page) out.push({ id, kind: "browser", tab: page });
    else if (id === WAITING_TAB && waiting) out.push({ id, kind: "browser", tab: null });
    else if (view) out.push({ id, kind: "panel", view });
    else if (doc) out.push({ id, kind: "file", doc });
    else if (shown) out.push({ id, kind: "preview", doc: shown });
    else if (term) out.push({ id, kind: "terminal", term });
    else if (art) out.push({ id, kind: "artifact", art });
    else if (paper) out.push({ id, kind: "paper", paper });
    else if (exp) out.push({ id, kind: "experiment", exp });
    else if (id.startsWith("d:") && git) out.push({ id, kind: "diff", path: id.slice(2) });
    else if (id.startsWith("c:")) out.push({ id, kind: "chat", session: id.slice(2) });
    else return;
    seen.add(id);
  };
  // A bot's chat always has its tasks, first.
  if (kinds.has(BOT_TASKS)) add(BOT_TASKS);
  order.forEach(add);
  docMap.forEach((_, id) => add(id));
  termMap.forEach((_, id) => add(id));
  pageMap.forEach((_, id) => add(id));
  if (waiting) add(WAITING_TAB);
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
  const pages = useBrowser((s) => s.list);
  const waiting = useBrowser((s) => s.waiting);
  const papers = useLib((s) => s.papers);
  const exps = useXp((s) => s.list);
  useApp((s) => s.projectId); // a bot's chat has its tasks
  useApp((s) => s.bots);
  const tabs = tabsOf(order, session, docs, terms, [...own, ...others], pages, waiting, papers || [], exps || []);
  return { tabs, active: pickActive(tabs, activeId) };
}

function currentTabs() {
  const a = useArt.getState();
  const b = useBrowser.getState();
  return tabsOf(get().order, get().session, useFiles.getState().docs, useTerm.getState().list, [...a.list, ...a.others], b.list, b.waiting, useLib.getState().papers || [], useXp.getState().list || []);
}

// The tab shown: the one picked, or in a bot's chat its tasks, or the last one.
const pickActive = (tabs: Tab[], id: string | null) => tabs.find((t) => t.id === id) || tabs.find((t) => t.id === BOT_TASKS) || tabs[tabs.length - 1] || null;

function activeTab(): Tab | null {
  return pickActive(currentTabs(), get().active);
}

const BOT_TASKS = "p:/bot-tasks";

// A bot's chat opens its side panel on the bot's tasks, on `view` when given.
export function showBotTab(view?: BotView) {
  if (view) set({ botTasks: view });
  showTab(BOT_TASKS);
}

export const setBotTasksView = (view: BotView) => set({ botTasks: view });

// A bot's tasks from outside its chat (the sidebar, a routine's page): its chat opens with them on the right.
export async function openBotTasks(id: string, view: BotView = "all") {
  await openBot(id);
  showBotTab(view);
}

// One of the bot's views from its chat's header: its tab is shown, added only when it isn't open yet.
export function showBotView(view: string) {
  showTab(`p:/${view}`);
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
  if (id === BOT_TASKS) return; // a bot's chat keeps its tasks
  const tabs = currentTabs();
  const i = tabs.findIndex((t) => t.id === id);
  if (id.startsWith("f:")) await closeDoc(id.slice(2));
  else if (id.startsWith("t:")) await closeTerminal(Number(id.slice(2)));
  else if (id.startsWith("b:")) await closeBrowser(id.slice(2) === "new" ? WAITING_TAB : id.slice(2));
  // A file with unsaved changes asks first; it stays open when the person says no.
  if (id.startsWith("f:") && useFiles.getState().docs.some((d) => d.tab && `f:${d.key}` === id)) return;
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

// Opens a view from the + menu or the icon strip. A terminal view opens a new terminal each time from the menu
// (`fresh`); from the strip it shows the last terminal, or opens one when there is none.
export async function openView(kind: ViewKind, fresh = false) {
  if (kind.view === "terminal") return openTerminalTab(fresh);
  if (kind.view === "browser") return openBrowserTab(fresh);
  showTab(kind.id);
}

// The Edit view of the session's Studio workbench, when it has one.
export function editKind(): ViewKind | null {
  return benchKinds(get().session).find((k) => k.view === "edit") || null;
}

// Opens the Edit view on one of the project's edits (its folder's name under edits/).
export function openEditView(folder: string) {
  const k = editKind();
  if (!k) return;
  showEdit(folder);
  showTab(k.id);
}

// Shows a browser tab: a new one with `fresh`, else the last one shown (or a new one when there is none).
export async function openBrowserTab(fresh = false) {
  if (!fresh) {
    const open = currentTabs().filter((t) => t.kind === "browser");
    const shown = open.find((t) => t.id === get().active) || open[open.length - 1];
    if (shown) return showTab(shown.id);
  }
  await openBrowser();
}

// Opens a file in a tab of its own (the Files view is the browser; each file it opens gets a tab).
export async function openFileTab(root: number, path: string) {
  await openFile(root, path);
  const doc = useFiles.getState().docs.find((d) => d.root === root && d.path === path);
  if (doc) showTab(`f:${doc.key}`);
}

// Opens a picture, recording or video that Markdown showed (a reply's, or a Markdown file's preview) in a tab of its
// own, as the Files view would: by its folder, or by an absolute path inside one of the session's folders.
export async function openMediaTab(root: number | "abs", path: string) {
  if (root !== "abs") return openFileTab(root, path);
  if (useFiles.getState().roots == null) await loadRoots();
  const found = locateFile(path);
  if (found) return openFileTab(found.root, found.path);
  toast("That file isn't in this session's folders.");
}

// Opens an open Markdown file's preview in a tab of its own.
export function openPreviewTab(key: string) {
  showTab(`v:${key}`);
}

// Opens one of the session's artifacts, or one of the project's other chats', in a tab of its own.
export function openArtifactTab(id: string) {
  showTab(`a:${id}`);
}

// Opens a paper from the library in a tab of its own.
export function openPaperTab(id: string) {
  showTab(`l:${id}`);
}

// Opens another conversation (a thread of this chat, or another chat) in a tab of its own, beside this one.
export function openChatTab(id: string, title?: string | null) {
  if (title) useChatTitles.setState((s) => ({ titles: { ...s.titles, [id]: title } }));
  showTab(`c:${id}`);
}

// Puts conversation `to` in the tab conversation `from` has (a bot's task view stepping to the next task), so stepping
// through tasks doesn't open a tab for each.
export function swapChatTab(from: string, to: string, title?: string | null) {
  if (title) useChatTitles.setState((s) => ({ titles: { ...s.titles, [to]: title } }));
  const a = `c:${from}`;
  const b = `c:${to}`;
  set((s) => {
    if (!s.order.includes(a)) return { order: s.order.includes(b) ? s.order : [...s.order, b], active: b };
    const order = s.order.includes(b) ? s.order.filter((t) => t !== a) : s.order.map((t) => (t === a ? b : t));
    return { order, active: b };
  });
  keep();
}

// The names of the conversations open in tabs, as they were opened or last read.
export const useChatTitles = create<{ titles: Record<string, string> }>(() => ({ titles: {} }));

// Opens one of the project's experiments in a tab of its own.
export function openExperimentTab(id: string) {
  showTab(`x:${id}`);
}

// Opens one file's diff, in the Changes view's current comparison, in a tab of its own.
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

// The panel shows the side panel's tabs (no page over it) and `shown` is the tab in front.
function panelShows(shown: (t: Tab) => boolean): boolean {
  const app = useApp.getState();
  const t = activeTab();
  return !app.page && app.right === "workbench" && !!t && shown(t);
}

// Ctrl+`: a terminal, or, pressed on one, the panel hidden.
export function toggleTerminalTab() {
  if (panelShows((t) => t.kind === "terminal")) return setRightPanel(null);
  void openTerminalTab();
}

// Ctrl+Shift+E (Cmd+Shift+E on a Mac): the Files view, or, pressed on it, the panel hidden.
export function toggleFilesTab() {
  if (!get().opened) {
    toast("Open a session to see its files.", 6000);
    return;
  }
  if (panelShows((t) => t.kind === "panel" && t.view.view === "files")) return setRightPanel(null);
  showTab(appKinds.find((k) => k.view === "files")!.id);
}

// Ctrl+Shift+B (Cmd+Shift+B on a Mac): the last browser tab (a new one when there is none), or, pressed on one, the
// panel hidden. Outside a project's chat the browser says it works only there.
export function toggleBrowserTab() {
  if (panelShows((t) => t.kind === "browser")) return setRightPanel(null);
  void openBrowserTab();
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
  const wanted = load(SHOW);
  const w = wanted ? wbInfo(wanted) : null;
  if (w) {
    // Just installed from Settings: show its first view.
    forget(SHOW.key);
    const first = viewKinds([w]).find((k) => k.view !== "terminal");
    if (first) showTab(first.id);
    else if (useApp.getState().right !== "workbench") setRightPanel("workbench");
  }
  // A tab of a workbench this session doesn't have stays saved for the next session that has it.
  void refreshPanels();
  schedulePoll();
}

const panelShown = () => useApp.getState().right === "workbench";

// Views the app fills itself, from its own commands (`ViewKind::app_drawn` in the leeway-workbench crate): the
// backend has nothing to run for their panels.
export const APP_VIEWS = ["bot-tasks", "bot-routines", "bot-memory", "bot-artifacts", "files", "artifacts", "review", "terminal", "schedules", "browser", "library", "experiments", "engagement", "assessments", "reports", "vulns", "edit", "media", "exports"];

// The workbench panels the shown tab draws: one, or every panel of a stacked workbench.
function shownPanels(): { w: WorkbenchInfo; panels: PanelInfo[] } | null {
  const t = activeTab();
  if (!t || t.kind !== "panel") return null;
  const w = t.view.workbench;
  return { w, panels: t.view.panel ? [t.view.panel] : w.panels };
}

// Runs the panels on screen again.
export async function refreshPanels() {
  if (!panelShown()) return;
  // The library: its view or a paper's tab shows, or a paper's tab waits for the list to show.
  const t0 = activeTab();
  const shows = (view: string, tab?: string) =>
    (!!tab && get().order.some((id) => id.startsWith(tab))) || (t0?.kind === "panel" && (t0.view.view === view || (!t0.view.panel && t0.view.workbench.panels.some((p) => p.view === view))));
  if (shows("library", "l:")) void loadLibrary();
  // The experiments: their view or an experiment's tab shows (its page is read again when its version changes).
  if (shows("experiments", "x:")) void loadExperiments();
  // The engagement: its view shows.
  if (shows("engagement")) void loadEngagement();
  // The assessments: their view shows.
  if (shows("assessments")) void loadAssessments();
  // The reports: their view shows (the open report is read again when its version changes).
  if (shows("reports")) void loadReports();
  // The vulnerability database: its view shows (its state; a search runs as the person types).
  if (shows("vulns")) void loadVulnStatus();
  // A Studio edit: its view shows (the agent may have changed it).
  if (shows("edit")) void loadEdits();
  // The project's media and exports: their views show (new files, a finished export).
  if (shows("media")) void loadMedia();
  if (shows("exports")) void loadExports();
  const t = activeTab();
  if (t?.kind === "diff") return refreshReview();
  const cur = shownPanels();
  if (!cur) return;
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
  onSessionOpened((o) => {
    // A conversation opened as the main chat leaves the side panel.
    if (o.session_id && get().order.includes(`c:${o.session_id}`)) void closeTab(`c:${o.session_id}`);
    const fresh = o.session_id !== get().opened?.session_id;
    void opened(o);
    // A bot's chat, however it was opened, shows the bot's tasks on the right.
    if (fresh && o.session_id && isBotChat(o.session_id, o.project)) showBotTab();
  });
  // The bots arrive after the chat opened (the app just started, or a bot was made): its tasks show.
  useApp.subscribe((s, prev) => {
    if (s.bots === prev.bots || !s.sessionId) return;
    const was = prev.bots.some((b) => b.chat === s.sessionId || b.id === s.projectId);
    if (!was && isBotChat(s.sessionId, s.projectId)) showBotTab();
  });
  // A tab the person opens is shown; one the agent opens joins the bar.
  onBrowserOpened((tab, focus) => {
    const id = tab === WAITING_TAB ? tab : `b:${tab}`;
    if (focus) return showTab(id);
    set((s) => ({ order: s.order.includes(id) ? s.order : [...s.order, id] }));
  });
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
