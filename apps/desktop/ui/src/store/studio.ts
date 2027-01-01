import { workspaceScope, workspaceKey } from "@/lib/workspace";
// The Studio workbench's Edit panel (the backend's `studio` command; docs/workbenches.md#studio): the edits of the
// open session's project, the shown edit's lanes and clips, and the person's changes to it. A change goes through the
// same undo history as the agent's, so Undo here takes back the agent's last change too, and the chat's undo the
// person's. Read when the Edit view shows and after each of the agent's tool calls.
import type { PointerEvent as PressEvent } from "react";
import { create } from "zustand";
import { invoke } from "@/lib/transport";
import { addToInput } from "@/store/app";
import { useApp } from "@/store/app/state";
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
  | { kind: "add"; path: string; at?: number; lane?: string }
  | { kind: "transition"; clip: string; name: string }
  | { kind: "transition_length"; clip: string; duration: number }
  | { kind: "remove_transition"; clip: string }
  | { kind: "title"; text: string; at: number }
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
  // When the file last changed, in seconds since 1970.
  modified?: number | null;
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

const project = () => workspaceKey(useApp.getState());
const call = <T>(action: string, args: Record<string, unknown> = {}) =>
  invoke<T>("studio", { action, args: { ...args, ...(workspaceScope(useApp.getState()) ?? {}) } });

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
  const owner = project();
  if (!s.edit || s.busy || s.project !== owner) return false;
  useStudio.setState({ busy: true });
  const mine = ++gen;
  try {
    const edit = await call<EditState>("change", { edit: s.folder, revision: s.edit.revision, change: c });
    if (mine === gen) useStudio.setState({ edit, error: null });
    return true;
  } catch (e) {
    toast(String(e));
    if (project() === owner) void loadEdit(s.folder);
    return false;
  } finally {
    if (project() === owner) useStudio.setState({ busy: false });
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
  const owner = project();
  if (!useStudio.getState().edit) await loadEdits();
  if (project() !== owner) return;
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
    const p = s.spaceId ? s.spaces.find((p) => p.id === s.spaceId) : s.projects.find((p) => p.id === s.projectId);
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

// A transition a cut can take, from Cutlass's shelf.
export interface TransitionOffer {
  id: string;
  name: string;
  group: string;
}

let offers: Promise<TransitionOffer[]> | null = null;
// The transitions there are, read once.
export function transitionOffers(): Promise<TransitionOffer[]> {
  offers ||= call<{ transitions: TransitionOffer[] }>("transitions").then(
    (r) => r.transitions,
    (e) => {
      offers = null;
      throw e;
    },
  );
  return offers;
}

// Starts writing the shown edit as exports/NAME.mp4, its short side `size` pixels (the canvas's when left out). The
// Exports panel shows it being written.
export async function exportEdit(name: string, size?: number): Promise<boolean> {
  const owner = project();
  if (!useStudio.getState().edit) await loadEdits();
  if (project() !== owner) return false;
  const folder = useStudio.getState().folder;
  if (!folder) {
    toast("There's no edit to export. Ask the agent to make one.");
    return false;
  }
  try {
    await call("export", { edit: folder, name, ...(size ? { size } : {}) });
    void loadExports();
    return true;
  } catch (e) {
    toast(String(e), 7000);
    return false;
  }
}

// ---- carrying a file onto the timeline ------------------------------------------------------------------------------

// A file being dragged from the Media or Artifacts panel, where the pointer is. Pointer events, not the browser's
// drag and drop, so it works the same in every window.
export interface Carry {
  path: string;
  name: string;
  x: number;
  y: number;
}

export const useCarry = create<{ carry: Carry | null }>(() => ({ carry: null }));

// Reset scoped data synchronously on ownership changes, before a new render can
// display old Space media or apply an obsolete edit response to another owner.
useApp.subscribe((next, previous) => {
  const owner = workspaceKey(next);
  if (owner === workspaceKey(previous)) return;
  gen++;
  mediaGen++;
  exportsGen++;
  useStudio.setState({
    project: owner,
    edits: null,
    folder: "",
    edit: null,
    error: null,
    busy: false,
    media: null,
    exports: null,
  });
  useCarry.setState({ carry: null });
});

let dropAt: ((c: Carry) => boolean) | null = null;

// Shows a side panel tab by its id (the workbench store sets it): holding a carried file over a tab opens it, so a file
// can go from the Media or Artifacts tab to the Edit tab.
let showTabNow: ((id: string) => void) | null = null;
export function setTabSpring(fn: (id: string) => void) {
  showTabNow = fn;
}
const SPRING_MS = 450;

// The timeline takes what is dropped on it: `fn` answers whether the drop was its.
export function onCarryDrop(fn: (c: Carry) => boolean) {
  dropAt = fn;
  return () => {
    if (dropAt === fn) dropAt = null;
  };
}

// Lets the page's text be selected again, or not while a drag is on (WebKit still reads the prefixed property).
function selectable(on: boolean) {
  const v = on ? "" : "none";
  document.body.style.userSelect = v;
  document.body.style.setProperty("-webkit-user-select", v);
}

// Starts carrying `path` from a pointer press on a row; it is carried once the pointer moves a few pixels, and
// dropped where the pointer is let go.
export function startCarry(e: PressEvent, path: string, name: string) {
  if (e.button !== 0) return;
  const owner = project();
  const from = { x: e.clientX, y: e.clientY };
  let carrying = false;
  let over: string | null = null; // the tab under the pointer
  let spring = 0;
  const move = (m: PointerEvent) => {
    if (!carrying && Math.hypot(m.clientX - from.x, m.clientY - from.y) < 5) return;
    if (!carrying) {
      // A drag selects no text on its way, which would dim the page.
      selectable(false);
      window.getSelection()?.removeAllRanges();
    }
    carrying = true;
    useCarry.setState({ carry: { path, name, x: m.clientX, y: m.clientY } });
    const tab =
      (document.elementFromPoint(m.clientX, m.clientY) as HTMLElement | null)?.closest<HTMLElement>("[data-tab]")
        ?.dataset.tab || null;
    if (tab === over) return;
    over = tab;
    window.clearTimeout(spring);
    if (tab) spring = window.setTimeout(() => showTabNow?.(tab), SPRING_MS);
  };
  const end = (u: PointerEvent) => {
    window.clearTimeout(spring);
    selectable(true);
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", end);
    window.removeEventListener("pointercancel", cancel);
    useCarry.setState({ carry: null });
    if (carrying && dropAt && project() === owner) {
      // The click that ends a drop doesn't open what was carried.
      const swallow = (c: MouseEvent) => c.stopPropagation();
      window.addEventListener("click", swallow, { capture: true });
      window.setTimeout(() => window.removeEventListener("click", swallow, { capture: true }), 0);
      dropAt({ path, name, x: u.clientX, y: u.clientY });
    }
  };
  const cancel = () => {
    window.clearTimeout(spring);
    selectable(true);
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", end);
    window.removeEventListener("pointercancel", cancel);
    useCarry.setState({ carry: null });
  };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", end);
  window.addEventListener("pointercancel", cancel);
}
