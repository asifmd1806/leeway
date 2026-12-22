// The Changes view's History: the repository's commits a page at a time, with the branches and tags at each, and the
// commit open on screen. A commit opens as its own changes (from its first parent to it) in the comparison on screen.

import { create } from "zustand";
import { invoke } from "@/lib/transport";
import { ask } from "./app";
import { commitSides, setSides, useReview } from "./compare";
import { refreshStatus, run } from "./git";
import { toast } from "./toast";

export interface Logged {
  commit: string;
  short: string;
  parents: string[];
  author: string;
  date: number;
  subject: string;
  refs: string[]; // "HEAD:main" for the checked-out branch, "origin/main", "tag: v1"
}

export interface Details {
  commit: string;
  author: string;
  email: string;
  date: number;
  message: string;
}

const PAGE = 150;

interface History {
  folder: string | null;
  all: boolean; // every branch, or only the checked-out one
  commits: Logged[];
  more: boolean;
  loading: boolean;
  error: string | null;
  open: Logged | null;
  details: Details | null;
  explanation: { commit: string; text: string } | null;
  explaining: string | null; // the commit being explained
}

export const useHistory = create<History>(() => ({
  folder: null,
  all: true,
  commits: [],
  more: false,
  loading: false,
  error: null,
  open: null,
  details: null,
  explanation: null,
  explaining: null,
}));

const get = useHistory.getState;
const set = useHistory.setState;
const call = <T>(action: string, args: Record<string, unknown> = {}) =>
  invoke<T>("review", { action, args: { folder: useReview.getState().folder, ...args } });

let gen = 0;

// Read the history again from the top (or the next page, with `more`).
export async function loadHistory(more = false) {
  const folder = useReview.getState().folder;
  if (!folder) return;
  const mine = ++gen;
  const skip = more ? get().commits.length : 0;
  set({ loading: true, error: null, folder });
  try {
    const page = await call<Logged[]>("history", { all: get().all, skip, limit: PAGE });
    if (mine !== gen) return;
    set((s) => ({ commits: more ? [...s.commits, ...page] : page, more: page.length === PAGE, loading: false }));
  } catch (e) {
    if (mine === gen) set({ loading: false, error: String(e).replace(/^Error: /, "") });
  }
}

export function setAll(all: boolean) {
  set({ all });
  void loadHistory();
}

// Show a commit's own changes, with its whole message over them.
export async function openCommit(c: Logged) {
  set({ open: c, details: null });
  setSides(commitSides(c));
  try {
    const details = await call<Details>("details", { name: c.commit });
    if (get().open?.commit === c.commit) set({ details });
  } catch {
    // The subject from the list is enough to go on.
  }
}

export const closeCommit = () => set({ open: null, details: null });

// What a commit does, in the model's words, shown over its changes.
export async function explainCommit(c: Logged) {
  set({ explaining: c.commit, explanation: null });
  try {
    const text = await call<string>("ai_explain", { name: c.commit });
    if (get().explaining === c.commit) set({ explanation: { commit: c.commit, text } });
  } catch (e) {
    toast(String(e).replace(/^Error: /, ""), 6000);
  } finally {
    if (get().explaining === c.commit) set({ explaining: null });
  }
}

export const dismissExplanation = () => set({ explanation: null });

// After something changed the repository: read the history and the status again.
async function act(busy: string, action: string, args: Record<string, unknown>, done?: string) {
  const ok = await run(busy, action, args, "all");
  await loadHistory();
  await refreshStatus();
  if (ok && done) toast(done);
  return ok;
}

export async function checkoutCommit(c: Logged) {
  const ok = await ask(
    `Check out ${c.short}?`,
    "You'll be on this commit with no branch. Make a branch here to keep new commits on one.",
    "Check out",
    true,
  );
  if (ok) await act("Checking out…", "checkout_commit", { name: c.commit }, `On ${c.short}`);
}

export const cherryPick = (c: Logged) =>
  act("Picking…", "cherry_pick", { name: c.commit }, `Picked ${c.short} onto the branch`);

export const revertCommit = (c: Logged) =>
  act("Reverting…", "revert", { name: c.commit }, `Reverted ${c.short} in a new commit`);

export type ResetHow = "soft" | "mixed" | "hard";

const RESET_TEXT: Record<ResetHow, string> = {
  soft: "The changes in the commits after it stay, staged.",
  mixed: "The changes in the commits after it stay in the working tree, unstaged.",
  hard: "Every change after it, committed or not, is thrown away. This can't be undone.",
};

export async function resetTo(c: Logged, how: ResetHow) {
  const branch = useReview.getState().refs?.current || "the branch";
  const ok = await ask(`Move ${branch} to ${c.short}?`, RESET_TEXT[how], "Move", how !== "hard");
  if (ok) await act("Moving the branch…", "reset", { name: c.commit, how }, `${branch} is at ${c.short}`);
}

export const tagCommit = (c: Logged, name: string, message: string) =>
  act("Tagging…", "tag", { name, at: c.commit, message }, `Tagged ${c.short} ${name}`);

export const branchAt = (c: Logged, name: string) =>
  act("Making the branch…", "create_branch", { name, from: c.commit }, `On ${name}`);

export const pushTag = (name: string) => act("Pushing the tag…", "push_tag", { name }, `Pushed ${name}`);

export async function deleteTag(name: string) {
  const ok = await ask(`Delete the tag ${name}?`, "Only here: a copy already pushed stays on the remote.", "Delete");
  if (ok) await act("Deleting the tag…", "delete_tag", { name }, `Deleted ${name}`);
}
