// The Studio Media panel's bin (components/studio/MediaView.tsx): the project's folders, which files a place in the
// folder list holds, and the orders the files can be sorted in.
import type { MediaRow } from "@/store/studio";

// Where the bin looks: every file, a folder (with its subfolders), or the files the shown edit uses or doesn't.
export const ALL = "";
export const USED = ":used";
export const UNUSED = ":unused";

export type SortBy = "name" | "newest" | "oldest" | "longest" | "largest" | "kind";
export const SORTS: { value: SortBy; label: string }[] = [
  { value: "name", label: "Name" },
  { value: "newest", label: "Newest" },
  { value: "oldest", label: "Oldest" },
  { value: "longest", label: "Longest" },
  { value: "largest", label: "Largest" },
  { value: "kind", label: "Kind" },
];
const KINDS = ["video", "sound", "picture"];

// A folder in the list: its path, its last part, how deep it is and how many files it and its subfolders hold.
export interface FolderRow {
  path: string;
  name: string;
  depth: number;
  count: number;
}

// The folders the files are in, with the folders above them, in name order so each sits under its parent.
export function tree(media: MediaRow[]): FolderRow[] {
  const all = new Set<string>();
  for (const m of media) {
    const parts = m.folder.split("/").filter(Boolean);
    for (let i = 1; i <= parts.length; i++) all.add(parts.slice(0, i).join("/"));
  }
  return [...all].sort().map((path) => ({
    path,
    name: path.split("/").pop() || path,
    depth: path.split("/").length - 1,
    count: media.filter((m) => inFolder(m, path)).length,
  }));
}

const inFolder = (m: MediaRow, path: string) => m.folder === path || m.folder.startsWith(`${path}/`);

export function inPlace(m: MediaRow, place: string) {
  if (place === ALL) return true;
  if (place === USED) return m.used;
  if (place === UNUSED) return !m.used;
  return inFolder(m, place);
}

// How the bin orders its files; a tie goes by name.
export function order(by: SortBy) {
  const name = (a: MediaRow, b: MediaRow) => a.name.localeCompare(b.name, undefined, { numeric: true });
  const first = (f: (a: MediaRow, b: MediaRow) => number) => (a: MediaRow, b: MediaRow) => f(a, b) || name(a, b);
  switch (by) {
    case "newest":
      return first((a, b) => (b.modified ?? 0) - (a.modified ?? 0));
    case "oldest":
      return first((a, b) => (a.modified ?? 0) - (b.modified ?? 0));
    case "longest":
      return first((a, b) => (b.duration ?? 0) - (a.duration ?? 0));
    case "largest":
      return first((a, b) => b.size - a.size);
    case "kind":
      return first((a, b) => KINDS.indexOf(a.kind) - KINDS.indexOf(b.kind));
    default:
      return name;
  }
}
