import { Check, ChevronDown, CornerDownRight } from "lucide-react";
import { useEffect, useState } from "react";
import { Reveal } from "@/components/ui/reveal";
import { cn } from "@/lib/cn";
import { PlainText } from "@/lib/markdown";
import type { Plan, PlanProgress, PlanStep } from "@/lib/types";
import { useScoped } from "./scope";
import { threadWord, useInBot } from "@/components/bots/words";

// Above the transcript: what a thread was asked to do (the brief from the session that started it) and the plan the
// model keeps with update_plan. It shrinks to one line while the person reads further down, and folds to one line
// once the work is done.

export function progressOf(plan: Plan | null): PlanProgress | null {
  if (!plan?.steps.length) return null;
  const now = plan.steps.find((s) => s.status === "in_progress") || plan.steps.find((s) => s.status !== "done");
  return {
    done: plan.steps.filter((s) => s.status === "done").length,
    total: plan.steps.length,
    now: now?.text || null,
  };
}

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

const firstLine = (text: string) =>
  text
    .trim()
    .split("\n")
    .find((l) => l.trim()) || "";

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
  const progress = progressOf(plan);
  // Done: every step ticked, or, with no plan, the thread answered and stopped.
  const finished = !busy && (progress ? progress.done === progress.total : replied);
  // The person's own choice: open a folded card, or fold an open one. Scrolling or finishing starts over.
  const [choice, setChoice] = useState<boolean | null>(null);
  const [wholeBrief, setWholeBrief] = useState(false);
  useEffect(() => setChoice(null), [scrolled, finished]);
  if (!goal && !progress) return null;

  const folded = choice ?? (scrolled || finished);
  const title = goal ? firstLine(goal) : progress?.now || "Plan";
  // Finished: the meter already says "5 of 5", so the line holds only the goal.
  const line = finished ? "" : busy ? (progress?.now ?? "Working") : progress?.now ? `Next: ${progress.now}` : "";
  return (
    <div className="shrink-0 border-b border-border bg-bg px-6 font-ui">
      <div className="mx-auto w-full max-w-[calc(var(--measure)*var(--size-chat))]">
        <button
          type="button"
          aria-expanded={!folded}
          onClick={() => setChoice(!folded)}
          className="flex w-full items-center gap-2.5 py-2 text-left text-[13px]"
        >
          {goal ? <CornerDownRight className="size-3.5 shrink-0 text-text-3" /> : <ListMark />}
          {folded ? (
            <>
              <span className="min-w-[5rem] truncate font-medium">{title}</span>
              {/* The step is what changes, so the goal gives way first; the step keeps up to about half the line. */}
              {line && <span className="max-w-[55%] shrink-0 truncate text-text-3">· {line}</span>}
            </>
          ) : (
            <span className="min-w-0 truncate text-[12px] font-medium text-text-3">
              {goal ? `From ${from || parent?.title || `the chat that started this ${word}`}` : "Plan"}
            </span>
          )}
          <span className="ml-auto flex shrink-0 items-center gap-2.5">
            {progress && <PlanMeter p={progress} />}
            <ChevronDown
              className={cn("size-3.5 text-text-3 transition-transform duration-150", !folded && "rotate-180")}
            />
          </span>
        </button>
        <Reveal open={!folded}>
          <div className="flex flex-col gap-3 pb-3">
            {goal && (
              <div className="rounded-md border border-dashed border-border-strong bg-surface px-3.5 py-2.5 font-chat text-chat">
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

function ListMark() {
  return (
    <span className="flex size-3.5 shrink-0 flex-col justify-center gap-[2px]" aria-hidden>
      <span className="h-px w-full bg-text-3" />
      <span className="h-px w-full bg-text-3" />
      <span className="h-px w-2/3 bg-text-3" />
    </span>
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
          className={cn(
            "flex items-start gap-2.5 text-[13px] leading-[1.45]",
            s.status === "done" ? "text-text-3" : s.status === "in_progress" ? "font-medium text-text" : "text-text-2",
            folds && open && from + i < finished && "pl-[25px]",
          )}
        >
          <StepMark status={s.status} live={live} />
          <span className="min-w-0 [overflow-wrap:anywhere]">{s.text}</span>
        </li>
      ))}
    </ol>
  );
}

function StepMark({ status, live }: { status: PlanStep["status"]; live: boolean }) {
  if (status === "done")
    return (
      <span className="mt-[2px] flex size-[15px] shrink-0 items-center justify-center rounded-full bg-text-3 text-bg">
        <Check className="size-[10px]" strokeWidth={3} />
      </span>
    );
  if (status === "in_progress")
    return (
      <span className="mt-[2px] flex size-[15px] shrink-0 items-center justify-center rounded-full border-[1.5px] border-text">
        <span
          className={cn("size-[6px] rounded-full bg-text", live && "animate-[pulse-dot_1.1s_ease-in-out_infinite]")}
        />
      </span>
    );
  return <span className="mt-[2px] size-[15px] shrink-0 rounded-full border-[1.5px] border-border-strong" />;
}
