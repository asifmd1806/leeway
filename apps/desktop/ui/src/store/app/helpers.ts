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
export function ask(title: string, text: string, ok: string, plain = false, cancel?: string): Promise<boolean> {
  return new Promise((resolve) => set({ confirm: { title, text, ok, plain, cancel, resolve } }));
}

// Deleting a chat whose own git worktree has work not merged: whether to remove the worktree and its branch too
// (kept otherwise, with that work in it). True when there is nothing to lose.
export async function removeWorktree(id: string): Promise<boolean> {
  const u = await call<{ branch: string; changes: number; commits: number } | null>("worktree_unsaved", { id }).catch(
    () => null,
  );
  if (!u) return true;
  const parts = [
    u.changes ? `${u.changes} changed ${u.changes === 1 ? "file" : "files"}` : "",
    u.commits ? `${u.commits} ${u.commits === 1 ? "commit" : "commits"} not merged` : "",
  ].filter(Boolean);
  return ask(
    `Remove the worktree of this chat?`,
    `Its branch ${u.branch} has ${parts.join(" and ")}. Keep it to merge them later.`,
    "Remove",
    false,
    "Keep worktree",
  );
}

export function answerConfirm(yes: boolean) {
  const c = get().confirm;
  set({ confirm: null });
  c?.resolve(yes);
}
