// SSH hosts in the window: Settings > SSH hosts lists them with their connection and relay. The backend
// (Backend::hosts) keeps them in ~/.leeway/hosts.json, fills in what ~/.ssh/config gives (and adds its hosts when
// asked: Import from SSH config), and connects each host on
// its own; its `hosts` event says when a host's status changed.

import { create } from "zustand";
import { invoke } from "@/lib/transport";

export type Connection = "idle" | "connecting" | "connected" | "offline" | "untrusted" | "key_changed" | "denied";
export type RelayState = "unknown" | "not_installed" | "installing" | "starting" | "running" | "stopped" | "failed";

export interface HostStatus {
  name: string;
  connection: Connection;
  relay: RelayState;
  error?: string;
  version?: string;
  os?: string;
  home?: string;
  retry_in?: number;
}

export interface HostEntry {
  name: string;
  hostname?: string;
  user?: string;
  port?: number;
  identity_file?: string;
  proxy_jump?: string;
  auth?: "key" | "password";
  /** Where sessions there make their git worktrees, as a path on the host; empty: ~/.leeway/worktrees there. */
  worktrees?: string;
}

export interface HostRow {
  name: string;
  /** Leeway keeps an entry for it. */
  leeway: boolean;
  /** ~/.ssh/config names it. */
  ssh_config: boolean;
  hostname: string;
  user?: string;
  port?: number;
  identity_file?: string;
  proxy_jump?: string;
  auth: "key" | "password";
  entry: HostEntry;
  status: HostStatus;
  password_saved: boolean;
}

/** A host ~/.ssh/config names that Leeway doesn't keep yet. */
export interface ConfigHost {
  name: string;
  hostname?: string | null;
  user?: string | null;
  port?: number | null;
  identity_file?: string | null;
  proxy_jump?: string | null;
}

export interface HostList {
  hosts: HostRow[];
  /** Hosts in ~/.ssh/config that can be added (Import from SSH config). */
  importable: ConfigHost[];
  /** The relay's version: always this app's. */
  version?: string | null;
  /** This build keeps passwords in the system keyring. */
  passwords: boolean;
}

interface HostsState {
  list: HostList | null;
  /** The add or edit form: a new host (`original` null) or the one being edited. */
  form: { original: string | null; entry: HostEntry; password_saved: boolean; inherited?: HostEntry } | null;
}

export const useHosts = create<HostsState>(() => ({ list: null, form: null }));

export const hosts = <T = HostList>(action: string, args: Record<string, unknown> = {}) =>
  invoke<T>("hosts", { action, args });

export async function refreshHosts() {
  const l = await hosts("list").catch(() => null);
  if (l) useHosts.setState({ list: l });
}

// Run an action; the answer is the new list.
export async function hostAction(action: string, args: Record<string, unknown> = {}) {
  const l = await hosts(action, args);
  useHosts.setState({ list: l });
  return l;
}

// The hosts whose relay was running at the last `hosts` event.
let running = "";

// A `hosts` event: the statuses of every connected host. True when a relay started or stopped, so the projects on
// that host went online or offline.
export function onHostsEvent(ev: { hosts: HostStatus[] }): boolean {
  const now = ev.hosts
    .filter((h) => h.relay === "running")
    .map((h) => h.name)
    .sort()
    .join("\n");
  const changed = now !== running;
  running = now;
  const l = useHosts.getState().list;
  if (!l) return changed;
  const known = new Set(l.hosts.map((h) => h.name.toLowerCase()));
  // A host connected for a project that the list doesn't have yet: read the list again.
  if (ev.hosts.some((s) => !known.has(s.name))) {
    void refreshHosts();
    return changed;
  }
  useHosts.setState({
    list: {
      ...l,
      hosts: l.hosts.map((h) => {
        const s = ev.hosts.find((x) => x.name === h.name.toLowerCase());
        return s ? { ...h, status: s } : h;
      }),
    },
  });
  return changed;
}
