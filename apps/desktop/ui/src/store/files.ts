// The Files view, in every session's side panel: the open session's folders as a tree, and the files open in its editor. Folders and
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
  docs: Doc[]; // the files open in the editor, in tab order
  active: string | null; // the doc shown
  query: string; // "Go to file"
  found: { root: number; path: string }[] | null;
  more: boolean;
  preview: Record<string, boolean>; // Markdown files shown rendered
}

export const useFiles = create<Files>(() => ({
  roots: null,
  rootsError: null,
  listings: {},
  listErrors: {},
  open: {},
  docs: [],
  active: null,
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
    if (base && want.startsWith(`${base}/`) && (!best || base.length > best.len)) best = { root: r.id, path: want.slice(base.length + 1), len: base.length };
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
  const shown = Object.entries(s.open).filter(([, o]) => o).map(([k]) => k);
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

export async function openFile(root: number, path: string) {
  const key = keyOf(root, path);
  if (get().docs.some((d) => d.key === key)) {
    set({ active: key });
    return;
  }
  const mine = gen;
  try {
    const r = await files<Read>("read", { root, path });
    if (mine !== gen) return;
    const doc: Doc = { key, root, path, size: r.size, version: r.version, text: r.text, crlf: r.crlf, reason: r.reason, draft: r.text ?? "" };
    set((s) => (s.docs.some((d) => d.key === key) ? { active: key } : { docs: [...s.docs, doc], active: key }));
  } catch (e) {
    toast(String(e), 6000);
  }
}

export function edit(key: string, draft: string) {
  patch(key, { draft });
}

export async function closeDoc(key: string) {
  const d = get().docs.find((x) => x.key === key);
  if (!d) return;
  if (isDirty(d) && !(await ask(`Close ${d.path.split("/").pop()}?`, "It has changes that aren't saved. Closing it drops them.", "Close without saving"))) return;
  set((s) => {
    const i = s.docs.findIndex((x) => x.key === key);
    const docs = s.docs.filter((x) => x.key !== key);
    const active = s.active === key ? (docs[Math.min(i, docs.length - 1)]?.key ?? null) : s.active;
    return { docs, active };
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
    const r = await files<Saved>("save", { root: d.root, path: d.path, text: draft, crlf: d.crlf, version: d.version, force });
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
    patch(key, { text: r.text, draft: r.text ?? "", version: r.version, size: r.size, crlf: r.crlf, reason: r.reason, changedOnDisk: false });
  } catch (e) {
    // Gone or moved: say so on the file, keep what is in the editor.
    patch(key, { error: String(e) });
  }
}

// `shown` is whether the preview shows now, for a file whose preview shows before it is first toggled (subtitles).
export function togglePreview(key: string, shown?: boolean) {
  set((s) => ({ preview: { ...s.preview, [key]: !(shown ?? s.preview[key]) } }));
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
    set({ roots: null, rootsError: null, listings: {}, listErrors: {}, open: {}, docs: [], active: null, query: "", found: null, more: false, preview: {} });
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
