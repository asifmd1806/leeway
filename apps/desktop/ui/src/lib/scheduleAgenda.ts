import type { Schedule } from "./types";

/** These helpers only group and format authoritative due instants; recurrence belongs to the scheduler. */
export function civilDate(ts: number, timezone?: string): string {
  const opts: Intl.DateTimeFormatOptions = {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    timeZone: timezone || undefined,
  };
  const d = new Date(ts * 1000);
  let parts: Intl.DateTimeFormatPart[];
  try {
    parts = new Intl.DateTimeFormat("en-US", opts).formatToParts(d);
  } catch {
    parts = new Intl.DateTimeFormat("en-US", { ...opts, timeZone: undefined }).formatToParts(d);
  }
  const get = (kind: string) => parts.find((p) => p.type === kind)?.value || "";
  return `${get("year")}-${get("month")}-${get("day")}`;
}

const civilInstant = (date: string) => new Date(`${date}T12:00:00Z`);
const dayAfter = (date: string, days: number) => {
  const d = civilInstant(date);
  d.setUTCDate(d.getUTCDate() + days);
  return d.toISOString().slice(0, 10);
};

export function civilLabel(date: string, opts: Intl.DateTimeFormatOptions): string {
  return civilInstant(date).toLocaleDateString(undefined, { ...opts, timeZone: "UTC" });
}

export function dueClock(ts: number, timezone?: string): string {
  const d = new Date(ts * 1000);
  const opts: Intl.DateTimeFormatOptions = { hour: "numeric", minute: "2-digit", timeZone: timezone || undefined };
  try {
    return d.toLocaleTimeString(undefined, opts);
  } catch {
    return d.toLocaleTimeString(undefined, { ...opts, timeZone: undefined });
  }
}

export function relativeDue(due: number, now: number): string {
  const seconds = due - now;
  if (seconds < -60) return "Overdue";
  if (seconds <= 60) return "Due now";
  if (seconds < 3600) return `In ${Math.ceil(seconds / 60)} min`;
  if (seconds < 86400) {
    const mins = Math.ceil(seconds / 60);
    const rest = mins % 60;
    return `In ${Math.floor(mins / 60)} h${rest ? ` ${rest} min` : ""}`;
  }
  const hours = Math.floor(seconds / 3600);
  const rest = hours % 24;
  return `In ${Math.floor(hours / 24)} d${rest ? ` ${rest} h` : ""}`;
}

export function upcomingDue(s: Schedule, pausedBots: ReadonlySet<string>): number | null {
  return !s.paused && !s.ended && !(s.bot && pausedBots.has(s.bot)) && s.next_run != null && Number.isFinite(s.next_run)
    ? s.next_run
    : null;
}

type GroupKey = "today" | "tomorrow" | "week" | "later" | "inactive";
export interface AgendaGroup {
  key: GroupKey;
  label: string;
  schedules: Schedule[];
}

export function agendaGroups(
  schedules: Schedule[],
  now: number,
  timezone: string,
  pausedBots: ReadonlySet<string>,
): AgendaGroup[] {
  const today = civilDate(now, timezone);
  const tomorrow = dayAfter(today, 1);
  const weekday = civilInstant(today).getUTCDay();
  const sunday = dayAfter(today, (7 - weekday) % 7);
  const groups: AgendaGroup[] = [
    { key: "today", label: "Today", schedules: [] },
    { key: "tomorrow", label: "Tomorrow", schedules: [] },
    { key: "week", label: "This week", schedules: [] },
    { key: "later", label: "Later", schedules: [] },
    { key: "inactive", label: "Not upcoming", schedules: [] },
  ];
  const sorted = [...schedules].sort(
    (a, b) =>
      (upcomingDue(a, pausedBots) ?? Infinity) - (upcomingDue(b, pausedBots) ?? Infinity) ||
      a.name.localeCompare(b.name) ||
      a.id.localeCompare(b.id),
  );
  for (const s of sorted) {
    const due = upcomingDue(s, pausedBots);
    const date = due === null ? "" : civilDate(due, timezone);
    const index = due === null ? 4 : date <= today ? 0 : date === tomorrow ? 1 : date <= sunday ? 2 : 3;
    groups[index].schedules.push(s);
  }
  return groups.filter((g) => g.schedules.length);
}
