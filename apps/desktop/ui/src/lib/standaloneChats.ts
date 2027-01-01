import type { Bot, Schedule, SessionRow } from "./types";

// Exclude owned sessions even when their owner record is missing or archived.
// The bot/schedule relations also guard older rows without explicit ownership.
export function standaloneChats(rows: SessionRow[], bots: Bot[], schedules: Schedule[]) {
  const botChats = new Set(bots.map((b) => b.chat));
  const scopedSchedules = new Set(schedules.filter((s) => s.bot || s.project || s.space).map((s) => s.id));
  return rows.filter(
    (c) => !c.project && !c.space && !botChats.has(c.id) && !(c.schedule && scopedSchedules.has(c.schedule)),
  );
}
