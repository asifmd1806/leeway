// What the Changes view changes in the repository: staging files, throwing changes away, committing and pushing
// (leeway_core::git::work through the `review` command, on the computer the folder is on). The status here says how
// much of each changed file is staged; the comparison on screen (store/compare.ts) still lists the files and their
// diffs.

import { create } from "zustand";
import { invoke } from "@/lib/transport";
import { ask } from "./app";
import { compare, startReview, useReview, type DiffLine, type FileChange } from "./compare";
import { toast } from "./toast";

export type Staged = "all" | "some" | "none";

export interface GitEntry {
  path: string;
  old_path?: string;
  staged: Staged;
  untracked: boolean;
  conflicted: boolean;
}

export interface GitStatus {
  branch: string | null;
  head: string | null;
  upstream: string | null;
  ahead: number;
  behind: number;
  files: GitEntry[];
}

interface Committed {
  commit: string;
  short: string;
  amend: boolean;
  pushed: boolean | null;
  push_error?: string;
}

// Which changed lines of a file are unstaged additions (working tree numbers) and staged removals (HEAD numbers).
export interface LineStates {
  unstaged_adds: number[];
  staged_dels: number[];
}

interface Git {
  folder: string | null; // the folder the status is of
  status: GitStatus | null;
  lines: Record<string, LineStates | "loading" | "failed">; // by path, for files partly staged
  busy: string | null; // what is running, such as "Committing…"
  message: string; // the commit message being written
  amend: boolean;
}

export const useGit = create<Git>(() => ({
  folder: null,
  status: null,
  lines: {},
  busy: null,
  message: "",
  amend: false,
}));

const get = useGit.getState;
const set = useGit.setState;
const call = <T>(action: string, args: Record<string, unknown> = {}) =>
  invoke<T>("review", { action, args: { folder: useReview.getState().folder, ...args } });

let gen = 0;

// Read again how much of each file is staged.
export async function refreshStatus() {
  const folder = useReview.getState().folder;
  if (!folder) return;
  const mine = ++gen;
  try {
    const status = await call<GitStatus>("status");
    if (mine === gen) set({ folder, status, lines: {} });
  } catch {
    if (mine === gen) set({ folder, status: null, lines: {} });
  }
}

// How much of several files is staged, as one box: ticked only when all of it is.
export function together(states: (Staged | undefined)[]): Staged {
  const known = states.filter((s): s is Staged => !!s);
  if (!known.length || known.every((s) => s === "none")) return "none";
  return known.every((s) => s === "all") ? "all" : "some";
}

export const entryOf = (path: string) => get().status?.files.find((e) => e.path === path);

// The paths git needs for a file: a rename's old path too.
const pathsOf = (paths: string[]) =>
  paths.flatMap((p) => {
    const e = entryOf(p);
    return e?.old_path ? [p, e.old_path] : [p];
  });

// Run one change, then read the status (and the comparison, when the files' contents changed).
async function run(busy: string, action: string, args: Record<string, unknown>, after: "status" | "compare" | "all") {
  if (get().busy) return false;
  set({ busy });
  try {
    await call(action, args);
    return true;
  } catch (e) {
    toast(String(e).replace(/^Error: /, ""), 6000);
    return false;
  } finally {
    set({ busy: null });
    if (after === "all") await startReview(useReview.getState().folder || undefined);
    else if (after === "compare") await compare();
    await refreshStatus();
  }
}

export const stage = (paths: string[]) => run("Staging…", "stage", { paths: pathsOf(paths) }, "status");
export const unstage = (paths: string[]) => run("Unstaging…", "unstage", { paths: pathsOf(paths) }, "status");
export const stageAll = () => run("Staging…", "stage_all", {}, "status");
export const unstageAll = () => run("Unstaging…", "unstage_all", {}, "status");

// Put files back as they are in the last commit, after asking: there is no taking it back.
export async function discard(paths: string[]) {
  if (!paths.length) return;
  const what = paths.length === 1 ? paths[0].split("/").pop() : `${paths.length} files`;
  const ok = await ask(
    `Discard changes to ${what}?`,
    "The files go back to how they are in the last commit. New files are deleted. This can't be undone.",
    "Discard",
  );
  if (ok) await run("Discarding…", "discard", { paths: pathsOf(paths) }, "compare");
}

export const setMessage = (message: string) => set({ message });

// Amend: start from the last commit's message when nothing is written yet.
export async function setAmend(amend: boolean) {
  set({ amend });
  if (!amend || get().message.trim()) return;
  try {
    const last = await call<string>("last_message");
    if (get().amend && !get().message.trim()) set({ message: last });
  } catch {
    // Leave the box empty: an amend with no message keeps the old one.
  }
}

export async function commit(push: boolean) {
  const { message, amend } = get();
  if (get().busy) return;
  set({ busy: push ? "Committing and pushing…" : "Committing…" });
  let done: Committed | null = null;
  try {
    done = await call<Committed>("commit", { message, amend, push });
    set({ message: "", amend: false });
  } catch (e) {
    toast(String(e).replace(/^Error: /, ""), 6000);
  } finally {
    set({ busy: null });
  }
  if (!done) return;
  await startReview(useReview.getState().folder || undefined);
  await refreshStatus();
  const what = done.amend ? `Amended ${done.short}` : `Committed ${done.short}`;
  if (done.pushed === false) toast(`${what}, but the push failed: ${done.push_error || "unknown error"}`, 8000);
  else toast(done.pushed ? `${what} and pushed` : what);
}

export async function push() {
  if (await run("Pushing…", "push", {}, "status")) toast("Pushed");
}

// ---- lines -------------------------------------------------------------------------------------------------------

// Read which lines of a partly staged file are staged (a file staged whole or not at all needs no reading).
export async function loadLines(f: FileChange) {
  const e = entryOf(f.path);
  if (e?.staged !== "some" || get().lines[f.path]) return;
  set((s) => ({ lines: { ...s.lines, [f.path]: "loading" } }));
  const mine = gen;
  try {
    const states = await call<LineStates>("line_states", { path: f.path, old_path: e.old_path ?? f.old_path ?? null });
    if (mine === gen) set((s) => ({ lines: { ...s.lines, [f.path]: states } }));
  } catch {
    if (mine === gen) set((s) => ({ lines: { ...s.lines, [f.path]: "failed" } }));
  }
}

// Whether a changed line of the uncommitted changes (the last commit to the working tree) is staged.
export function lineState(path: string, l: DiffLine, g: Git = get()): "staged" | "unstaged" | null {
  if (l.kind === "context" || !g.status) return null;
  const e = g.status.files.find((x) => x.path === path);
  if (!e || e.untracked || e.staged === "none") return "unstaged";
  if (e.staged === "all") return "staged";
  const st = g.lines[path];
  if (!st || typeof st === "string") return null;
  if (l.kind === "add") return st.unstaged_adds.includes(l.new ?? -1) ? "unstaged" : "staged";
  return st.staged_dels.includes(l.old ?? -1) ? "staged" : "unstaged";
}

export type LineAction = "stage" | "unstage" | "discard";

// Stage, unstage or throw away some changed lines of a file.
export async function lineAction(f: FileChange, action: LineAction, lines: DiffLine[]) {
  const pick = lines.filter((l) => l.kind !== "context");
  if (!pick.length) return;
  if (action === "discard") {
    const n = pick.length;
    const ok = await ask(
      `Discard ${n} line${n === 1 ? "" : "s"}?`,
      `The unstaged changes to ${n === 1 ? "this line" : "these lines"} of ${f.path.split("/").pop()} are thrown away. This can't be undone.`,
      "Discard",
    );
    if (!ok) return;
  }
  const e = entryOf(f.path);
  await run(
    action === "stage" ? "Staging…" : action === "unstage" ? "Unstaging…" : "Discarding…",
    `${action}_lines`,
    {
      path: f.path,
      old_path: e?.old_path ?? f.old_path ?? null,
      adds: pick.filter((l) => l.kind === "add").map((l) => l.new),
      dels: pick.filter((l) => l.kind === "del").map((l) => l.old),
    },
    action === "discard" ? "compare" : "status",
  );
}

// A click on a line's box: stage it or unstage it, and with Shift, do the same to every changed line from the last
// one clicked in this file.
let last: { path: string; line: DiffLine } | null = null;
export function toggleLine(f: FileChange, l: DiffLine, range: boolean, all: DiffLine[]) {
  const st = lineState(f.path, l);
  if (!st) return;
  const action: LineAction = st === "staged" ? "unstage" : "stage";
  let pick = [l];
  if (range && last?.path === f.path) {
    const a = all.indexOf(last.line);
    const b = all.indexOf(l);
    if (a >= 0 && b >= 0) pick = all.slice(Math.min(a, b), Math.max(a, b) + 1);
  }
  last = { path: f.path, line: l };
  void lineAction(f, action, pick);
}
