// The one place the window talks to the backend. In the desktop app that is Tauri's global API (withGlobalTauri); in a
// browser it is the local server `leeway serve` runs, with the key from the address it printed. Commands go out with
// `invoke`; the session's events come back through `listen`, which the store feeds into its state.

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

// The web app's key: from the address (after #token=), then kept for this tab only and taken out of the address bar.
function webToken(): string {
  const m = /[#&]token=([0-9a-f]+)/.exec(location.hash);
  if (m) {
    sessionStorage.setItem("leeway-token", m[1]);
    history.replaceState(null, "", location.pathname);
  }
  return sessionStorage.getItem("leeway-token") || "";
}

type Args = Record<string, unknown> | undefined;

let unauthorized: (() => void) | null = null;

// The store says what to do when the server turns the key away (a toast).
export function onUnauthorized(fn: () => void) {
  unauthorized = fn;
}

function webTransport() {
  const headers = { "Content-Type": "application/json", "X-Leeway-Token": webToken() };
  return {
    async invoke<T>(cmd: string, args?: Args): Promise<T> {
      if (cmd === "pick_folder") {
        // A browser can't show this computer's folder picker for the server, so ask for the path.
        const a = (args || {}) as { title?: string; start?: string | null };
        const p = prompt(`${a.title || "Working folder"} (an absolute path on this computer):`, a.start || "");
        return (p?.trim() ? p.trim() : null) as T;
      }
      const r = await fetch(`/api/${cmd}`, { method: "POST", headers, body: JSON.stringify(args ?? {}) });
      const v = await r.json().catch(() => ({ error: `${r.status} ${r.statusText}` }));
      if (!r.ok) throw v?.error || `${r.status} ${r.statusText}`;
      return v as T;
    },
    // Server-sent events over a POST, so the key travels in a header and not in the address.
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
  "browser_choose_files",
  "talk_setup",
  "talk_shortcut",
  "talk_start",
  "island_fit",
  "island_hide",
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
// /media/, which an image or a player can't send a header to, so the key goes in a cookie only those addresses get.
let mediaCookie = false;
function setMediaCookie() {
  // Over HTTPS (behind `tailscale serve` or a Cloudflare tunnel) the browser sends it over HTTPS only.
  const secure = location.protocol === "https:" ? "; Secure" : "";
  document.cookie = `leeway_media=${webToken()}; path=/media; SameSite=Strict${secure}`;
  mediaCookie = true;
}
export function mediaUrl(session: string, id: string): string {
  const path = `${encodeURIComponent(session)}/${encodeURIComponent(id)}`;
  if (WEB) {
    if (!mediaCookie) {
      setMediaCookie();
    }
    return `/media/${path}`;
  }
  return IS_WINDOWS ? `http://leeway-media.localhost/${path}` : `leeway-media://localhost/${path}`;
}

// The address of one of the open session's own pictures, recordings or videos (the Files view's previews, pictures in
// a reply), served from the session's folders like an artifact (see leeway_app::media::serve_file). `root` is the
// folder's number, or "abs" for an absolute path inside one of them; `v` changes the address when the file changes.
// A picture, recording or video in a project's folder, on this computer or its SSH host, for the Studio panels.
export function projectMediaUrl(project: string, path: string, v?: string): string {
  return fileMediaUrl(`p/${project}`, path, v);
}

export function fileMediaUrl(root: number | string, path: string, v?: string): string {
  const tail = `file/${root}/${encodeURIComponent(path)}${v ? `?v=${encodeURIComponent(v)}` : ""}`;
  if (WEB) {
    if (!mediaCookie) {
      setMediaCookie();
    }
    return `/media/${tail}`;
  }
  return IS_WINDOWS ? `http://leeway-media.localhost/${tail}` : `leeway-media://localhost/${tail}`;
}
