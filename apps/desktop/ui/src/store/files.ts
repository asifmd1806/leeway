// The Files view, in every session's side panel: the open session's folders as a tree, the file previewed beside it
// (`peek`), and the files open in tabs of their own. Folders and
// files are read and saved by the backend's `files` command (crates/leeway-app/src/files.rs), on whichever computer
// the folder is on, so the window only ever names a folder (a root) and a path inside it. A file that changes on
// disk while it is open, say because the agent edited it, is read again when it has no unsaved changes; when it has
// some, the editor says so and saving asks before it overwrites the agent's version.

import { create } from "zustand";
import { invoke } from "@/lib/transport";
import { toast } from "./toast";
import { ask, onSessionActivity, onSessionOpened } from "./app";

export interface RootInfo {
  id: number;
  name: string;
  label: string;
  role: string; // working or source
  host: string; // local, or "ssh host"
}

export interface Entry {
  name: string;
  kind: "dir" | "file" | "other";
  link?: boolean;
  size?: number;
}

export interface Listing {
  entries: Entry[];
  truncated: boolean;
}

export interface Doc {
  key: string; // "root:path"
  root: number;
  path: string;
  size: number;
  version: string; // the version on disk that `text` was read at
  text: string | null; // as read; null when the file isn't opened as text
  crlf: boolean;
  reason?: "binary" | "too_large" | "not_utf8" | string;
  draft: string; // the text in the editor
  tab: boolean; // open in a tab of its own; otherwise only previewed beside the tree
  saving?: boolean;
  changedOnDisk?: boolean; // the file changed on disk while it had unsaved changes
  error?: string;
}

interface Files {
  roots: RootInfo[] | null;
  rootsError: string | null;
  listings: Record<string, Listing>; // "root:path" -> what the folder holds
  listErrors: Record<string, string>;
  open: Record<string, boolean>; // folders shown open in the tree
  docs: Doc[]; // the files open in the editor: in tabs, in tab order, and the one previewed beside the tree
  active: string | null; // the doc shown
  peek: string | null; // the doc previewed beside the tree; none: the tree fills the view
  clip: Clip | null; // what Copy took, for Paste
  query: string; // "Go to file"
  found: { root: number; path: string }[] | null;
  more: boolean;
  preview: Record<string, boolean>; // Markdown files shown rendered
}

// A file or folder that Copy took.
export interface Clip {
  root: number;
  path: string;
  dir: boolean;
}

export const useFiles = create<Files>(() => ({
  roots: null,
  rootsError: null,
  listings: {},
  listErrors: {},
  open: {},
  docs: [],
  active: null,
  peek: null,
  clip: null,
  query: "",
  found: null,
  more: false,
  preview: {},
}));

const get = useFiles.getState;
const set = useFiles.setState;

export const keyOf = (root: number, path: string) => `${root}:${path}`;
export const isDirty = (d: Doc) => d.text != null && d.draft !== d.text;

let gen = 0; // bumped when the session changes, so late answers are dropped

const files = <T>(action: string, args: Record<string, unknown> = {}) => invoke<T>("files", { action, args });

export async function loadRoots() {
  const mine = gen;
  try {
    const roots = await files<RootInfo[]>("roots");
    if (mine !== gen) return;
    set({ roots, rootsError: null });
    // Open the working folder's top level.
    for (const r of roots) if (r.role === "working" || roots.length === 1) await openDir(r.id, "", true);
  } catch (e) {
    if (mine === gen) set({ roots: [], rootsError: String(e) });
  }
}

// An absolute path (as a reply writes it) as one of the session's folders and the path inside it; the deepest folder
// that holds it wins. Null when none does, or the folders aren't loaded yet.
export function locateFile(abs: string): { root: number; path: string } | null {
  const norm = (p: string) => p.replace(/\\/g, "/").replace(/\/+$/, "");
  const want = norm(abs);
  let best: { root: number; path: string; len: number } | null = null;
  for (const r of get().roots || []) {
    const base = norm(r.host === "local" ? r.label : r.label.replace(/^[^:]*:/, ""));
    if (base && want.startsWith(`${base}/`) && (!best || base.length > best.len))
      best = { root: r.id, path: want.slice(base.length + 1), len: base.length };
  }
  return best && { root: best.root, path: best.path };
}

async function list(root: number, path: string) {
  const key = keyOf(root, path);
  const mine = gen;
  try {
    const l = await files<Listing>("list", { root, path });
    if (mine !== gen) return;
    set((s) => {
      const listErrors = { ...s.listErrors };
      delete listErrors[key];
      return { listings: { ...s.listings, [key]: l }, listErrors };
    });
  } catch (e) {
    if (mine === gen) set((s) => ({ listErrors: { ...s.listErrors, [key]: String(e) } }));
  }
}

export async function openDir(root: number, path: string, open = true) {
  const key = keyOf(root, path);
  set((s) => ({ open: { ...s.open, [key]: open } }));
  if (open && !get().listings[key]) await list(root, path);
}

export const toggleDir = (root: number, path: string) => openDir(root, path, !get().open[keyOf(root, path)]);

// Lists again every folder shown open, so new and removed files show.
export async function refreshTree() {
  const s = get();
  const shown = Object.entries(s.open)
    .filter(([, o]) => o)
    .map(([k]) => k);
  await Promise.all(
    shown.map((k) => {
      const i = k.indexOf(":");
      return list(Number(k.slice(0, i)), k.slice(i + 1));
    }),
  );
}

function patch(key: string, p: Partial<Doc>) {
  set((s) => ({ docs: s.docs.map((d) => (d.key === key ? { ...d, ...p } : d)) }));
}

interface Read {
  path: string;
  size: number;
  version: string;
  text: string | null;
  crlf: boolean;
  reason?: string;
}

// Reads a file into `docs` unless it is there already; whether it is (now) there.
async function load(root: number, path: string, tab: boolean): Promise<boolean> {
  const key = keyOf(root, path);
  const had = get().docs.find((d) => d.key === key);
  if (had) {
    if (tab && !had.tab) patch(key, { tab: true });
    return true;
  }
  const mine = gen;
  try {
    const r = await files<Read>("read", { root, path });
    if (mine !== gen) return false;
    const doc: Doc = {
      key,
      root,
      path,
      size: r.size,
      version: r.version,
      text: r.text,
      crlf: r.crlf,
      reason: r.reason,
      draft: r.text ?? "",
      tab,
    };
    set((s) => (s.docs.some((d) => d.key === key) ? {} : { docs: [...s.docs, doc] }));
    if (tab) patch(key, { tab: true });
    return true;
  } catch (e) {
    toast(String(e), 6000);
    return false;
  }
}

// Opens a file in a tab of its own.
export async function openFile(root: number, path: string) {
  if (await load(root, path, true)) set({ active: keyOf(root, path) });
}

// The previewed file goes, unless it is also in a tab. One with unsaved changes moves to a tab, so nothing is lost.
function dropPeek() {
  const d = get().docs.find((x) => x.key === get().peek);
  set({ peek: null });
  if (!d || d.tab) return;
  if (isDirty(d)) {
    patch(d.key, { tab: true });
    toast(`${d.path.split("/").pop()} has unsaved changes, so it stays open in a tab.`, 4000);
  } else set((s) => ({ docs: s.docs.filter((x) => x.key !== d.key) }));
}

// Previews a file beside the tree (a click on it in the Files view).
export async function peekFile(root: number, path: string) {
  const key = keyOf(root, path);
  if (get().peek === key) return;
  if (!(await load(root, path, false))) return;
  if (get().peek !== key) dropPeek();
  set({ peek: key });
}

// Closes the preview: the tree fills the view again.
export function closePeek() {
  dropPeek();
}

export function edit(key: string, draft: string) {
  patch(key, { draft });
}

export async function closeDoc(key: string) {
  const d = get().docs.find((x) => x.key === key);
  if (!d) return;
  // Still previewed beside the tree: only its tab closes.
  if (get().peek === key) {
    set((s) => {
      const tabs = s.docs.filter((x) => x.tab);
      const i = tabs.findIndex((x) => x.key === key);
      const rest = tabs.filter((x) => x.key !== key);
      return {
        docs: s.docs.map((x) => (x.key === key ? { ...x, tab: false } : x)),
        active: s.active === key ? (rest[Math.min(i, rest.length - 1)]?.key ?? null) : s.active,
      };
    });
    return;
  }
  if (
    isDirty(d) &&
    !(await ask(
      `Close ${d.path.split("/").pop()}?`,
      "It has changes that aren't saved. Closing it drops them.",
      "Close without saving",
    ))
  )
    return;
  set((s) => {
    const tabs = s.docs.filter((x) => x.tab);
    const i = tabs.findIndex((x) => x.key === key);
    const rest = tabs.filter((x) => x.key !== key);
    const active = s.active === key ? (rest[Math.min(i, rest.length - 1)]?.key ?? null) : s.active;
    return { docs: s.docs.filter((x) => x.key !== key), active };
  });
}

interface Saved {
  saved: boolean;
  conflict: boolean;
  version: string;
}

export async function save(key: string, force = false) {
  const d = get().docs.find((x) => x.key === key);
  if (!d || d.text == null || d.saving) return;
  if (!isDirty(d) && !force) return;
  const draft = d.draft;
  patch(key, { saving: true, error: undefined });
  try {
    const r = await files<Saved>("save", {
      root: d.root,
      path: d.path,
      text: draft,
      crlf: d.crlf,
      version: d.version,
      force,
    });
    if (r.conflict) {
      patch(key, { saving: false, changedOnDisk: true });
      const yes = await ask(
        `${d.path.split("/").pop()} changed on disk`,
        "It was changed since you opened it, perhaps by the agent. Saving replaces that version with yours.",
        "Save mine",
      );
      if (yes) await save(key, true);
      return;
    }
    patch(key, { saving: false, text: draft, version: r.version, changedOnDisk: false });
  } catch (e) {
    patch(key, { saving: false, error: String(e) });
    toast(String(e), 6000);
  }
}

// Reads a file again: drops unsaved changes when `discard`, otherwise only when there are none.
export async function reload(key: string, discard = false) {
  const d = get().docs.find((x) => x.key === key);
  if (!d) return;
  const mine = gen;
  try {
    const r = await files<Read>("read", { root: d.root, path: d.path });
    if (mine !== gen) return;
    const cur = get().docs.find((x) => x.key === key);
    if (!cur || r.version === cur.version) {
      if (cur && discard) patch(key, { draft: cur.text ?? "", changedOnDisk: false });
      return;
    }
    if (isDirty(cur) && !discard) {
      patch(key, { changedOnDisk: true });
      return;
    }
    patch(key, {
      text: r.text,
      draft: r.text ?? "",
      version: r.version,
      size: r.size,
      crlf: r.crlf,
      reason: r.reason,
      changedOnDisk: false,
    });
  } catch (e) {
    // Gone or moved: say so on the file, keep what is in the editor.
    patch(key, { error: String(e) });
  }
}

// `shown` is whether the preview shows now, for a file whose preview shows before it is first toggled (subtitles).
export function togglePreview(key: string, shown?: boolean) {
  set((s) => ({ preview: { ...s.preview, [key]: !(shown ?? s.preview[key]) } }));
}

// Copy: remembers a file or folder for Paste.
export function copyEntry(root: number, path: string, dir: boolean) {
  set({ clip: { root, path, dir } });
}

// Paste: copies what Copy took into the folder `dir` of `root` (a copy of a name already there gets " copy" added),
// then shows the folder open with the copy in it.
export async function pasteInto(root: number, dir: string) {
  const clip = get().clip;
  if (!clip) return;
  const mine = gen;
  try {
    await files<{ path: string }>("copy", { root: clip.root, path: clip.path, dir: clip.dir, to_root: root, to: dir });
    if (mine !== gen) return;
    set((s) => ({ open: { ...s.open, [keyOf(root, dir)]: true } }));
    await list(root, dir);
  } catch (e) {
    if (mine === gen) toast(String(e), 6000);
  }
}

// A file's or folder's full path on its computer, for Copy path.
export function fullPath(root: number, path: string): string {
  const r = get().roots?.find((x) => x.id === root);
  if (!r) return path;
  const base = (r.host === "local" ? r.label : r.label.replace(/^[^:/\\]*:(?=\/)/, "")).replace(/[\\/]+$/, "");
  const sep = r.host === "local" && /\\/.test(base) && !base.includes("/") ? "\\" : "/";
  return path ? `${base}${sep}${path.split("/").join(sep)}` : base;
}

let findTimer = 0;
export function setQuery(query: string) {
  set({ query });
  clearTimeout(findTimer);
  if (!query.trim()) {
    set({ found: null, more: false });
    return;
  }
  const mine = gen;
  findTimer = window.setTimeout(async () => {
    try {
      const r = await files<{ found: { root: number; path: string }[]; more: boolean }>("find", { query });
      if (mine !== gen || get().query !== query) return;
      set({ found: r.found, more: r.more });
    } catch (e) {
      if (mine === gen) toast(String(e), 6000);
    }
  }, 160);
}

let started = false;
export function startFiles() {
  if (started) return;
  started = true;
  onSessionOpened(() => {
    gen++;
    set({
      roots: null,
      rootsError: null,
      listings: {},
      listErrors: {},
      open: {},
      docs: [],
      active: null,
      peek: null,
      clip: null,
      query: "",
      found: null,
      more: false,
      preview: {},
    });
  });
  // The agent may have written files: list the open folders again and read open files that changed.
  onSessionActivity((kind) => {
    if (kind !== "tool_end" && kind !== "idle") return;
    if (get().roots == null) return;
    void refreshTree();
    for (const d of get().docs) void reload(d.key);
  });
  // Closing or reloading the window with unsaved changes asks first.
  window.addEventListener("beforeunload", (e) => {
    if (get().docs.some(isDirty)) e.preventDefault();
  });
}
