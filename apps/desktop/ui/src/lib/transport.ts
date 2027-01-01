// The one place the window talks to the backend. In the desktop app that is Tauri's global API (withGlobalTauri); in a
// browser it is the server `leeway serve` runs, which this browser signed in to once (see webSignIn): its cookie
// goes with every request. Commands go out with `invoke`; the session's events come back through `listen`, which the
// store feeds into its state.

import type { BackendEvent } from "./types";

export interface AppWindow {
  minimize: () => Promise<void>;
  toggleMaximize: () => Promise<void>;
  close: () => Promise<void>;
  isMaximized: () => Promise<boolean>;
  isFullscreen: () => Promise<boolean>;
  onResized: (cb: () => void) => Promise<() => void>;
}

interface TauriGlobal {
  core: { invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T> };
  event: {
    listen: (name: string, cb: (e: { payload: unknown }) => void) => Promise<() => void>;
    emitTo: (target: string, name: string, payload?: unknown) => Promise<void>;
  };
  window?: { getCurrentWindow: () => AppWindow & { label: string } };
}

declare global {
  interface Window {
    __TAURI__?: TauriGlobal;
  }
}

export const WEB = typeof window === "undefined" || !window.__TAURI__;

// The desktop app draws its own title bar. On a Mac the window keeps its traffic lights, over the bar's left end; on
// Windows and Linux the bar has its own minimise, maximise and close buttons.
export const IS_MAC =
  typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
export const IS_WINDOWS = typeof navigator !== "undefined" && /Win/.test(navigator.platform || navigator.userAgent);

export function appWindow(): AppWindow | null {
  return WEB ? null : (window.__TAURI__?.window?.getCurrentWindow() ?? null);
}

// Which of the desktop app's windows this is: "main", or "island" (the voice panel over the whole screen, see
// components/talk). The web app's page is "main".
export function windowLabel(): string {
  return (WEB ? null : window.__TAURI__?.window?.getCurrentWindow().label) || "main";
}

// One of the desktop app's own events by name (not the session's, which come through `listen`). Nothing in the web app.
export function listenTo(name: string, cb: (payload: unknown) => void): Promise<() => void> {
  if (WEB) return Promise.resolve(() => undefined);
  return window.__TAURI__!.event.listen(name, (e) => cb(e.payload));
}

// Send one of the desktop app's own events to another of its windows by label. Nothing in the web app.
export function emitTo(target: string, name: string, payload?: unknown): Promise<void> {
  if (WEB) return Promise.resolve();
  return window.__TAURI__!.event.emitTo(target, name, payload);
}

// Opening folders in the file manager is the desktop app's: the web app's server may be on another computer.
export const CAN_OPEN_FOLDERS = !WEB;

// Every call from the page carries this header, which a page on another site can't send to the server: so the
// browser's sign-in cookie only works from Leeway's own page.
const REQUEST_HEADER = { "X-Leeway-Request": "1" };

// This tab's name for itself: each tab is a window of its own, with its own open chat, kept through a reload.
function tabView(): string {
  if (typeof sessionStorage === "undefined") return "";
  let v = sessionStorage.getItem("leeway-view");
  if (!v) {
    v = Array.from(crypto.getRandomValues(new Uint8Array(8)), (b) => b.toString(16).padStart(2, "0")).join("");
    sessionStorage.setItem("leeway-view", v);
  }
  return v;
}

// Whether this browser is signed in to `leeway serve`. An address with the key after #token= (what `leeway serve`
// prints) signs it in first, and the key is taken out of the address bar.
export async function webSignedIn(): Promise<boolean> {
  const m = /[#&]token=([0-9a-f]+)/.exec(location.hash);
  if (m) {
    history.replaceState(null, "", location.pathname);
    if ((await webSignIn(m[1])) === null) return true;
  }
  try {
    const r = await fetch("/auth/status", { headers: REQUEST_HEADER });
    const v = (await r.json()) as { signed_in?: boolean };
    return !!v.signed_in;
  } catch {
    return false;
  }
}

// Sign this browser in with the key: null when it worked, else what went wrong.
export async function webSignIn(key: string): Promise<string | null> {
  try {
    const r = await fetch("/auth/sign-in", {
      method: "POST",
      headers: { ...REQUEST_HEADER, "Content-Type": "application/json" },
      body: JSON.stringify({ key }),
    });
    if (r.ok) return null;
    const v = (await r.json().catch(() => ({}))) as { error?: string };
    return v.error || `${r.status} ${r.statusText}`;
  } catch (e) {
    return String(e);
  }
}

// Sign this browser out; the page then shows the sign-in again.
export async function webSignOut(): Promise<void> {
  await fetch("/auth/sign-out", { method: "POST", headers: REQUEST_HEADER }).catch(() => undefined);
  location.reload();
}

type Args = Record<string, unknown> | undefined;

let unauthorized: (() => void) | null = null;

// The store says what to do when the server turns the key away (a toast).
export function onUnauthorized(fn: () => void) {
  unauthorized = fn;
}

function webTransport() {
  const headers = { "Content-Type": "application/json", "X-Leeway-View": tabView(), ...REQUEST_HEADER };
  // A tab that closes lets its window go, so its chat isn't kept open for nobody.
  addEventListener("pagehide", (e) => {
    if (!e.persisted) void fetch("/api/view_closed", { method: "POST", headers, body: "{}", keepalive: true });
  });
  return {
    async invoke<T>(cmd: string, args?: Args): Promise<T> {
      if (cmd === "pick_folder") {
        // A browser can't show this computer's folder picker for the server, so ask for the path.
        const a = (args || {}) as { title?: string; start?: string | null };
        const p = prompt(`${a.title || "Working folder"} (an absolute path on this computer):`, a.start || "");
        return (p?.trim() ? p.trim() : null) as T;
      }
      const r = await fetch(`/api/${cmd}`, { method: "POST", headers, body: JSON.stringify(args ?? {}) });
      if (r.status === 401) unauthorized?.();
      const v = await r.json().catch(() => ({ error: `${r.status} ${r.statusText}` }));
      if (!r.ok) throw v?.error || `${r.status} ${r.statusText}`;
      return v as T;
    },
    // Server-sent events over a POST, so the request header goes with it.
    listen(cb: (ev: BackendEvent) => void) {
      const run = async () => {
        for (;;) {
          try {
            const r = await fetch("/api/events", { method: "POST", headers });
            if (r.status === 401) {
              unauthorized?.();
              return;
            }
            if (!r.body) throw new Error("no body");
            const reader = r.body.getReader();
            const dec = new TextDecoder();
            let buf = "";
            for (;;) {
              const { value, done } = await reader.read();
              if (done) break;
              buf += dec.decode(value, { stream: true });
              let i: number;
              while ((i = buf.indexOf("\n\n")) >= 0) {
                const chunk = buf.slice(0, i);
                buf = buf.slice(i + 2);
                for (const line of chunk.split("\n")) {
                  if (line.startsWith("data: ")) cb(JSON.parse(line.slice(6)) as BackendEvent);
                }
              }
            }
          } catch {
            // the server went away; try again shortly
          }
          await new Promise((res) => setTimeout(res, 2000));
        }
      };
      void run();
      return Promise.resolve();
    },
  };
}

// The desktop app's own commands: the rest go to Leeway's daemon, which runs the backend, through `call`.
const DESKTOP = new Set([
  "notify",
  "open_link",
  "pick_folder",
  "talk_setup",
  "talk_shortcut",
  "talk_start",
  "island_fit",
  "island_hide",
  "update_offered",
  "update_check",
  "update_install",
]);

function tauriTransport(t: TauriGlobal) {
  return {
    invoke<T>(cmd: string, args?: Args): Promise<T> {
      if (DESKTOP.has(cmd)) return t.core.invoke<T>(cmd, args);
      return t.core.invoke<T>("call", { cmd, args: args ?? {} });
    },
    async listen(cb: (ev: BackendEvent) => void) {
      await t.event.listen("leeway://event", (e) => cb(e.payload as BackendEvent));
    },
  };
}

const transport = WEB ? webTransport() : tauriTransport(window.__TAURI__!);

export function invoke<T = unknown>(cmd: string, args?: Args): Promise<T> {
  return transport.invoke<T>(cmd, args);
}

export function listen(cb: (ev: BackendEvent) => void): Promise<void> {
  return transport.listen(cb);
}

// The address of one of a session's artifacts, for an image, a player or a frame. The desktop app serves them through
// its own `leeway-media` scheme (Windows' webview spells it as an http host); the web app's server serves them under
// /media/, to the signed-in browser's cookie, for this tab's window.
export function mediaUrl(session: string, id: string): string {
  const path = `${encodeURIComponent(session)}/${encodeURIComponent(id)}`;
  if (WEB) return `/media/${path}?view=${tabView()}`;
  return IS_WINDOWS ? `http://leeway-media.localhost/${path}` : `leeway-media://localhost/${path}`;
}

// The address of one of the open session's own pictures, recordings or videos (the Files view's previews, pictures in
// a reply), served from the session's folders like an artifact (see leeway_app::media::serve_file). `root` is the
// folder's number, or "abs" for an absolute path inside one of them; `v` changes the address when the file changes.
// A picture, recording or video in a project's folder, on this computer or its SSH host, for the Studio panels.
export function projectMediaUrl(project: string, path: string, v?: string): string {
  return fileMediaUrl(`p/${project}`, path, v);
}

export function spaceMediaUrl(space: string, path: string, v?: string): string {
  return fileMediaUrl(`s/${encodeURIComponent(space)}`, path, v);
}

export function fileMediaUrl(root: number | string, path: string, v?: string): string {
  const tail = `file/${root}/${encodeURIComponent(path)}${v ? `?v=${encodeURIComponent(v)}` : ""}`;
  if (WEB) return `/media/${tail}${v ? "&" : "?"}view=${tabView()}`;
  return IS_WINDOWS ? `http://leeway-media.localhost/${tail}` : `leeway-media://localhost/${tail}`;
}
