// A read-only projection of existing bot task snapshots, not an execution state or event log.
import { taskStand, type TaskStand } from "@/lib/botTasks";
import type { Bot, ThreadInfo } from "@/lib/types";

export interface TaskSnapshot {
  chat: string | null;
  tasks: ThreadInfo[];
  checkedAt?: number;
  error?: boolean;
}

export type Snapshots = Record<string, TaskSnapshot>;

export function missionControl(bots: Bot[], snapshots: Snapshots) {
  const cards = bots.map((bot) => {
    const candidate = snapshots[bot.id];
    const snapshot = candidate?.chat === (bot.chat || null) ? candidate : undefined;
    const tasks = [...(snapshot?.tasks || [])].sort((a, b) => b.updated - a.updated);
    const counts: Record<TaskStand, number> = { working: 0, waiting: 0, done: 0, failed: 0, stopped: 0, complete: 0 };
    for (const task of tasks) counts[taskStand(task)]++;
    return { bot, snapshot, tasks, counts };
  });
  const rows = cards
    .flatMap(({ bot, snapshot, tasks }) =>
      tasks.map((task) => ({ bot, task, stale: !!snapshot?.error || bot.offline })),
    )
    .sort((a, b) => b.task.updated - a.task.updated);
  return {
    cards,
    rows,
    attention: rows.filter(({ task }) => ["waiting", "done", "failed"].includes(taskStand(task))),
    working: rows.filter(({ task, stale }) => !stale && taskStand(task) === "working").length,
    unavailable: cards.filter(({ snapshot, bot }) => snapshot?.error || bot.offline).length,
  };
}

// The overview is broadly visible across bots. Show the tool name, never raw arguments or a reasoning transcript.
// A report preview comes from the task's existing user-visible last report.
export function overviewLine(task: ThreadInfo): string {
  if (taskStand(task) !== "complete" && task.waiting)
    return `Waiting to use ${task.waiting.tool.replace(/[_-]+/g, " ")}`;
  if (taskStand(task) === "working")
    return task.doing?.tool ? `Using ${task.doing.tool.replace(/[_-]+/g, " ")}` : "Running — no current tool reported";
  return (task.last || "").replace(/\s+/g, " ").trim().slice(0, 220);
}

export const statusLabel: Record<TaskStand, string> = {
  working: "Working",
  waiting: "Waiting on you",
  done: "Ready for review",
  failed: "Failed",
  stopped: "Stopped",
  complete: "Complete",
};
