// The open session's artifacts: the images, videos, recordings, PDFs, pages and other files the agent made or kept
// (leeway-core's artifact.rs). The backend keeps the list in the session's folder (`artifacts/index.json`); the window
// asks for it when a session opens and adds to it as the agent keeps more during a turn. The side panel's Artifacts
// view lists them, then those of the project's other chats (`others`, read-only), and each opens in a tab of its own
// (store/workbench.ts, `a:ID`). The project page's Artifacts tab asks for a whole project's with projectArtifacts.

import { create } from "zustand";
import { invoke } from "@/lib/transport";
import type { Artifact, MediaJob, ProjectArtifact, WorkspaceScope } from "@/lib/types";
import { onArtifacts, onSessionOpened, resume, useApp } from "./app";
import { notify } from "./threads";
import { toast } from "./toast";
import { useUi } from "./ui";
import { openArtifactTab } from "./workbench";

interface Arts {
  session: string | null; // the session the list is of
  list: Artifact[]; // newest first
  missing: string[]; // ids whose file is gone (a file too big to copy that was moved or deleted)
  loaded: boolean;
  others: ProjectArtifact[]; // the project's other chats' and threads', newest first
  jobs: MediaJob[]; // the open chat's media jobs being made, oldest first
  skew: number; // seconds the jobs' computer's clock is ahead of this one's
}

export const useArt = create<Arts>(() => ({
  session: null,
  list: [],
  missing: [],
  loaded: false,
  others: [],
  jobs: [],
  skew: 0,
}));

const get = useArt.getState;
const set = useArt.setState;

let gen = 0;

export async function refreshArtifacts() {
  const mine = ++gen;
  const session = useApp.getState().sessionId;
  void refreshOthers();
  if (!session) {
    set({ session: null, list: [], missing: [], loaded: true });
    return;
  }
  try {
    const r = await invoke<{ session: string | null; artifacts: Artifact[]; missing: string[] }>("artifacts", {
      action: "list",
      args: { session },
    });
    if (mine !== gen) return;
    set({ session: r.session, list: r.artifacts || [], missing: r.missing || [], loaded: true });
  } catch {
    if (mine === gen) set({ session, list: [], missing: [], loaded: true });
  }
}

// Every artifact of a project's chats and threads, newest first.
export async function projectArtifacts(project: string): Promise<ProjectArtifact[]> {
  return workspaceArtifacts({ project });
}
export async function workspaceArtifacts(scope: WorkspaceScope): Promise<ProjectArtifact[]> {
  const r = await invoke<{ artifacts: ProjectArtifact[] }>("artifacts", {
    action: scope.space !== undefined ? "space" : "project",
    args: scope,
  });
  return r.artifacts || [];
}

let othersGen = 0;

// The open session's project's artifacts that other chats made.
export async function refreshOthers() {
  const mine = ++othersGen;
  const { projectId, spaceId, sessionId } = useApp.getState();
  if (!projectId && !spaceId) {
    set({ others: [] });
    return;
  }
  try {
    const all = await workspaceArtifacts(spaceId ? { space: spaceId } : { project: projectId! });
    if (mine === othersGen) set({ others: all.filter((a) => a.made_by.session !== sessionId) });
  } catch {
    if (mine === othersGen) set({ others: [] });
  }
}

// Whether an artifact is text the viewer shows itself (Markdown rendered, the rest as it is), like the backend's is_text.
export function isTextArtifact(a: Artifact): boolean {
  return (a.mime.startsWith("text/") && !a.mime.startsWith("text/html")) || a.mime.startsWith("application/json");
}

// The start of a text artifact (up to 1 MB) and whether it was cut there.
export function artifactText(session: string, id: string): Promise<{ text: string; cut: boolean }> {
  return invoke<{ text: string; cut: boolean }>("artifacts", { action: "text", args: { session, id } });
}

// Takes an artifact off the list and deletes Leeway's copy. The file it was made from stays where it was.
export async function removeArtifact(id: string) {
  const session = get().session;
  if (!session) return;
  try {
    await invoke("artifacts", { action: "remove", args: { session, id } });
    set((s) => ({ list: s.list.filter((a) => a.id !== id) }));
  } catch (e) {
    toast(String(e), 6000);
  }
}

// Opens an artifact's file with the computer's own app for it, or shows it in its folder (`reveal`). Desktop only.
export async function openArtifactOutside(id: string, reveal = false, session = get().session) {
  if (!session) return;
  try {
    await invoke("open_artifact", { session, id, reveal });
  } catch (e) {
    toast(String(e), 6000);
  }
}

// The SSH host the open chat's project is on, or "" when it is on this computer: a chat there keeps its artifacts there.
export function useChatHost() {
  return useApp((s) => {
    const p = s.spaceId ? s.spaces.find((p) => p.id === s.spaceId) : s.projects.find((p) => p.id === s.projectId);
    return p?.workdir.kind === "ssh" ? p.workdir.host || "" : "";
  });
}

// Copies an artifact of a chat on an SSH host into this computer's Downloads folder.
export async function downloadArtifact(id: string, title: string, session = get().session) {
  if (!session) return;
  toast(`Downloading ${title}…`);
  try {
    const { saved } = await invoke<{ saved: string }>("artifacts", { action: "download", args: { session, id } });
    toast(`Saved ${saved.split(/[\\/]/).pop() || title} to Downloads.`);
  } catch (e) {
    toast(String(e), 8000);
  }
}

export const artifactById = (id: string): Artifact | undefined =>
  get().list.find((a) => a.id === id) || get().others.find((a) => a.id === id);

let started = false;
export function startArtifacts() {
  if (started) return;
  started = true;
  onSessionOpened(() => {
    set({ session: null, list: [], missing: [], loaded: false, others: [], jobs: [] });
    void refreshArtifacts();
    void refreshJobs();
  });
  setInterval(() => {
    if (document.visibilityState === "hidden") return;
    if (watching > 0 || get().jobs.length) void refreshJobs();
  }, 3000);
  setInterval(() => void checkDone(), 5000);
  onArtifacts((added) => {
    const session = useApp.getState().sessionId;
    if (!session) return;
    const had = new Set(get().session === session ? get().list.map((a) => a.id) : []);
    set((s) => {
      const known = new Set(s.list.map((a) => a.id));
      const fresh = added.filter((a) => !known.has(a.id));
      // A file kept again gets its new title (artifact_save renames one the agent picked up).
      const list = s.list.map((a) => added.find((b) => b.id === a.id) || a);
      return { session, list: [...fresh.reverse(), ...list] };
    });
    // A new canvas opens in the side panel (Settings > Session), unless a page is showing; edits don't open it again.
    const app = useApp.getState();
    const canvas = added.find((a) => a.kind === "canvas" && !had.has(a.id));
    if (canvas && useUi.getState().panels.open_canvas && !app.page) {
      openArtifactTab(canvas.id);
    }
  });
  // The first message saves a new session: its artifacts list exists from then on.
  useApp.subscribe((s, prev) => {
    if (s.sessionId !== prev.sessionId && s.sessionId && s.sessionId !== get().session) void refreshArtifacts();
  });
}

// ---- media jobs ---------------------------------------------------------------------------------------------------

// How many Artifacts views show: while one does, the open chat's jobs are looked at every few seconds.
let watching = 0;
export function watchJobs() {
  watching++;
  void refreshJobs();
  return () => void watching--;
}

let jobsGen = 0;

// The open chat's media jobs. One that stopped running since the last look has its files on the artifacts list now.
export async function refreshJobs() {
  const mine = ++jobsGen;
  const session = useApp.getState().sessionId;
  if (!session) return set({ jobs: [] });
  try {
    const r = await invoke<{ jobs: MediaJob[]; now: number }>("artifacts", { action: "jobs", args: { session } });
    if (mine !== jobsGen || useApp.getState().sessionId !== session) return;
    const was = get().jobs;
    const running = (r.jobs || []).filter((j) => j.status === "running");
    set({ jobs: running, skew: r.now ? r.now - Date.now() / 1000 : 0 });
    const ended = was.filter((j) => !running.some((r) => r.id === j.id));
    if (!ended.length) return;
    void refreshArtifacts();
    for (const j of ended) {
      const now = (r.jobs || []).find((x) => x.id === j.id);
      if (now) tell(session, now);
    }
  } catch {
    if (mine === jobsGen) set({ jobs: [] });
  }
}

// Cancels a media job of the open chat, where its service can.
export async function stopJob(id: string) {
  const session = useApp.getState().sessionId;
  if (!session) return;
  try {
    await invoke("artifacts", { action: "stop_job", args: { session, id } });
    set((s) => ({ jobs: s.jobs.filter((j) => j.id !== id) }));
  } catch (e) {
    toast(String(e), 7000);
  }
}

// What a job makes, as a word: "Video", "Image".
export function jobMakes(kind: string): string {
  if (kind.endsWith("_video")) return "Video";
  if (kind.endsWith("_image")) return "Image";
  if (kind === "text_to_speech") return "Speech";
  if (kind === "text_to_sound") return "Sound";
  if (kind.endsWith("_text")) return "Transcript";
  return "Media";
}

// The jobs that finished on this computer, whichever chat asked: each is told once, as a system notification when
// the person isn't looking at that chat. A chat on an SSH host is told by its own list (refreshJobs).
let since: number | null = null;
async function checkDone() {
  try {
    const r = await invoke<{ done: { session: string; job: MediaJob }[]; now: number }>("artifacts", {
      action: "jobs_done",
      args: since === null ? {} : { since },
    });
    since = r.now || since;
    for (const d of r.done || []) {
      if (d.session === useApp.getState().sessionId) {
        void refreshArtifacts();
        set((s) => ({ jobs: s.jobs.filter((j) => j.id !== d.job.id) }));
      }
      tell(d.session, d.job);
    }
  } catch {
    // A build without Studio, or the backend is busy: ask again next time.
  }
}

const told = new Set<string>();
function tell(session: string, j: MediaJob) {
  const key = `${session}|${j.id}`;
  if (told.has(key) || j.status === "stopped" || j.status === "running") return;
  told.add(key);
  const app = useApp.getState();
  if (document.hasFocus() && !app.page && app.sessionId === session) return;
  const what = jobMakes(j.kind);
  const title = j.status === "done" ? `${what} ready` : `${what} failed`;
  const body = j.status === "done" ? j.prompt : j.error || j.prompt;
  void notify(title, body.length > 140 ? `${body.slice(0, 139)}…` : body, () => void resume(session).catch(() => {}));
}

// ---- how an artifact reads ------------------------------------------------------------------------------------------

export function sizeText(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1 << 20) return `${(n / 1024).toFixed(n < 10 * 1024 ? 1 : 0)} KB`;
  if (n < 1 << 30) return `${(n / (1 << 20)).toFixed(n < 10 * (1 << 20) ? 1 : 0)} MB`;
  return `${(n / (1 << 30)).toFixed(1)} GB`;
}

export const KIND_NAME: Record<Artifact["kind"], string> = {
  image: "Image",
  video: "Video",
  audio: "Audio",
  pdf: "PDF",
  html: "Page",
  file: "File",
  canvas: "Canvas",
};

const HOW: Record<Artifact["how"], string> = {
  auto: "picked up from a tool",
  saved: "saved by the agent",
  you: "added by you",
};

export function artifactLine(a: Artifact): string {
  if (a.kind === "canvas") return a.how === "you" ? "Canvas · added by you" : "Canvas · written by the agent";
  const parts = [KIND_NAME[a.kind]];
  if (a.width && a.height) parts.push(`${a.width}×${a.height}`);
  parts.push(sizeText(a.size), a.made_with ? `${a.made_with.model} with ${a.made_with.provider}` : HOW[a.how]);
  return parts.join(" · ");
}
