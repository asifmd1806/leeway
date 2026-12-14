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
  | { kind: "undo" }
  | { kind: "redo" };

interface Studio {
  project: string;
  edits: Listed[] | null;
  folder: string; // the shown edit
  edit: EditState | null;
  error: string | null;
  busy: boolean; // a change is on its way
}

export const useStudio = create<Studio>(() => ({ project: "", edits: null, folder: "", edit: null, error: null, busy: false }));

const project = () => useApp.getState().projectId || "";
const call = <T>(action: string, args: Record<string, unknown> = {}) => invoke<T>("studio", { action, args: { project: project(), ...args } });

// The edit each project showed last, so the panel opens on it again.
const shownKey = (p: string) => `leeway.studio.edit.${p}`;

let gen = 0;
export async function loadEdits() {
  const pr = project();
  const mine = ++gen;
  if (!pr) return useStudio.setState({ project: "", edits: null, folder: "", edit: null, error: null });
  if (useStudio.getState().project !== pr) useStudio.setState({ project: pr, edits: null, folder: "", edit: null, error: null });
  try {
    const { edits } = await call<{ edits: Listed[] }>("edits");
    if (mine !== gen) return;
    const s = useStudio.getState();
    const kept = [s.folder, localStorage.getItem(shownKey(pr)) || ""].find((f) => f && edits.some((e) => e.folder === f));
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

// The frame at `time` as a JPEG data address, its short side `size` pixels at most.
export const frameAt = (folder: string, time: number, size: number) =>
  call<{ picture: string; width: number; height: number; missing: string }>("frame", { edit: folder, time: Math.round(time), size: Math.round(size) });

// The edit's sound from `from` for `length` microseconds, as a WAV data address.
export const soundAt = (folder: string, from: number, length: number) => call<{ sound: string }>("sound", { edit: folder, from: Math.round(from), length: Math.round(length) }).then((r) => r.sound);

// Names a clip in the message box, for the agent: `@clip:EDIT/CLIP`.
export function nameInChat(clip: string) {
  addToInput(`@clip:${useStudio.getState().folder}/${clip}`);
}
