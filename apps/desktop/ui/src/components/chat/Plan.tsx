import { Check, ChevronDown } from "lucide-react";
import { useEffect, useState } from "react";
import { Reveal } from "@/components/ui/reveal";
import { cn } from "@/lib/cn";
import { PlainText } from "@/lib/markdown";
import { planCardState, progressOf } from "@/lib/plan";
import type { PlanProgress, PlanStep } from "@/lib/types";
import { threadWord, useInBot } from "@/components/bots/words";
import { useScoped } from "./scope";

// Above the transcript, a measured-width card for the current plan and any thread brief.
export { progressOf };

// "3 of 5" with a short bar, for the card and for thread rows.
export function PlanMeter({ p, className }: { p: PlanProgress; className?: string }) {
  return (
    <span
      className={cn("flex shrink-0 items-center gap-1.5 font-ui text-[11.5px] tabular-nums text-text-3", className)}
    >
      <span className="relative h-[4px] w-9 overflow-hidden rounded-full bg-surface-2" aria-hidden>
        <span
          className="absolute inset-y-0 left-0 rounded-full bg-text-2 transition-[width] duration-300"
          style={{ width: `${(p.done / Math.max(p.total, 1)) * 100}%` }}
        />
      </span>
      {p.done} of {p.total}
    </span>
  );
}

export function PlanCard({ goal, from, scrolled }: { goal: string | null; from?: string; scrolled: boolean }) {
  const plan = useScoped(
    (c) => c.plan,
    (s) => s.plan,
  );
  const busy = useScoped(
    (c) => c.busy,
    (s) => s.busy,
  );
  const parent = useScoped(
    (c) => c.threadOf,
    (s) => s.threadOf,
  );
  const word = threadWord(useInBot());
  const replied = useScoped(
    (c) => c.replied,
    (s) => s.items.some((i) => i.kind === "assistant" && !i.streaming && !!i.text.trim()),
  );
  const sessionId = useScoped(
    (c) => c.sessionId,
    (s) => s.sessionId,
  );
  // The user's choice survives ordinary plan updates, but not a completed plan, a session change or scrolling.
  const [choice, setChoice] = useState<boolean | null>(null);
  const [wholeBrief, setWholeBrief] = useState(false);
  const { progress, finished, folded, title, preview } = planCardState({ plan, goal, busy, replied, scrolled, choice });
  useEffect(() => setChoice(null), [sessionId, scrolled, finished]);
  useEffect(() => setWholeBrief(false), [sessionId, goal]);
  if (!goal && !progress) return null;

  return (
    // Stay pinned above the scroller, but let the pane show through on either side.
    <div className="shrink-0 px-6 pt-2 font-ui">
      <div
        data-plan-card
        className="mx-auto w-full max-w-[calc(var(--measure)*var(--size-chat))] rounded-lg border border-border bg-surface"
      >
        <button
          type="button"
          aria-expanded={!folded}
          onClick={() => setChoice(!folded)}
          className="flex min-h-[38px] w-full items-center gap-2 rounded-lg px-3 py-2 text-left text-[13px] focus-visible:outline-2 focus-visible:outline-offset-2"
        >
          <span
            className={cn(
              "min-w-0 truncate font-medium",
              preview && folded ? (goal ? "max-w-[40%]" : "shrink-0") : "flex-1",
            )}
            title={title}
          >
            {folded && goal
              ? title
              : goal && !progress
                ? `From ${from || parent?.title || `the chat that started this ${word}`}`
                : "Plan"}
          </span>
          {folded && preview && (
            <span className="min-w-0 flex-1 truncate text-text-3" title={preview}>
              {preview}
            </span>
          )}
          <span className="ml-auto flex shrink-0 items-center gap-2">
            {progress && <PlanMeter p={progress} />}
            <ChevronDown
              aria-hidden
              className={cn("size-3.5 text-text-3 transition-transform duration-150", !folded && "rotate-180")}
            />
          </span>
        </button>
        <Reveal open={!folded}>
          <div className="flex flex-col gap-3 border-t border-border px-3 py-3">
            {goal && (
              <div className="flex flex-col gap-1 font-chat text-chat">
                {progress && (
                  <span className="font-ui text-[12px] text-text-3">
                    From {from || parent?.title || `the chat that started this ${word}`}
                  </span>
                )}
                <div className={cn("whitespace-pre-wrap [overflow-wrap:anywhere]", !wholeBrief && "line-clamp-3")}>
                  <PlainText text={goal.trim()} />
                </div>
                {goal.trim().split("\n").length > 3 || goal.length > 240 ? (
                  <button
                    type="button"
                    onClick={() => setWholeBrief(!wholeBrief)}
                    className="mt-1 font-ui text-[12px] font-medium text-text-3 hover:text-text"
                  >
                    {wholeBrief ? "Show less" : "Show all"}
                  </button>
                ) : null}
              </div>
            )}
            {plan && progress && <Steps steps={plan.steps} live={busy} />}
          </div>
        </Reveal>
      </div>
    </div>
  );
}

// The plan's steps. The finished ones before the step in progress fold into one line ("5 steps done"), so the steps
// left stay in view; a click opens them.
export function Steps({ steps, live }: { steps: PlanStep[]; live: boolean }) {
  const [open, setOpen] = useState(false);
  const left = steps.findIndex((s) => s.status !== "done");
  const finished = left < 0 ? steps.length : left;
  const folds = finished >= 2;
  const shown = folds && !open ? steps.slice(finished) : steps;
  const from = steps.length - shown.length;
  return (
    <ol className="m-0 flex max-h-[38vh] list-none flex-col gap-1 overflow-y-auto p-0">
      {folds && (
        <li>
          <button
            type="button"
            aria-expanded={open}
            onClick={() => setOpen(!open)}
            className="flex items-start gap-2.5 text-left text-[13px] leading-[1.45] text-text-3 hover:text-text"
          >
            <StepMark status="done" live={false} />
            <span className="flex items-center gap-1.5">
              {finished} steps done
              <ChevronDown className={cn("size-3 transition-transform duration-150", !open && "-rotate-90")} />
            </span>
          </button>
        </li>
      )}
      {shown.map((s, i) => (
        <li
          key={from + i}
          aria-current={s.status === "in_progress" ? "step" : undefined}
          className={cn(
            "flex items-start gap-2.5 text-[13px] leading-[1.45]",
            s.status === "done" ? "text-text-3" : s.status === "in_progress" ? "font-medium text-text" : "text-text-2",
            folds && open && from + i < finished && "pl-[25px]",
          )}
        >
          <StepMark status={s.status} live={live} />
          <span className="sr-only">
            {s.status === "done" ? "Completed: " : s.status === "in_progress" ? "In progress: " : "Pending: "}
          </span>
          <span className="min-w-0 [overflow-wrap:anywhere]">{s.text}</span>
        </li>
      ))}
    </ol>
  );
}

function StepMark({ status, live }: { status: PlanStep["status"]; live: boolean }) {
  if (status === "done")
    return (
      <span
        className="mt-[2px] flex size-[15px] shrink-0 items-center justify-center rounded-full bg-text-3 text-bg"
        aria-hidden
      >
        <Check className="size-[10px]" strokeWidth={3} />
      </span>
    );
  if (status === "in_progress")
    return (
      <span
        className="mt-[2px] flex size-[15px] shrink-0 items-center justify-center rounded-full border-[1.5px] border-text"
        aria-hidden
      >
        <span
          className={cn("size-[6px] rounded-full bg-text", live && "animate-[pulse-dot_1.1s_ease-in-out_infinite]")}
        />
      </span>
    );
  return (
    <span aria-hidden className="mt-[2px] size-[15px] shrink-0 rounded-full border-[1.5px] border-border-strong" />
  );
}
