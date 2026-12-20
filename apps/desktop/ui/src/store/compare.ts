// The review of a repository's changes (the Changes view of a workbench that names it, such as Dev, and the Review changes page): pick a base
// and a side to compare (a branch, a commit, the working tree or the staged changes) and read the diff file by file.
// The git work runs in the backend (leeway_core::git through the `review` command), on the computer the folder is on.
// Only the open session's folders can be reviewed: its working folder and its project's source folders.

import { create } from "zustand";
import { load, save, type Kept } from "@/lib/persisted";
import { invoke } from "@/lib/transport";
import { onSessionOpened, showPage, useApp } from "./app";

export const WORKTREE = ":worktree";
export const INDEX = ":index";
// As a base: nothing, so a repository's first commit shows every file as added.
export const EMPTY = ":empty";

// A commit in a branch's history (the `log` action).
export interface Commit {
  commit: string;
  short: string;
  parents: string[];
  author: string;
  date: number;
  subject: string;
}

// A commit's own changes: from its first parent to it, or from nothing for the first commit.
export const commitSides = (c: Commit) => ({ base: c.parents[0] || EMPTY, target: c.commit, mergeBase: false });

// A branch's history, newest first, a page at a time.
export const readLog = (folder: string, base: string, skip = 0, limit = 50) =>
  call<Commit[]>("log", { folder, base, skip, limit });

// Any comparison, read without changing the one on screen (for a view that shows more than one).
export const readCompare = (folder: string, base: string, target: string, mergeBase: boolean) =>
  call<Compared>("compare", { folder, base, target, merge_base: mergeBase });

export interface ReviewFolder {
  path: string;
  root: string | null; // the repository's top folder, or null when the folder isn't in one
  host: string;
  error?: string;
}

export interface Branch {
  name: string;
  remote: boolean;
  commit: string;
  date: number;
  subject: string;
}

export interface Refs {
  folder: string;
  root: string;
  host: string;
  current: string | null;
  head: string | null;
  branches: Branch[];
  default_base: string | null;
  changed: number;
}

export interface Side {
  ref: string;
  commit: string | null;
}

export interface FileChange {
  path: string;
  old_path?: string;
  status: "added" | "modified" | "deleted" | "renamed" | "copied" | "type" | "untracked" | string;
  additions: number | null;
  deletions: number | null;
  binary: boolean;
}

export interface Compared {
  root: string;
  base: Side;
  target: Side;
  merge_base: string | null;
  files: FileChange[];
  additions: number;
  deletions: number;
  truncated: boolean;
  note?: string;
}

export interface DiffLine {
  kind: "context" | "add" | "del";
  old?: number;
  new?: number;
  text: string;
  no_newline?: boolean;
}

export interface Hunk {
  old_start: number;
  old_lines: number;
  new_start: number;
  new_lines: number;
  section: string;
  lines: DiffLine[];
}

export interface FileDiff {
  path: string;
  old_path?: string;
  binary: boolean;
  hunks: Hunk[];
  truncated: boolean;
}

export interface FileState {
  diff?: FileDiff;
  loading?: boolean;
  error?: string;
  whole?: boolean; // the whole file is shown, not only the lines around the changes
}

export type ReviewLayout = "unified" | "split";

interface Review {
  folders: ReviewFolder[];
  folder: string | null;
  refs: Refs | null;
  base: string;
  target: string;
  mergeBase: boolean;
  compared: Compared | null;
  loading: boolean;
  error: string | null;
  layout: ReviewLayout;
  files: Record<string, FileState>; // by path, for the comparison on screen
  collapsed: Record<string, boolean>;
  selected: string | null; // the file last picked in the list
  ready: boolean; // folders and branches were read for the open session
  ignoreWhitespace: boolean; // diffs leave out changes that only add or remove spaces
}

// Before values had versions these were plain text: "split" or "unified", and "1" or "0".
const LAYOUT: Kept<ReviewLayout> = {
  key: "leeway-review-layout",
  fallback: "unified",
  read: (raw) => (raw === "split" ? "split" : "unified"),
};
const WS: Kept<boolean> = {
  key: "leeway-review-ignore-whitespace",
  fallback: false,
  read: (raw) => raw === true || raw === 1 || raw === "1",
};

export const useReview = create<Review>(() => ({
  folders: [],
  folder: null,
  refs: null,
  base: "",
  target: WORKTREE,
  mergeBase: true,
  compared: null,
  loading: false,
  error: null,
  layout: load(LAYOUT),
  files: {},
  collapsed: {},
  selected: null,
  ready: false,
  ignoreWhitespace: load(WS),
}));

const get = useReview.getState;
const set = useReview.setState;
let gen = 0; // bumped whenever the comparison changes, so late answers are dropped

const call = <T>(action: string, args: Record<string, unknown> = {}) => invoke<T>("review", { action, args });

// How a side reads to a person.
export function sideLabel(ref: string): string {
  if (ref === WORKTREE) return "Working tree";
  if (ref === INDEX) return "Staged changes";
  if (ref === EMPTY) return "Nothing";
  return /^[0-9a-f]{40}$/.test(ref) ? ref.slice(0, 10) : ref;
}

// Read the session's folders and the chosen folder's branches, then compare.
export async function startReview(folder?: string) {
  const mine = ++gen;
  set({ loading: true, error: null });
  try {
    const folders = get().folders.length && !folder ? get().folders : await call<ReviewFolder[]>("folders");
    if (mine !== gen) return;
    const usable = folders.filter((f) => f.root);
    const pick = folder || get().folder || usable[0]?.path || folders[0]?.path || null;
    set({ folders, folder: pick });
    if (!pick) throw "This session has no folder to review.";
    const refs = await call<Refs>("refs", { folder: pick });
    if (mine !== gen) return;
    const keep = get().refs?.folder === refs.folder && get().base;
    // The first time: the uncommitted changes (the last commit to the working tree), or with no commit yet, the
    // working tree against the base the backend suggests.
    const base = keep ? get().base : refs.head ? "HEAD" : refs.default_base || refs.current || "HEAD";
    set({ refs, base, target: keep ? get().target : WORKTREE, mergeBase: keep ? get().mergeBase : false, ready: true });
    await compare();
  } catch (e) {
    if (mine === gen) set({ loading: false, error: String(e), compared: null });
  }
}

export async function compare() {
  const mine = ++gen;
  const s = get();
  if (!s.folder || !s.base) return;
  set({ loading: true, error: null, files: {} });
  try {
    const compared = await call<Compared>("compare", {
      folder: s.folder,
      base: s.base,
      target: s.target,
      merge_base: s.mergeBase,
    });
    if (mine !== gen) return;
    set({ compared, loading: false, selected: compared.files.some((f) => f.path === s.selected) ? s.selected : null });
  } catch (e) {
    if (mine === gen) set({ loading: false, error: String(e), compared: null });
  }
}

export function setSides(sides: { base?: string; target?: string; mergeBase?: boolean }) {
  set({
    base: sides.base ?? get().base,
    target: sides.target ?? get().target,
    mergeBase: sides.mergeBase ?? get().mergeBase,
  });
  void compare();
}

// Swap base and compare; the working tree and the index can only be compared to, so they stay on the right.
export function swapSides() {
  const { base, target } = get();
  if (target === WORKTREE || target === INDEX) return;
  setSides({ base: target, target: base });
}

export function setLayout(layout: ReviewLayout) {
  save(LAYOUT, layout);
  set({ layout });
}

export function toggleCollapsed(path: string) {
  set((s) => ({ collapsed: { ...s.collapsed, [path]: !s.collapsed[path] } }));
}

// Fold or open every file's diff at once.
export function setAllCollapsed(paths: string[], collapsed: boolean) {
  set({ collapsed: collapsed ? Object.fromEntries(paths.map((p) => [p, true])) : {} });
}

// Leave out changes that only touch spaces: every diff is read again.
export function setIgnoreWhitespace(on: boolean) {
  save(WS, on);
  set({ ignoreWhitespace: on, files: {} });
}

// Read the diff of every listed file that isn't read yet (for searching the changes), a few at a time.
export async function loadAll(limit = 300) {
  const files = (get().compared?.files || []).filter((f) => !f.binary).slice(0, limit);
  const todo = files.filter((f) => !get().files[f.path]);
  for (let i = 0; i < todo.length; i += 6) await Promise.all(todo.slice(i, i + 6).map((f) => loadFile(f.path)));
}

export function selectFile(path: string) {
  set((s) => ({ selected: path, collapsed: { ...s.collapsed, [path]: false } }));
}

// One file's diff, read when its card first comes into view (or again with the whole file).
export async function loadFile(path: string, whole?: boolean) {
  const s = get();
  const f = s.compared?.files.find((x) => x.path === path);
  if (!f || !s.folder) return;
  const cur = s.files[path];
  if (cur?.loading || (cur?.diff && (whole === undefined || whole === cur.whole))) return;
  const mine = gen;
  const ws = s.ignoreWhitespace;
  const stale = () => mine !== gen || get().ignoreWhitespace !== ws;
  const w = whole ?? cur?.whole ?? false;
  set((st) => ({ files: { ...st.files, [path]: { ...st.files[path], loading: true, whole: w } } }));
  try {
    const diff = await call<FileDiff>("file", {
      folder: s.folder,
      base: s.base,
      target: s.target,
      merge_base: s.mergeBase,
      path: f.path,
      old_path: f.old_path ?? null,
      untracked: f.status === "untracked",
      context: w ? 1_000_000 : 3,
      ignore_whitespace: s.ignoreWhitespace,
    });
    if (stale()) return;
    set((st) => ({ files: { ...st.files, [path]: { diff, whole: w } } }));
  } catch (e) {
    if (stale()) return;
    set((st) => ({ files: { ...st.files, [path]: { error: String(e), whole: w } } }));
  }
}

// The Review changes button: the review page in the main column.
export function openReview() {
  showPage({ kind: "review" });
  if (!get().ready) void startReview();
  else void compare();
}

// The agent changed something (a tool ran, a turn ended): read the list of files again, unless the review page is
// open, where the person is reading the diffs and a refresh would move them.
export function refreshReview() {
  if (get().ready && useApp.getState().page?.kind !== "review") void compare();
}

export function closeReview() {
  if (useApp.getState().page?.kind === "review") showPage(null);
}

let started = false;
export function startReviewStore() {
  if (started) return;
  started = true;
  // A new session may have other folders: start over.
  onSessionOpened(() => {
    gen++;
    set({
      folders: [],
      folder: null,
      refs: null,
      compared: null,
      files: {},
      collapsed: {},
      selected: null,
      ready: false,
      error: null,
      loading: false,
    });
    closeReview();
  });
}
