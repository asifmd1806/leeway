import type { Plan, PlanProgress } from "./types";

export function progressOf(plan: Plan | null): PlanProgress | null {
  if (!plan?.steps.length) return null;
  const now =
    plan.steps.find((step) => step.status === "in_progress") ?? plan.steps.find((step) => step.status !== "done");
  return {
    done: plan.steps.filter((step) => step.status === "done").length,
    total: plan.steps.length,
    now: now?.text || null,
  };
}

// A plan gets one condensed summary row, not a transcript row for every update to it.
export function planCardState({
  plan,
  goal,
  busy,
  replied,
  scrolled,
  choice,
}: {
  plan: Plan | null;
  goal: string | null;
  busy: boolean;
  replied: boolean;
  scrolled: boolean;
  choice: boolean | null; // user's explicit fold/unfold choice
}) {
  const progress = progressOf(plan);
  const finished = progress ? progress.done === progress.total : !busy && replied;
  const folded = choice ?? (!!progress || scrolled || finished);
  const title =
    goal
      ?.trim()
      .split("\n")
      .find((line) => line.trim()) || "Plan";
  // With no active step, show only the actual completed fraction. Never infer that the work itself is complete.
  const current = finished ? null : progress?.now;
  const preview = current && current !== title ? current : null;
  return { progress, finished, folded, title, preview };
}
