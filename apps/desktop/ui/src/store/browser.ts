// Browser tabs: pages in the browser's Chrome, shown live in the side panel of a project's chat (see the leeway-browser
// crate). The backend keeps the tabs, so they outlive the panel tab that shows them and a page reload (the web app):
// the list comes back from `browser_tabs`. The agent's browser tools open tabs too, and those show here as well.
//
// A tab belongs to its chat. A new chat has no id until its first message, so its tabs go to `draft:WORKER` until then
// and `browser_adopt` hands them to the chat once it has one. A shown tab streams its page as `browser_frame` events
// (JPEG pictures); the view that shows it registers a sink for them.

import { create } from "zustand";
import { invoke, WEB } from "../lib/transport";
import type { BrowserEvent, BrowserExtension, BrowserInfo, BrowserInstall, BrowserTab, ChromeChoice, SystemChrome } from "../lib/types";
import { toast } from "./toast";

export interface BrowserState {
  enabled: boolean; // false: turned off in Settings > Browser (no tab is offered)
  owner: string | null; // the open chat's id, or draft:WORKER; null: no project, no browser
  project: string | null;
  list: BrowserTab[];
  install: BrowserInstall;
  override: boolean; // LEEWAY_CHROME names the Chrome to run
  waiting: boolean; // a new tab waits for Chrome to download
  choice: ChromeChoice | null; // which Chrome runs; null until the person picks in Settings
  system: SystemChrome | null; // the Chrome installed on this computer
  extension: BrowserExtension | null; // Leeway's extension for the person's own Chrome
}

export const useBrowser = create<BrowserState>(() => ({
  enabled: true,
  owner: null,
  project: null,
  list: [],
  install: { state: "missing" },
  override: false,
  waiting: false,
  choice: null,
  system: null,
  extension: null,
}));
const get = useBrowser.getState;
const set = useBrowser.setState;

// The tab that waits for Chrome, in the panel's tab bar.
export const WAITING_TAB = "b:new";

// ---- the live page -------------------------------------------------------------------------------------------------

export type Frame = { data: string; width: number; height: number };
const sinks = new Map<string, (f: Frame) => void>();
const last = new Map<string, Frame>();

/** A view's way in for its tab's pictures; returns the way out. The last picture comes at once. */
export function attachFrames(tab: string, sink: (f: Frame) => void) {
  sinks.set(tab, sink);
  const f = last.get(tab);
  if (f) sink(f);
  return () => {
    if (sinks.get(tab) === sink) sinks.delete(tab);
  };
}

export function onBrowserEvent(ev: BrowserEvent) {
  switch (ev.kind) {
    case "browser_frame": {
      const f = { data: ev.data, width: ev.width, height: ev.height };
      last.set(ev.tab, f);
      sinks.get(ev.tab)?.(f);
      break;
    }
    case "browser_tab": {
      const s = get();
      if (ev.tab.session !== s.owner) {
        // A tab handed to another chat (a draft that got its id) leaves this list.
        if (s.list.some((t) => t.id === ev.tab.id)) set({ list: s.list.filter((t) => t.id !== ev.tab.id) });
        break;
      }
      const before = s.list.find((t) => t.id === ev.tab.id);
      set({ list: before ? s.list.map((t) => (t.id === ev.tab.id ? ev.tab : t)) : [...s.list, ev.tab] });
      if (!before && ev.opened) opened?.(ev.tab.id, false);
      // The person pressed something in the page that asks for files: pick them on this computer.
      if (ev.tab.chooser && !before?.chooser) chooseFiles(ev.tab.id, ev.tab.chooser.multiple);
      break;
    }
    case "browser_download": {
      const d = ev.download;
      if (d.session !== get().owner) break;
      if (d.state === "done") toast(`Downloaded ${d.name}`);
      else if (d.state === "too_big") toast(`${d.name} is over 200 MB, so it wasn't downloaded`, 6000);
      else if (d.state.startsWith("failed")) toast(`Couldn't download ${d.name}`, 6000);
      break;
    }
    case "browser_closed":
      last.delete(ev.tab);
      set((s) => ({ list: s.list.filter((t) => t.id !== ev.tab) }));
      break;
    case "browser_install": {
      const { kind: _, ...install } = ev;
      set({ install });
      if (install.state === "ready" && get().waiting) void openBrowser();
      break;
    }
  }
}

// The workbench store shows a tab the agent opened (it registers itself here, so the two don't import each other).
let opened: ((tab: string, focus: boolean) => void) | null = null;
export function onBrowserOpened(fn: (tab: string, focus: boolean) => void) {
  opened = fn;
}

// ---- the open chat -------------------------------------------------------------------------------------------------

/** The open chat changed: its tabs, if it is a project's. */
export async function browserChat(session: string | null, worker: number, project: string | null) {
  const owner = project ? session || `draft:${worker}` : null;
  set({ owner, project, list: [], waiting: false });
  if (!owner) return;
  try {
    const list = await invoke<BrowserTab[]>("browser_tabs", { session: owner });
    if (get().owner === owner) set({ list: list || [] });
  } catch {
    /* no tabs */
  }
}

/** A new chat got its id: its tabs go with it. */
export async function browserAdopt(worker: number, session: string) {
  const s = get();
  const key = `draft:${worker}`;
  if (s.owner !== key) return;
  set({ owner: session });
  if (!s.list.length) return;
  try {
    await invoke("browser_adopt", { key, session });
    set({ list: s.list.map((t) => ({ ...t, session })) });
  } catch (e) {
    toast(String(e), 6000);
  }
}

export function setBrowserInfo(info: BrowserInfo | undefined) {
  if (!info) return;
  const enabled = info.enabled !== false;
  // Turned off: its tabs leave the panel (the backend closes them too).
  if (!enabled) set({ list: [], waiting: false });
  set({ enabled, install: info.install, override: !!info.override, choice: info.choice || null, system: info.system || null, extension: info.extension || null });
}

/** Writes Leeway's extension for the person's own Chrome to its folder (registering Leeway with Chrome), and reads
 * whether a Chrome has it connected. */
export function checkExtension() {
  invoke<BrowserInfo>("browser_extension")
    .then((r) => r && setBrowserInfo(r))
    .catch((e) => toast(String(e), 6000));
}

// ---- which Chrome --------------------------------------------------------------------------------------------------

/** The Chrome the browser runs: the person's pick in Settings, else this computer's when it can be used, else a
 * download (as the backend decides). */
export function chromeInUse(s: Pick<BrowserState, "choice" | "system">): ChromeChoice {
  if (s.choice) return s.choice;
  return s.system && !s.system.problem ? "system" : "download";
}

// ---- tabs ----------------------------------------------------------------------------------------------------------

/** Opens a new tab for the open chat, at `url` if given. When the browser runs a downloaded Chrome that isn't here
 * yet, a tab waits for it. */
export async function openBrowser(url?: string): Promise<string | null> {
  const s = get();
  if (!s.enabled) {
    toast("The browser is turned off in Settings > Browser.", 6000);
    return null;
  }
  if (!s.owner || !s.project) {
    toast("The browser works in project chats. Open a project's chat to use it.", 6000);
    return null;
  }
  const args = s.owner.startsWith("draft:") ? { key: s.owner, project: s.project, url } : { session: s.owner, url };
  try {
    const r = await invoke<{ tab: BrowserTab; error?: string }>("browser_open", args);
    set((st) => ({ waiting: false, list: st.list.some((t) => t.id === r.tab.id) ? st.list : [...st.list, r.tab] }));
    if (r.error) toast(r.error, 6000);
    opened?.(r.tab.id, true);
    return r.tab.id;
  } catch (e) {
    if (chromeInUse(get()) === "download" && get().install.state !== "ready" && !get().override) {
      set({ waiting: true });
      opened?.(WAITING_TAB, true);
      return WAITING_TAB;
    }
    toast(String(e), 8000);
    return null;
  }
}

/** Opens a link from a chat in the browser there is: a tab of Leeway's browser in a project's chat while the browser is
 * on, else the computer's own browser. */
export async function openLink(url: string) {
  const s = get();
  if (s.enabled && s.owner && s.project) {
    await openBrowser(url);
  } else if (WEB) {
    window.open(url, "_blank", "noopener,noreferrer");
  } else {
    await invoke("open_link", { url }).catch((e) => toast(String(e), 6000));
  }
}

export async function closeBrowser(tab: string) {
  if (tab === WAITING_TAB) return set({ waiting: false });
  last.delete(tab);
  set((s) => ({ list: s.list.filter((t) => t.id !== tab) }));
  await invoke("browser_close", { tab }).catch(() => {});
}

/** The address bar and its buttons: `go` to `url`, `back`, `forward` or `reload`. */
export async function browserGo(tab: string, action: "go" | "back" | "forward" | "reload", url?: string) {
  try {
    await invoke("browser_go", { tab, action, url });
  } catch (e) {
    const msg = String(e);
    // A blocked address shows in the tab itself.
    if (!msg.includes("site list blocks")) toast(msg, 6000);
  }
}

export function downloadChrome() {
  invoke<{ install: BrowserInstall }>("browser_download")
    .then((r) => r && set({ install: r.install }))
    .catch((e) => toast(String(e), 6000));
}

// ---- showing a tab -------------------------------------------------------------------------------------------------

export function showBrowser(tab: string, width: number, height: number, scale: number) {
  invoke("browser_show", { tab, width: Math.max(1, Math.round(width)), height: Math.max(1, Math.round(height)), scale }).catch(() => {});
}

export function hideBrowser(tab: string) {
  invoke("browser_hide", { tab }).catch(() => {});
}

// Pointer and keys go out in order, so a drag or fast typing arrives as it was made.
let chain: Promise<unknown> = Promise.resolve();
export function browserInput(tab: string, kind: "mouse" | "key" | "text", params: Record<string, unknown>) {
  chain = chain.then(() => invoke("browser_input", { tab, kind, params })).catch(() => {});
}

// ---- who has the tab, and the page's questions -------------------------------------------------------------------

/** Take control of a tab the agent works in (`take`), or hand it back. */
export function browserControl(tab: string, take: boolean) {
  invoke("browser_control", { tab, take }).catch((e) => toast(String(e), 6000));
}

/** Show the tab's Chrome in a window of its own, or only in the panel again. */
export function browserWindow(tab: string, open: boolean) {
  invoke("browser_window", { tab, open }).catch((e) => toast(String(e), 8000));
}

function chooseFiles(tab: string, multiple: boolean) {
  invoke("browser_choose_files", { tab, multiple }).catch((e) => toast(WEB ? "Choosing files for a page works in the desktop app" : String(e), 6000));
}

// ---- browser data --------------------------------------------------------------------------------------------------

export interface BrowserData {
  shared: boolean; // one profile for everything
  bytes: number;
}

/** A project's browser data (or the shared profile's, with one for everything). */
export function browserData(project?: string): Promise<BrowserData> {
  return invoke<BrowserData>("browser_data", { project });
}

/** Clear it: closes its tabs and signs it out of every site. */
export function clearBrowserData(project?: string): Promise<BrowserData> {
  return invoke<BrowserData>("browser_clear", { project });
}

/** Answer the confirm or prompt a page waits on. */
export function answerDialog(tab: string, accept: boolean, text?: string) {
  invoke("browser_dialog", { tab, accept, text }).catch((e) => toast(String(e), 6000));
}
