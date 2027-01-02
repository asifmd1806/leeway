import type { Bot, Schedule, SessionRow, WaitingItem } from "@/lib/types";

export type BotRosterStatus = "offline" | "waiting" | "running" | "paused" | "unseen" | null;

// The same ownership signals as the Bot overview, never infer an owner from an unknown session ID or a folder.
export function ownsBotWait(bot: Bot, wait: WaitingItem, rows: SessionRow[], schedules: Schedule[]) {
  return (
    (!!bot.chat && (bot.chat === wait.session || bot.chat === wait.thread_of?.id)) ||
    rows.some((row) => row.project === bot.id && (row.id === wait.session || row.id === wait.thread_of?.id)) ||
    schedules.some((schedule) => schedule.id === wait.schedule_id && schedule.bot === bot.id)
  );
}

export function botRosterStatus(
  bot: Bot,
  rows: SessionRow[],
  running: string[],
  waiting: WaitingItem[],
  schedules: Schedule[],
  busy: string | null,
  open: string | null,
): BotRosterStatus {
  if (bot.offline) return "offline";
  if (waiting.some((wait) => ownsBotWait(bot, wait, rows, schedules))) return "waiting";
  const owned = rows.filter((row) => !row.archived && (row.id === bot.chat || row.project === bot.id));
  if (
    (!!bot.chat && (running.includes(bot.chat) || busy === bot.chat)) ||
    owned.some((row) => row.running || running.includes(row.id) || busy === row.id) ||
    schedules.some((schedule) => schedule.bot === bot.id && schedule.runs.some((run) => run.status === "running"))
  )
    return "running";
  // Pausing routines isn't stopping a turn already underway.
  if (bot.paused) return "paused";
  if (owned.some((row) => row.id === bot.chat && row.unseen && open !== row.id)) return "unseen";
  return null;
}
