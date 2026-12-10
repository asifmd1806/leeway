// Scheduled sessions in the window: the Scheduled page, a schedule's page, the dialog that makes or edits one, and the
// schedules in the sidebar. The schedules live in ~/.leeway/schedules.json; the backend (Backend::schedules) reads
// and changes them, and its `schedules` event says when they changed (a run started or ended, or another window or
// the CLI changed one).

import { create } from "zustand";
import { invoke } from "@/lib/transport";
import type { Schedule, ScheduleRunner } from "@/lib/types";
import { toast } from "./toast";
import { ask, refreshProjects, showPage, useApp } from "./app";

interface Sched {
  list: Schedule[];
  runners: ScheduleRunner[];
  /** The computer's time zone (the server's, for the web app). */
  timezone: string;
  loaded: boolean;
  /** The schedule dialog: a new schedule (null) or the one being edited. */
  dialog: { schedule: Schedule | null; project?: string | null } | null;
}

export const useSched = create<Sched>(() => ({ list: [], runners: [], timezone: "", loaded: false, dialog: null }));
const set = useSched.setState;
const get = useSched.getState;

export const sched = <T = unknown>(action: string, args: Record<string, unknown> = {}) => invoke<T>("schedules", { action, args });

let pending: ReturnType<typeof setTimeout> | null = null;

export async function refreshSchedules() {
  const r = await sched<{ schedules: Schedule[]; runners: ScheduleRunner[]; timezone: string }>("list").catch(() => null);
  if (r) set({ list: r.schedules, runners: r.runners, timezone: r.timezone, loaded: true });
}

// A `schedules` event: read the list again (once for a burst of events), and the sessions when a run started or ended.
export function onSchedulesEvent(ev: { status?: string }) {
  if (pending) clearTimeout(pending);
  pending = setTimeout(() => {
    pending = null;
    void refreshSchedules();
    if (ev.status) void refreshProjects();
  }, 150);
}

export const byScheduleId = (id: string) => get().list.find((s) => s.id === id);

export function openScheduleDialog(schedule: Schedule | null, project?: string | null) {
  set({ dialog: { schedule, project } });
}

async function act<T>(what: string, run: () => Promise<T>): Promise<T | null> {
  try {
    const out = await run();
    await refreshSchedules();
    return out;
  } catch (e) {
    toast(`${what}: ${String(e)}`, 7000);
    return null;
  }
}

export async function runNow(s: Schedule) {
  const ok = await act(`Couldn't run ${s.name}`, () => sched("run_now", { key: s.id }));
  if (ok) toast(`${s.name} is running. Its session appears under it when it starts.`);
}

export async function stopRun(s: Schedule, run: string) {
  const ok = await act(`Couldn't stop ${s.name}`, () => sched("stop", { key: s.id, run }));
  if (ok) toast(`Asked ${s.name} to stop.`);
}

export async function setPaused(s: Schedule, paused: boolean) {
  const row = await act(`Couldn't ${paused ? "pause" : "resume"} ${s.name}`, () => sched<Schedule>(paused ? "pause" : "resume", { key: s.id }));
  if (row) toast(paused ? `Paused ${row.name}. It won't run until you resume it.` : `${row.name} runs again${row.next_label ? `: next ${row.next_label}` : ""}.`);
}

export async function removeSchedule(s: Schedule) {
  const yes = await ask(`Delete ${s.name}?`, "It stops running. The sessions its runs made stay in your list.", "Delete schedule");
  if (!yes) return;
  const ok = await act(`Couldn't delete ${s.name}`, () => sched("remove", { key: s.id }));
  if (!ok) return;
  toast(`Deleted ${s.name}.`);
  const page = useApp.getState().page;
  if (page?.kind === "schedule" && page.id === s.id) showPage({ kind: "scheduled" });
}

// A run's status in words.
export const STATUS_WORDS: Record<string, string> = {
  running: "Running",
  done: "Done",
  failed: "Failed",
  stopped: "Stopped",
  needs_you: "Needs you",
  missed: "Missed",
  skipped: "Skipped",
};
