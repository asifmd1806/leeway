// The task list and board are views of the same threads; use the same status and filters in both.
import type { ThreadInfo, ThreadState } from "@/lib/types";

export type TaskStand = Exclude<ThreadState, "starting"> | "complete";

export function taskStand(t: ThreadInfo): TaskStand {
  return t.complete ? "complete" : t.state === "starting" ? "working" : t.state;
}

export function visibleTasks(tasks: ThreadInfo[], query: string, only: TaskStand[]): ThreadInfo[] {
  const q = query.trim().toLowerCase();
  return tasks
    .filter((t) => (!q || (t.title || t.id).toLowerCase().includes(q)) && (!only.length || only.includes(taskStand(t))))
    .sort((a, b) => b.updated - a.updated);
}

export function tasksByStand(tasks: ThreadInfo[]): Map<TaskStand, ThreadInfo[]> {
  const columns = new Map<TaskStand, ThreadInfo[]>();
  for (const t of tasks) {
    const stand = taskStand(t);
    const rows = columns.get(stand);
    if (rows) rows.push(t);
    else columns.set(stand, [t]);
  }
  return columns;
}
