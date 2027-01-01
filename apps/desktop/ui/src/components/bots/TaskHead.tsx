// A bot's task open in the side panel: what it is and where it stands, above its conversation. Its title, what it was
// asked to do, its state and when it last moved, what it made (folded until opened) and its plan;
// and the task's actions: step to the bot's previous or next task and open it in the main view. Mark as done sits
// above the message box (TaskDone), which writes to the task. The details fold to the first lines while the person
// reads further down.

import { Check, ChevronDown, ChevronLeft, ChevronRight, Maximize2 } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { ArtifactThumbs, useFreshArtifacts, useTaskArtifacts } from "@/components/bots/TaskArtifacts";
import { PlanMeter, progressOf, Steps } from "@/components/chat/Plan";
import { StateDot } from "@/components/shell/Threads";
import { Button } from "@/components/ui/button";
import { Reveal } from "@/components/ui/reveal";
import { Tip } from "@/components/ui/tip";
import { canMarkTaskDone, currentTaskReceipt, taskLabel, taskOutcomeDetail, taskStand } from "@/lib/botTasks";
import { cn } from "@/lib/cn";
import { agoWords } from "@/lib/format";
import type { Plan, ThreadInfo } from "@/lib/types";
import { call, resume } from "@/store/app";
import { useSessionTasks } from "@/store/sessionThreads";
import { toast } from "@/store/toast";
import { swapChatTab } from "@/store/workbench";
import { activityLine } from "@/lib/activity";

const oneLine = (text: string) =>
  text
    .replace(/[#*_`>]/g, "")
    .replace(/\s+/g, " ")
    .trim();

export function TaskHead({
  id,
  chat,
  title,
  brief,
  plan,
  busy,
  scrolled,
}: {
  id: string;
  chat: string; // the bot's chat, whose task this is
  title: string;
  brief: string | null; // what the task was asked to do
  plan: Plan | null;
  busy: boolean;
  scrolled: boolean;
}) {
  const { tasks: snapshot } = useSessionTasks(chat);
  const tasks = useMemo(() => [...snapshot].sort((a, b) => b.started - a.started), [snapshot]);
  const at = tasks.findIndex((t) => t.id === id);
  const t = at >= 0 ? tasks[at] : null;
  const prev = at > 0 ? tasks[at - 1] : null;
  const next = at >= 0 && at < tasks.length - 1 ? tasks[at + 1] : null;
  const stand = t ? taskStand(t) : null;
  const current = busy && stand !== "waiting" ? "working" : stand;
  const progress = progressOf(plan);
  const arts = useTaskArtifacts().get(id) || [];
  useFreshArtifacts(t?.updated || 0);
  const [choice, setChoice] = useState<boolean | null>(null);
  const [wholeBrief, setWholeBrief] = useState(false);
  const [showArts, setShowArts] = useState(false);
  useEffect(() => setChoice(null), [scrolled]);
  const open = choice ?? !scrolled;

  const description = useMemo(() => {
    const text = brief?.trim() || "";
    return text && oneLine(text) !== oneLine(title) ? text : "";
  }, [brief, title]);
  const status = current === "working" ? activityLine(t?.doing) : t ? taskLabel(t) : "";
  const outcomeDetail = t && !busy ? taskOutcomeDetail(t) : "";

  const go = (to: ThreadInfo | null) => to && swapChatTab(id, to.id, to.title);

  return (
    <div className="appearance-chrome shrink-0 border-b border-border bg-bg px-4 py-2.5 font-ui">
      <div className="flex items-center gap-1">
        <Tip label={prev ? `Previous task: ${prev.title}` : null}>
          <Button
            variant="ghost"
            size="icon"
            aria-label="Previous task"
            className="p-[4px]"
            disabled={!prev}
            onClick={() => go(prev)}
          >
            <ChevronLeft />
          </Button>
        </Tip>
        <Tip label={next ? `Next task: ${next.title}` : null}>
          <Button
            variant="ghost"
            size="icon"
            aria-label="Next task"
            className="p-[4px]"
            disabled={!next}
            onClick={() => go(next)}
          >
            <ChevronRight />
          </Button>
        </Tip>
        {at >= 0 && (
          <span className="ml-1 text-[12px] tabular-nums text-text-3">
            {at + 1} of {tasks.length}
          </span>
        )}
        <span className="ml-auto flex items-center gap-1">
          <Tip label="Open in the main view">
            <Button
              variant="ghost"
              size="icon"
              aria-label="Open in the main view"
              className="p-[5px]"
              onClick={() => void resume(id).catch((e) => toast(String(e)))}
            >
              <Maximize2 />
            </Button>
          </Tip>
        </span>
      </div>

      <button
        type="button"
        aria-expanded={open}
        onClick={() => setChoice(!open)}
        className="mt-1.5 flex w-full items-start gap-2 text-left"
      >
        <span
          className={cn(
            "min-w-0 flex-1 text-[15px] font-semibold leading-snug [overflow-wrap:anywhere]",
            open ? "line-clamp-3" : "truncate",
          )}
        >
          {title}
        </span>
        <ChevronDown
          className={cn("mt-1 size-3.5 shrink-0 text-text-3 transition-transform duration-150", open && "rotate-180")}
        />
      </button>
      <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-[12.5px] text-text-2">
        <span className="flex min-w-0 max-w-full items-center gap-2">
          {current && <StateDot state={current} />}
          <span
            className={cn(
              "min-w-0 truncate",
              (current === "waiting" || current === "complete") && "font-semibold text-text",
            )}
          >
            {status}
          </span>
          {/* In a narrow panel the time gives way first, so what the task is doing stays readable. */}
          {t && (
            <span className="min-w-0 shrink-[100] truncate whitespace-nowrap text-text-3">· {agoWords(t.updated)}</span>
          )}
        </span>
        {progress && <PlanMeter p={progress} className="ml-auto shrink-0" />}
      </div>

      {outcomeDetail && (
        <p className="m-0 mt-1 line-clamp-3 text-[12.5px] text-text-2 [overflow-wrap:anywhere]" title={outcomeDetail}>
          {outcomeDetail}
        </p>
      )}
      <Reveal open={open}>
        <div className="flex flex-col gap-2.5 pt-2.5">
          {description && (
            <div className="text-[13px] text-text-2">
              <div className={cn("whitespace-pre-wrap [overflow-wrap:anywhere]", !wholeBrief && "line-clamp-3")}>
                {description}
              </div>
              {(description.split("\n").length > 3 || description.length > 240) && (
                <button
                  type="button"
                  onClick={() => setWholeBrief(!wholeBrief)}
                  className="mt-0.5 text-[12px] font-medium text-text-3 hover:text-text"
                >
                  {wholeBrief ? "Show less" : "Show all"}
                </button>
              )}
            </div>
          )}
          {!!arts.length && (
            <div className="flex flex-col gap-1.5">
              <button
                type="button"
                aria-expanded={showArts}
                onClick={() => setShowArts(!showArts)}
                className="flex items-center gap-1 self-start text-[11.5px] font-medium text-text-3 hover:text-text"
              >
                Artifacts · {arts.length}
                <ChevronDown className={cn("size-3 transition-transform duration-150", !showArts && "-rotate-90")} />
              </button>
              {showArts && <ArtifactThumbs arts={arts} size="md" />}
            </div>
          )}
          {plan && progress && <Steps steps={plan.steps} live={busy} />}
        </div>
      </Reveal>
    </div>
  );
}

// Legacy manual resolution and review-only acceptance. Sign-off for further work is a reply to the task, not completion.
export function TaskDone({
  id,
  chat,
  busy,
  changed,
}: {
  id: string;
  chat: string;
  busy: boolean;
  changed: () => void; // the task's state changed here: read it again
}) {
  const { tasks, again } = useSessionTasks(chat);
  const t = tasks.find((x) => x.id === id) || null;
  const [marking, setMarking] = useState(false);
  if (busy || !t) return null;
  const receipt = currentTaskReceipt(t);
  const outcome = receipt?.outcome;
  if (taskStand(t) === "done" && outcome?.kind === "review" && outcome.requires_action) {
    return (
      <p className="m-0 border-t border-border px-3 pt-2 text-[12px] text-text-2">
        Reply with your decision or requested changes. Further work is still required.
      </p>
    );
  }
  if (!canMarkTaskDone(t)) return null;
  const mark = () => {
    setMarking(true);
    call("complete_task", { id, complete: true, ...(receipt ? { attempt_id: receipt.attempt_id } : {}) })
      .then(() => (again(), changed()))
      .catch((e) => toast(String(e)))
      .finally(() => setMarking(false));
  };
  return (
    <div className="flex shrink-0 justify-end border-t border-border px-3 pb-0.5 pt-2 font-ui">
      <Button size="sm" variant="outline" disabled={marking} onClick={mark}>
        <Check />
        {outcome?.kind === "review" ? "Accept review" : "Mark as done"}
      </Button>
    </div>
  );
}
