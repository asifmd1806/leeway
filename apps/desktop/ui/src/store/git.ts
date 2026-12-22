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
  // A merge, rebase, cherry-pick or revert that stopped on a conflict.
  underway?: { kind: "merge" | "rebase" | "cherry-pick" | "revert"; what?: string };
}

interface Committed {
  commit: string;
  short: string;
  amend: boolean;
  pushed: boolean | null;
  push_error?: string;
  record?: UndoRecord | null;
  // What the commit hooks said to the person.
  hook_messages?: string[];
}

// What a change that moved a branch or HEAD did, enough for the backend to take it back or do it again.
export type UndoRecord = { kind: string; label?: string } & Record<string, unknown>;

export interface Stash {
  index: number;
  message: string;
  date: number;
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
  stashes: Stash[];
  done: UndoRecord[]; // changes that can be undone, the last one last
  undone: UndoRecord[]; // changes undone that can be done again
  busy: string | null; // what is running, such as "Committing…"
  message: string; // the commit message being written
  amend: boolean;
}

export const useGit = create<Git>(() => ({
  folder: null,
  status: null,
  lines: {},
  stashes: [],
  done: [],
  undone: [],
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
    const [status, stashes] = await Promise.all([
      call<GitStatus>("status"),
      call<Stash[]>("stashes").catch(() => [] as Stash[]),
    ]);
    if (mine !== gen) return;
    // Undo belongs to one repository.
    const moved = get().folder !== folder ? { done: [], undone: [] } : {};
    set({ folder, status, stashes, lines: {}, ...moved });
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
export async function run(
  busy: string,
  action: string,
  args: Record<string, unknown>,
  after: "status" | "compare" | "all",
) {
  if (get().busy) return false;
  set({ busy });
  try {
    const answer = await call<{ record?: UndoRecord | null } | null>(action, args);
    if (answer?.record) remember(answer.record);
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
    if (done.record) remember(done.record);
  } catch (e) {
    toast(String(e).replace(/^Error: /, ""), 6000);
  } finally {
    set({ busy: null });
  }
  if (!done) return;
  await startReview(useReview.getState().folder || undefined);
  await refreshStatus();
  const what = done.amend ? `Amended ${done.short}` : `Committed ${done.short}`;
  const said = done.hook_messages?.length ? `\n${done.hook_messages.join("\n")}` : "";
  if (done.pushed === false) toast(`${what}, but the push failed: ${done.push_error || "unknown error"}${said}`, 8000);
  else toast(`${done.pushed ? `${what} and pushed` : what}${said}`, said ? 8000 : undefined);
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
  if (!pick.length || entryOf(f.path)?.conflicted) return;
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

// ---- branches and the remote -------------------------------------------------------------------------------------

const err = (e: unknown) => String(e).replace(/^Error: /, "");

export async function switchBranch(name: string) {
  if (await run("Switching…", "switch", { name }, "all")) toast(`On ${name.replace(/^[^/]+\//, "")}`);
}

// Make a branch where HEAD is and check it out. Resolves to whether it was made.
export const createBranch = (name: string) => run("Making the branch…", "create_branch", { name }, "all");

export const renameBranch = (name: string, to: string) => run("Renaming…", "rename_branch", { name, to }, "all");

// Delete a branch, after asking; when its commits are nowhere else, ask again before deleting them too.
export async function deleteBranch(name: string) {
  if (!(await ask(`Delete ${name}?`, "The branch goes; its commits stay where other branches have them.", "Delete")))
    return;
  if (get().busy) return;
  set({ busy: "Deleting…" });
  let refused = "";
  try {
    const answer = await call<{ record?: UndoRecord | null } | null>("delete_branch", { name, force: false });
    if (answer?.record) remember(answer.record);
  } catch (e) {
    refused = err(e);
  } finally {
    set({ busy: null });
  }
  if (refused && /not fully merged/.test(refused)) {
    const ok = await ask(
      `${name} has commits no other branch has`,
      "Deleting it loses those commits. This can't be undone.",
      "Delete anyway",
    );
    if (ok) await run("Deleting…", "delete_branch", { name, force: true }, "all");
    return;
  }
  if (refused) toast(refused, 6000);
  await startReview(useReview.getState().folder || undefined);
  await refreshStatus();
}

export async function fetchAll() {
  if (await run("Fetching…", "fetch", {}, "all")) toast("Fetched");
}

export type PullHow = "ff" | "rebase" | "merge";
export async function pull(how: PullHow = "ff") {
  if (await run("Pulling…", "pull", { how }, "all")) toast("Pulled");
}

// Merge a branch into the checked-out one, or rebase onto it. A conflict leaves it underway, and the view shows it.
export async function mergeBranch(name: string) {
  if (await run("Merging…", "merge", { name }, "all")) toast(`Merged ${name}`);
}

export async function rebaseOnto(name: string) {
  if (await run("Rebasing…", "rebase", { name }, "all")) toast(`Rebased onto ${name}`);
}

export const continueUnderway = () => run("Continuing…", "continue", {}, "all");

export async function abortUnderway() {
  const u = get().status?.underway;
  if (!u) return;
  const ok = await ask(
    `Stop the ${u.kind}?`,
    `Everything goes back to how it was before the ${u.kind} started, including the conflicts you settled.`,
    "Stop",
  );
  if (ok) await run("Stopping…", "abort", {}, "all");
}

// Settle conflicted files by keeping one side whole.
export const takeSide = (paths: string[], side: "ours" | "theirs") =>
  run("Settling…", "take_side", { paths, side }, "compare");

// ---- undo --------------------------------------------------------------------------------------------------------

const MAX_UNDO = 50;

function remember(r: UndoRecord) {
  set((s) => ({ done: [...s.done, r].slice(-MAX_UNDO), undone: [] }));
}

// What the next undo and redo would take back or do again, for the menu.
export const undoLabel = (r: UndoRecord | undefined) => (r ? String(r.label || describe(r)) : "");

function describe(r: UndoRecord): string {
  if (r.kind === "checkout") return "switching";
  if (r.kind === "branch_create") return `new branch ${r.branch}`;
  if (r.kind === "branch_delete") return `deleting ${r.branch}`;
  if (r.kind === "branch_rename") return `renaming ${r.from}`;
  return "the last change";
}

async function step(dir: "undo" | "redo") {
  const g = get();
  const from = dir === "undo" ? g.done : g.undone;
  const r = from[from.length - 1];
  if (!r || g.busy) return;
  set({ busy: dir === "undo" ? "Undoing…" : "Redoing…" });
  let ok = false;
  try {
    await call("undo" === dir ? "undo" : "redo", { record: r });
    ok = true;
  } catch (e) {
    toast(err(e), 6000);
  } finally {
    set({ busy: null });
  }
  if (ok) {
    set((s) =>
      dir === "undo"
        ? { done: s.done.slice(0, -1), undone: [...s.undone, r] }
        : { undone: s.undone.slice(0, -1), done: [...s.done, r] },
    );
    toast(`${dir === "undo" ? "Undid" : "Redid"} ${undoLabel(r)}`);
  }
  await startReview(useReview.getState().folder || undefined);
  await refreshStatus();
}

export const undo = () => step("undo");
export const redo = () => step("redo");

// ---- stashes -----------------------------------------------------------------------------------------------------

// Put changes aside (only these files, when given), leaving the working tree clean.
export async function stashChanges(paths: string[] = []) {
  if (await run("Stashing…", "stash", { message: "", paths: pathsOf(paths) }, "compare")) toast("Stashed");
}

// Bring a stash's changes back; `keep` leaves it in the list.
export async function unstash(s: Stash, keep: boolean) {
  if (await run("Bringing back…", "unstash", { index: s.index, keep }, "compare"))
    toast(keep ? "Applied the stash" : "Brought back the stash");
}

export async function dropStash(s: Stash) {
  const ok = await ask("Drop this stash?", `${s.message}. Its changes are thrown away. This can't be undone.`, "Drop");
  if (ok) await run("Dropping…", "drop_stash", { index: s.index }, "status");
}

// ---- AI help -----------------------------------------------------------------------------------------------------

// Write the commit message from the staged changes, into the commit box.
export async function aiMessage() {
  if (get().busy) return;
  set({ busy: "Writing the message…" });
  try {
    const message = await call<string>("ai_message");
    set({ message });
  } catch (e) {
    toast(err(e), 6000);
  } finally {
    set({ busy: null });
  }
}

// Stage only the unstaged changes that match a description. Resolves to whether it ran.
export async function aiStage(description: string) {
  if (get().busy) return false;
  set({ busy: "Picking the changes…" });
  let done: { staged: number; of: number } | null = null;
  try {
    done = await call<{ staged: number; of: number }>("ai_stage", { message: description });
  } catch (e) {
    toast(err(e), 6000);
  } finally {
    set({ busy: null });
  }
  await refreshStatus();
  if (done) toast(done.staged ? `Staged ${done.staged} of ${done.of} changes` : "No change matched");
  return !!done;
}
