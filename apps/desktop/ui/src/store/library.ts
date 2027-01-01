import { workspaceScope, workspaceKey } from "@/lib/workspace";
// The Research workbench's paper library (the backend's `library` command; docs/workbenches.md#research): one library
// for every project, kept in ~/.leeway/library. Each project pins the papers it cares about, and those are listed first.
// The list is read when the Library shows, after each of the agent's tool calls (it may have added papers) and after
// each change made here.
import { create } from "zustand";
import { invoke } from "@/lib/transport";
import { useApp } from "@/store/app";
import { toast } from "@/store/toast";

export interface Paper {
  id: string;
  title: string;
  authors: string[];
  year?: number;
  venue?: string;
  arxiv?: string;
  doi?: string;
  url?: string;
  key: string;
  source: "arxiv" | "doi" | "pdf" | "manual" | string;
  added: number;
  pdf: boolean;
  pins?: string[];
  notes: number; // how many notes and highlights the person made on it
}

export interface PaperNote {
  id: string;
  page: number;
  quote?: string;
  text?: string;
  created: number;
}

export interface PaperDetails {
  title: string;
  authors: string[];
  year?: number | null;
  venue?: string;
  arxiv?: string;
  doi?: string;
  url?: string;
}

interface Lib {
  papers: Paper[] | null;
  error: string | null;
  notes: Record<string, PaperNote[]>; // by paper id, read when its tab opens
}

export const useLib = create<Lib>(() => ({ papers: null, error: null, notes: {} }));

export const lib = <T>(action: string, args: Record<string, unknown> = {}) => invoke<T>("library", { action, args });

const project = () => workspaceKey(useApp.getState());

export const isPinned = (p: Paper, pr = project()) => !!pr && !!p.pins?.includes(pr);

// "Vaswani et al.", "Buttenschoen, Morris, Deane" (as the backend writes them for the agent).
export function shortAuthors(a: string[]): string {
  const family = (n: string) => (n.includes(",") ? n.split(",")[0] : n.trim().split(/\s+/).pop() || n).trim();
  if (!a.length) return "";
  if (a.length === 1) return a[0];
  if (a.length <= 3) return a.map(family).join(", ");
  return `${family(a[0])} et al.`;
}

// The line under a paper's title: authors · year · venue · notes.
export function paperLine(p: Paper): string {
  const who = p.source === "pdf" && !p.authors.length ? "Your PDF" : shortAuthors(p.authors);
  const notes = p.notes ? `${p.notes} ${p.notes === 1 ? "note" : "notes"}` : "";
  return [who, p.year ? String(p.year) : "", p.venue || "", notes].filter(Boolean).join(" · ");
}

let gen = 0;
export async function loadLibrary() {
  const mine = ++gen;
  try {
    const r = await lib<{ papers: Paper[] }>("list", { ...(workspaceScope(useApp.getState()) ?? {}) });
    if (mine === gen) useLib.setState({ papers: r.papers, error: null });
  } catch (e) {
    if (mine === gen) useLib.setState({ error: String(e) });
  }
}

function replace(p: Paper) {
  useLib.setState((s) => ({ papers: s.papers ? s.papers.map((x) => (x.id === p.id ? p : x)) : s.papers }));
}

export async function togglePin(p: Paper) {
  const pr = project();
  if (!pr) return toast("Only a project's chats can pin papers.");
  const on = !isPinned(p, pr);
  replace({ ...p, pins: on ? [...(p.pins || []), pr] : (p.pins || []).filter((x) => x !== pr) });
  try {
    await lib("pin", { id: p.id, ...(workspaceScope(useApp.getState()) ?? {}), pinned: on });
  } catch (e) {
    toast(String(e));
  }
  await loadLibrary();
}

export async function addPaper(d: PaperDetails, pdf: string | null): Promise<Paper | null> {
  try {
    const r = await lib<{ paper: Paper; added: boolean }>("add", {
      ...d,
      pdf: pdf || undefined,
      ...(workspaceScope(useApp.getState()) ?? {}),
    });
    toast(r.added ? "Added to the library." : "That paper is already in the library.");
    await loadLibrary();
    return r.paper;
  } catch (e) {
    toast(String(e), 6000);
    return null;
  }
}

export async function editPaper(id: string, d: PaperDetails): Promise<boolean> {
  try {
    replace(await lib<Paper>("edit", { id, ...d }));
    return true;
  } catch (e) {
    toast(String(e), 6000);
    return false;
  }
}

export async function removePaper(id: string) {
  try {
    await lib("remove", { id });
    useLib.setState((s) => ({ papers: s.papers ? s.papers.filter((p) => p.id !== id) : s.papers }));
  } catch (e) {
    toast(String(e), 6000);
  }
}

export async function setPaperPdf(id: string, data: string) {
  try {
    replace(await lib<Paper>("set_pdf", { id, data }));
  } catch (e) {
    toast(String(e), 6000);
  }
}

export async function loadNotes(id: string) {
  try {
    const list = await lib<PaperNote[]>("notes", { id });
    useLib.setState((s) => ({ notes: { ...s.notes, [id]: list } }));
  } catch {
    // the paper may be gone; its tab says so
  }
}

function counted(id: string) {
  const n = useLib.getState().notes[id]?.length ?? 0;
  useLib.setState((s) => ({
    papers: s.papers ? s.papers.map((p) => (p.id === id ? { ...p, notes: n } : p)) : s.papers,
  }));
}

export async function addNote(id: string, page: number, quote: string, text: string) {
  try {
    const n = await lib<PaperNote>("add_note", { id, page, quote, text });
    useLib.setState((s) => ({ notes: { ...s.notes, [id]: [...(s.notes[id] || []), n] } }));
    counted(id);
  } catch (e) {
    toast(String(e), 6000);
  }
}

export async function editNote(id: string, note: string, text: string) {
  try {
    const n = await lib<PaperNote>("edit_note", { id, note, text });
    useLib.setState((s) => ({ notes: { ...s.notes, [id]: (s.notes[id] || []).map((x) => (x.id === note ? n : x)) } }));
  } catch (e) {
    toast(String(e), 6000);
  }
}

export async function removeNote(id: string, note: string) {
  try {
    await lib("remove_note", { id, note });
    useLib.setState((s) => ({ notes: { ...s.notes, [id]: (s.notes[id] || []).filter((x) => x.id !== note) } }));
    counted(id);
  } catch (e) {
    toast(String(e), 6000);
  }
}

// A file the person picked, as base64 for the backend.
export function fileBase64(f: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).replace(/^data:[^,]*,/, ""));
    r.onerror = () => reject(r.error);
    r.readAsDataURL(f);
  });
}
