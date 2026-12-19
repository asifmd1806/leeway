// Small helpers the store's actions share: a command whose failure is shown, and the yes-or-no dialog.

import { invoke } from "../../lib/transport";
import { toast } from "../toast";
import { useApp } from "./state";

const set = useApp.setState;
const get = useApp.getState;

// ---- small helpers -------------------------------------------------------------------------------------------------

// A command whose failure is shown as a toast (and still thrown, so callers can stop).
export async function call<T = unknown>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    toast(String(e), 6000);
    throw e;
  }
}

// A yes or no in a small dialog (the desktop app's webview has no window.confirm on every system).
export function ask(title: string, text: string, ok: string, plain = false): Promise<boolean> {
  return new Promise((resolve) => set({ confirm: { title, text, ok, plain, resolve } }));
}

export function answerConfirm(yes: boolean) {
  const c = get().confirm;
  set({ confirm: null });
  c?.resolve(yes);
}
