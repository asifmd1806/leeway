// Settings: the app's info, saving settings, the key store, spend, the theme, and MCP servers' health.

import { asPerm, type Perm } from "@/lib/permissions";
import { invoke } from "../../lib/transport";
import { toast } from "../toast";
import { notify } from "../threads";
import { setUi, useUi } from "../ui";
import type { AppInfo, McpHealth, Settings, SpendReport, Theme } from "../../lib/types";
import { refreshSessions } from "./sessions";
import { refreshSessionModels } from "./sessionModels";
import { type SettingsPane, useApp } from "./state";

const set = useApp.setState;
const get = useApp.getState;

// ---- settings ------------------------------------------------------------------------------------------------------

/** An MCP server's connection changed: show it in the project's settings (which reload when `info` changes), and
 * tell the person when one is lost for good or comes back. */
export function mcpHealth(h: McpHealth) {
  const info = get().info;
  const before = info?.mcp?.find((m) => m.name === h.server)?.connection?.state;
  if (info)
    set({ info: { ...info, mcp: (info.mcp || []).map((m) => (m.name === h.server ? { ...m, connection: h } : m)) } });
  if (h.state === "disconnected" && before !== "disconnected") {
    toast(`Lost the MCP server ${h.server}. Retry it in the project's settings.`, 10000);
    void notify(
      "MCP server disconnected",
      `${h.server} stopped answering and didn't come back after ${MCP_RETRIES} tries.`,
    );
  } else if (h.state === "connected" && before === "disconnected") {
    toast(`Reconnected to ${h.server}.`);
  }
}

/** How many times Leeway tries to reach a lost server before it gives up (leeway_mcp::link::RETRIES). */
export const MCP_RETRIES = 3;

export async function refreshInfo() {
  try {
    set({ info: await invoke<AppInfo>("get_app_info") });
  } catch {
    // keep what we have
  }
}

// Keep the key to saved keys and sign-ins in the keychain or in a file.
export async function chooseKeyStore(mode: "keychain" | "file"): Promise<void> {
  set({ info: await invoke<AppInfo>("use_key_store", { mode }) });
}

// The mode new sessions start in, from saved settings (those from before the modes: ask, or else Auto).
export const settingsPerm = (s: { permissions?: string | null; approve_tools?: boolean }): Perm =>
  s.permissions ? asPerm(s.permissions) : s.approve_tools ? "ask" : "auto";

export async function saveSettings(settings: Settings, keys: Record<string, string>): Promise<void> {
  const info = await invoke<AppInfo>("save_settings", { settings, keys });
  set((s) => ({ info, perm: s.permOwn ? s.perm : settingsPerm(info.settings) }));
  if (!info.settings.session?.suggestions) set({ suggestion: null });
  void refreshSessions(); // archiving may have taken some off the list
  void refreshSpend(); // the header follows new spend limits at once
  void refreshSessionModels();
}

// The open session's cost against the spend limits in force now (after the limits change, or when it opens).
export async function refreshSpend() {
  if (!get().worker) return;
  try {
    set({ spend: await invoke<SpendReport>("session_spend") });
  } catch {
    /* no session open */
  }
}

// The rail button: System, Light, Dark in turn, kept straight away.
export function setTheme(theme: Theme) {
  setUi({ look: { ...useUi.getState().look, theme } });
}

export function cycleTheme() {
  const order: Theme[] = ["system", "light", "dark"];
  const now = useUi.getState().look.theme;
  setTheme(order[(order.indexOf(now) + 1) % order.length]);
}

export async function openSettings(pane: SettingsPane = "model") {
  await refreshInfo();
  set({ settings: pane });
}
