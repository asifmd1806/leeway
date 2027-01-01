// The task list and board are views of the same threads; use the same status and filters in both.
import type { ThreadInfo, ThreadState } from "@/lib/types";

export type TaskStand = Exclude<ThreadState, "starting"> | "complete" | "blocked";

export function currentTaskReceipt(t: ThreadInfo) {
  const receipt = t.outcome;
  if (!receipt || receipt.task_id !== t.id) return null;
  if (t.lifecycle_known || t.attempt_id) return t.attempt_id === receipt.attempt_id ? receipt : null;
  return receipt;
}

export function taskStand(t: ThreadInfo): TaskStand {
  // Execution and a live gate outrank a previous attempt's receipt. Only the backend can resolve a task.
  if (t.state === "starting" || t.state === "working") return "working";
  if (t.state === "waiting") return "waiting";
  // A remote daemon or newer schema may return a state this UI does not recognize.
  if (t.state !== "done" && t.state !== "failed" && t.state !== "stopped") return "blocked";
  const receipt = currentTaskReceipt(t);
  const outcome = receipt?.outcome;
  // Legacy manual completion is preserved; a new receipt must not obscure a failed or stopped attempt.
  if (!outcome) {
    if (t.lifecycle_known || t.attempt_id || t.outcome) return t.state === "done" ? "blocked" : t.state;
    return t.complete ? "complete" : t.state;
  }
  if (t.state === "failed" || t.state === "stopped") return t.state;
  if (t.complete && (outcome.kind === "verified" || (outcome.kind === "review" && !outcome.requires_action)))
    return "complete";
  if (receipt?.completion_error || receipt?.accepted_at != null) return "blocked";
  switch (outcome.kind) {
    case "review":
      return "done";
    case "input":
      return "waiting";
    case "verified":
    case "blocked":
      return "blocked";
  }
  return "blocked"; // unknown outcome kind is never success
}

const WORDS: Record<TaskStand, string> = {
  working: "Working",
  waiting: "Waiting on you",
  done: "Ready for review",
  blocked: "Blocked",
  failed: "Failed",
  stopped: "Stopped",
  complete: "Complete",
};

export function taskLabel(t: ThreadInfo): string {
  return WORDS[taskStand(t)];
}

export function taskNeedsYou(t: ThreadInfo): boolean {
  const stand = taskStand(t);
  return stand === "waiting" || stand === "done";
}

export function taskOutcomeDetail(t: ThreadInfo): string {
  if (t.state === "starting" || t.state === "working" || t.state === "waiting") return "";
  const receipt = currentTaskReceipt(t);
  const outcome = receipt?.outcome;
  if (receipt?.completion_error) return receipt.completion_error;
  if (!outcome) return taskStand(t) === "blocked" ? "Completion has not been confirmed." : "";
  if (outcome.kind === "verified")
    return taskStand(t) === "complete" ? outcome.summary : "Completion has not been confirmed.";
  if (outcome.kind === "review" && taskStand(t) === "complete") return `Review accepted: ${outcome.reason}`;
  if (receipt?.accepted_at != null) return "Completion is no longer confirmed.";
  if (outcome.kind === "blocked" || t.state === "done") return outcome.reason;
  return "";
}

// A decision that requires further work is not approval of a tool action or completion of the task.
export function canMarkTaskDone(t: ThreadInfo): boolean {
  const outcome = currentTaskReceipt(t)?.outcome;
  return taskStand(t) === "done" && (!outcome || (outcome.kind === "review" && !outcome.requires_action));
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
