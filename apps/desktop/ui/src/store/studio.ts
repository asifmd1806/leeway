// The Studio workbench's Edit panel (the backend's `studio` command; docs/workbenches.md#studio): the edits of the
// open session's project, the shown edit's lanes and clips, and the person's changes to it. A change goes through the
// same undo history as the agent's, so Undo here takes back the agent's last change too, and the chat's undo the
// person's. Read when the Edit view shows and after each of the agent's tool calls.
import { create } from "zustand";
import { invoke } from "@/lib/transport";
import { addToInput, useApp } from "@/store/app";
import { toast } from "@/store/toast";

export interface Clip {
  id: string;
  name: string;
  start: number;
  duration: number;
  on: boolean;
  slips: boolean;
  effects: string[];
}

export interface Lane {
  id: string;
  kind: "video" | "audio" | "text" | "sticker" | "effect" | "camera" | "other";
  main: boolean;
  name: string | null;
  muted: boolean;
  hidden: boolean;
  locked: boolean;
  clips: Clip[];
}

export interface EditState {
  revision: number;
  name: string;
  duration: number;
  fps: number;
  width: number;
  height: number;
  can_undo: boolean;
  can_redo: boolean;
  lanes: Lane[];
  transitions: { clip: string; lane: string; name: string; start: number; end: number }[];
}

export interface Listed {
  name: string;
  folder: string;
  duration: number;
}

export type Change =
  | { kind: "move"; moves: { clip: string; lane: string; start: number }[] }
  | { kind: "trim"; clip: string; edge: "start" | "end"; time: number }
  | { kind: "slip"; clip: string; by: number }
  | { kind: "split"; clips: string[]; at: number }
  | { kind: "delete"; clips: string[]; ripple?: boolean }
  | { kind: "enable"; clips: string[]; on: boolean }
  | { kind: "add"; path: string }
  | { kind: "undo" }
  | { kind: "redo" };

// A file in the Media panel: footage, sound or a picture in the project.
export interface MediaRow {
  path: string;
  name: string;
  folder: string;
  kind: "video" | "sound" | "picture";
  width: number | null;
  height: number | null;
  duration: number | null;
  size: number;
  video_codec?: string | null;
  audio_codec?: string | null;
  fps?: number | null;
  used: boolean;
}

// A file in the Exports panel. `running` is how far along a movie being written is, 0 to 1.
export interface ExportRow {
  path: string;
  name: string;
  kind: "video" | "sound" | "picture" | "other";
  size: number;
  modified: number | null;
  width: number | null;
  height: number | null;
  duration: number | null;
  edit: string | null;
  lufs: number | null;
  running: number | null;
}

interface Studio {
  project: string;
  edits: Listed[] | null;
  folder: string; // the shown edit
  edit: EditState | null;
  error: string | null;
  busy: boolean; // a change is on its way
  media: MediaRow[] | null;
  exports: ExportRow[] | null;
}

export const useStudio = create<Studio>(() => ({
  project: "",
  edits: null,
  folder: "",
  edit: null,
  error: null,
  busy: false,
  media: null,
  exports: null,
}));

const project = () => useApp.getState().projectId || "";
const call = <T>(action: string, args: Record<string, unknown> = {}) =>
  invoke<T>("studio", { action, args: { project: project(), ...args } });

// The edit each project showed last, so the panel opens on it again.
const shownKey = (p: string) => `leeway.studio.edit.${p}`;

let gen = 0;
export async function loadEdits() {
  const pr = project();
  const mine = ++gen;
  if (!pr) return useStudio.setState({ project: "", edits: null, folder: "", edit: null, error: null });
  if (useStudio.getState().project !== pr)
    useStudio.setState({ project: pr, edits: null, folder: "", edit: null, error: null, media: null, exports: null });
  try {
    const { edits } = await call<{ edits: Listed[] }>("edits");
    if (mine !== gen) return;
    const s = useStudio.getState();
    const kept = [s.folder, localStorage.getItem(shownKey(pr)) || ""].find(
      (f) => f && edits.some((e) => e.folder === f),
    );
    const folder = kept || edits[0]?.folder || "";
    useStudio.setState({ edits, folder, error: null, ...(folder ? {} : { edit: null }) });
    if (folder) await loadEdit(folder, mine);
  } catch (e) {
    if (mine === gen) useStudio.setState({ error: String(e) });
  }
}

async function loadEdit(folder: string, mine = ++gen) {
  try {
    const edit = await call<EditState>("state", { edit: folder });
    if (mine === gen) useStudio.setState({ edit, folder, error: null });
  } catch (e) {
    if (mine === gen) useStudio.setState({ error: String(e) });
  }
}

export function showEdit(folder: string) {
  localStorage.setItem(shownKey(project()), folder);
  useStudio.setState({ folder, edit: null });
  void loadEdit(folder);
}

// The person's change to the shown edit. A change on an edit the agent changed meanwhile is refused; the panel then
// shows the edit as it is now.
export async function change(c: Change): Promise<boolean> {
  const s = useStudio.getState();
  if (!s.edit || s.busy) return false;
  useStudio.setState({ busy: true });
  const mine = ++gen;
  try {
    const edit = await call<EditState>("change", { edit: s.folder, revision: s.edit.revision, change: c });
    if (mine === gen) useStudio.setState({ edit, error: null });
    return true;
  } catch (e) {
    toast(String(e));
    void loadEdit(s.folder);
    return false;
  } finally {
    useStudio.setState({ busy: false });
  }
}

// What the engine plays: one of the project's edits (its folder's name under edits/), or a media file in the project
// (absolute or under its folder) the web view can't play.
export type Source = { edit: string } | { file: string };

// The frame at `time` as a JPEG data address, its short side `size` pixels at most.
export const frameOf = (src: Source, time: number, size: number) =>
  call<{ picture: string; width: number; height: number; missing: string }>("frame", {
    ...src,
    time: Math.round(time),
    size: Math.round(size),
  });

// The sound from `from` for `length` microseconds, as a WAV data address.
export const soundOf = (src: Source, from: number, length: number) =>
  call<{ sound: string }>("sound", { ...src, from: Math.round(from), length: Math.round(length) }).then((r) => r.sound);

// A media file's size and length, as the engine plays it.
export const fileState = (file: string) => call<EditState>("state", { file });

// A clip's pictures and sound wave on the timeline. A tile's picture is left out when its key was in `have`; a
// tile with no key shows a stand-in until its own picture is read. Wave levels are 0 to 100, a column each from
// `first`; `under` is a video clip's own sound, drawn under its pictures.
export interface ClipLook {
  id: string;
  tiles: { left: number; width: number; key: string | null; picture: string | null }[];
  wave: { first: number; levels: number[]; under: boolean; muted: boolean } | null;
}

// The pictures and sound waves of the clips in view, at `scale` pixels a microsecond; ask again while `pending`.
export const looksAt = (
  folder: string,
  clips: { id: string; width: number; from: number; to: number }[],
  scale: number,
  height: number,
  have: string[],
) => call<{ clips: ClipLook[]; pending: boolean }>("looks", { edit: folder, clips, scale, height, have });

// Names a clip in the message box, for the agent: `@clip:EDIT/CLIP`.
export function nameInChat(clip: string) {
  addToInput(`@clip:${useStudio.getState().folder}/${clip}`);
}

// The project's footage, sound and pictures, marked with whether the shown edit has each.
let mediaGen = 0;
export async function loadMedia() {
  const mine = ++mediaGen;
  if (!project()) return useStudio.setState({ media: null });
  try {
    const { media } = await call<{ media: MediaRow[] }>("media", { edit: useStudio.getState().folder || undefined });
    if (mine === mediaGen) useStudio.setState({ media });
  } catch (e) {
    if (mine === mediaGen) useStudio.setState({ media: [], error: String(e) });
  }
}

// The files in the project's exports folder, the newest first.
let exportsGen = 0;
export async function loadExports() {
  const mine = ++exportsGen;
  if (!project()) return useStudio.setState({ exports: null });
  try {
    const { exports } = await call<{ exports: ExportRow[] }>("exports");
    if (mine === exportsGen) useStudio.setState({ exports });
  } catch (e) {
    if (mine === exportsGen) useStudio.setState({ exports: [], error: String(e) });
  }
}

// Puts a whole file at the end of its lane in the shown edit.
export async function addToEdit(path: string) {
  if (!useStudio.getState().edit) await loadEdits();
  const s = useStudio.getState();
  if (!s.edit) return toast("There's no edit to add it to. Ask the agent to make one.");
  if (await change({ kind: "add", path })) {
    toast(`Added to the end of ${s.edit.name}`);
    void loadMedia();
  }
}

// The SSH host the open session's project is on, or "" when it is on this computer.
export function useProjectHost() {
  return useApp((s) => {
    const p = s.projects.find((p) => p.id === s.projectId);
    return p?.workdir.kind === "ssh" ? p.workdir.host || "" : "";
  });
}

// Copies an export from the project's host into this computer's Downloads folder.
export async function download(path: string, name: string) {
  toast(`Downloading ${name}…`);
  try {
    const { saved } = await call<{ saved: string }>("download", { path });
    toast(`Saved ${saved.split(/[\\/]/).pop() || name} to Downloads.`);
  } catch (e) {
    toast(String(e), 8000);
  }
}
