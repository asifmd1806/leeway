// Scheduled sessions in the window: the Scheduled page, a schedule's page, the dialog that makes or edits one, and the
// schedules in the sidebar. The schedules live in ~/.leeway/schedules.json; the backend (Backend::schedules) reads
// and changes them, and its `schedules` event says when they changed (a run started or ended, or another window or
// the CLI changed one).

import { create } from "zustand";
import { invoke } from "@/lib/transport";
import { clock, runTime, shortDate } from "@/lib/format";
import type { Recurrence, Schedule, ScheduleRun, ScheduleRunner } from "@/lib/types";
import { toast } from "./toast";
import { ask, refreshProjects, showPage, useApp } from "./app";

interface Sched {
  list: Schedule[];
  runners: ScheduleRunner[];
  /** The computer's time zone (the server's, for the web app). */
  timezone: string;
  /** Difference from this window's clock, for server-relative labels. */
  clockOffset: number;
  loaded: boolean;
  /** The schedule dialog: a new schedule (null) or the one being edited; `bot` makes a new one a routine of it;
   * `draft` fills a new one in (a recommended schedule). */
  dialog: {
    schedule: Schedule | null;
    project?: string | null;
    space?: string | null;
    bot?: string | null;
    draft?: ScheduleDraft;
  } | null;
  /** A recommendation is being asked for. */
  recommending: boolean;
}

/** A schedule suggested from recent chats, for the new-schedule dialog to open with. */
export interface ScheduleDraft {
  name: string;
  description: string;
  instructions: string;
  project: string | null;
  space?: string | null;
  when: Recurrence;
}

export const useSched = create<Sched>(() => ({
  list: [],
  runners: [],
  timezone: "",
  clockOffset: 0,
  loaded: false,
  dialog: null,
  recommending: false,
}));
const set = useSched.setState;
const get = useSched.getState;

export const sched = <T = unknown>(action: string, args: Record<string, unknown> = {}) =>
  invoke<T>("schedules", { action, args });

let pending: ReturnType<typeof setTimeout> | null = null;

export async function refreshSchedules() {
  const r = await sched<{ schedules: Schedule[]; runners: ScheduleRunner[]; timezone: string; now?: number }>(
    "list",
  ).catch(() => null);
  if (r)
    set({
      list: r.schedules,
      runners: r.runners,
      timezone: r.timezone,
      clockOffset: typeof r.now === "number" ? r.now - Date.now() / 1000 : 0,
      loaded: true,
    });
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

export function openScheduleDialog(
  schedule: Schedule | null,
  project?: string | null,
  bot?: string | null,
  space?: string | null,
) {
  set({ dialog: { schedule, project, space, bot: schedule ? schedule.bot : bot } });
}

// Ask for a schedule suggested from recent chats (in `project`, or all of them), and open it in the new-schedule
// dialog. Nothing is made until the dialog's Create.
export async function recommendSchedule(project?: string | null) {
  if (get().recommending) return;
  set({ recommending: true });
  try {
    const r = await sched<{ suggestion: ScheduleDraft | null }>("recommend", { project: project || "" });
    if (r.suggestion)
      set({
        dialog: { schedule: null, project: r.suggestion.project, space: r.suggestion.space, draft: r.suggestion },
      });
    else toast("Nothing in your recent chats looks worth scheduling.");
  } catch (e) {
    toast(String(e).replace(/^Error: /, ""), 7000);
  } finally {
    set({ recommending: false });
  }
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

// Allow or decline the tool call a run is waiting on.
export async function answerRun(s: Schedule, run: string, allow: boolean) {
  const ok = await act(`Couldn't answer ${s.name}`, () => sched("answer", { key: s.id, run, allow }));
  if (ok) toast(allow ? `Allowed. ${s.name} carries on.` : `Declined. ${s.name} carries on without it.`);
}

// When a schedule runs next, on the computer's clock, or null.
export const nextLabel = (s: Schedule) =>
  s.next_run && !s.paused && !s.ended ? runTime(s.next_run, get().timezone || undefined) : null;

// Why a schedule isn't running, for its tag: "ended" or "paused".
export const stateWord = (s: Schedule) => (s.ended ? "ended" : s.paused ? "paused" : null);

// How it repeats, with its end while that is still to come: "Every day at 9:00 AM until Wed 31 Dec, 6:00 PM".
export const repeatsLabel = (s: Schedule) =>
  `${describeWhen(s.when)}${s.ends_at && !s.ended ? ` until ${shortDate(s.ends_at, get().timezone || undefined)}` : ""}`;

// The run waiting on you, if one is.
export const waitingRun = (s: Schedule): ScheduleRun | undefined =>
  s.runs.find((r) => r.status === "running" && r.waiting);

const DAY_NAMES: Record<string, string> = {
  mon: "Mon",
  tue: "Tue",
  wed: "Wed",
  thu: "Thu",
  fri: "Fri",
  sat: "Sat",
  sun: "Sun",
};
const nth = (n: number) =>
  `${n}${n % 10 === 1 && n !== 11 ? "st" : n % 10 === 2 && n !== 12 ? "nd" : n % 10 === 3 && n !== 13 ? "rd" : "th"}`;
const list = (xs: string[]) => (xs.length < 2 ? xs.join("") : `${xs.slice(0, -1).join(", ")} and ${xs[xs.length - 1]}`);

// How a schedule repeats, in words, with times in the reader's locale: "Every day at 9:00 AM".
export function describeWhen(w: Recurrence): string {
  if (w.every === "interval") {
    const h = w.minutes / 60;
    return w.minutes % 60 ? `Every ${w.minutes} minutes` : h === 1 ? "Every hour" : `Every ${h} hours`;
  }
  if (w.every === "hourly")
    return w.minute ? `Every hour at ${String(w.minute).padStart(2, "0")} past` : "Every hour, on the hour";
  const at = `at ${list(w.times.map(clock))}`;
  if (w.every === "daily") return `Every day ${at}`;
  if (w.every === "monthly") {
    const last = w.days.some((d) => d >= 29) ? " (or the month's last day)" : "";
    return `Monthly on the ${list([...w.days].sort((a, b) => a - b).map(nth))}${last} ${at}`;
  }
  const order = Object.keys(DAY_NAMES).filter((d) => w.days.includes(d));
  const key = order.join(",");
  if (key === "mon,tue,wed,thu,fri") return `Weekdays ${at}`;
  if (key === "sat,sun") return `Weekends ${at}`;
  if (order.length === 7) return `Every day ${at}`;
  return `Every ${list(order.map((d) => DAY_NAMES[d]))} ${at}`;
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
  const row = await act(`Couldn't ${paused ? "pause" : "resume"} ${s.name}`, () =>
    sched<Schedule>(paused ? "pause" : "resume", { key: s.id }),
  );
  if (row) {
    const next = nextLabel(row);
    toast(
      paused
        ? `Paused ${row.name}. It won't run until you resume it.`
        : `${row.name} runs again${next ? `: next ${next}` : ""}.`,
    );
  }
}

export async function removeSchedule(s: Schedule) {
  const routine = !!s.bot;
  const yes = await ask(
    `Delete ${s.name}?`,
    routine
      ? "It stops running. Its past runs stay in the bot's chat."
      : "It stops running. The sessions its runs made stay in your list.",
    routine ? "Delete routine" : "Delete schedule",
  );
  if (!yes) return;
  const ok = await act(`Couldn't delete ${s.name}`, () => sched("remove", { key: s.id }));
  if (!ok) return;
  toast(`Deleted ${s.name}.`);
  const page = useApp.getState().page;
  if (page?.kind !== "schedule" || page.id !== s.id) return;
  if (s.bot) await (await import("./workbench")).openBotTasks(s.bot, "scheduled");
  else showPage({ kind: "scheduled" });
}

// A run's status in words.
export const STATUS_WORDS: Record<string, string> = {
  running: "Running",
  done: "Done",
  failed: "Failed",
  stopped: "Stopped",
  missed: "Missed",
  skipped: "Skipped",
};

export const statusWord = (r: ScheduleRun) =>
  r.status === "running" && r.waiting ? "Needs you" : STATUS_WORDS[r.status] || r.status;

// A routine a bot suggested in its chat (its suggest_routine call): the person adds it, or dismisses the card.
export interface Suggested {
  name: string;
  instructions: string;
  when: Recurrence;
  /** When it stops, YYYY-MM-DDTHH:MM on this computer's clock. */
  ends?: string;
}

// A suggested routine's cadence in words, with its end.
export function suggestedWhen(r: Suggested): string {
  const when = describeWhen(r.when);
  const end = r.ends ? new Date(r.ends.length === 10 ? `${r.ends}T23:59` : r.ends) : null;
  return end && !Number.isNaN(end.getTime()) ? `${when} until ${runTime(end.getTime() / 1000)}` : when;
}

// Which suggestion a dismissal is for: the same name and instructions are the same suggestion.
export function routineKey(r: Suggested): string {
  let h = 5381;
  for (const c of `${r.name}\n${r.instructions}`) h = ((h << 5) + h + c.charCodeAt(0)) | 0;
  return (h >>> 0).toString(36);
}

export async function addSuggested(bot: string, r: Suggested) {
  const row = await act(`Couldn't add ${r.name}`, () =>
    sched<Schedule>("create", {
      draft: { name: r.name, instructions: r.instructions, when: r.when, ends: r.ends || "", bot },
    }),
  );
  if (row) toast(`Added ${row.name}.`);
}

export async function dismissSuggested(bot: string, r: Suggested) {
  try {
    await invoke("bot_dismiss", { id: bot, key: routineKey(r) });
    await refreshProjects();
  } catch (e) {
    toast(`Couldn't dismiss it: ${String(e)}`, 7000);
  }
}
