import { CornerUpLeft, Hand, Split, Square } from "lucide-react";
import { DropdownMenu } from "radix-ui";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuHeading, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { PlanMeter } from "@/components/chat/Plan";
import { taskLabel, taskNeedsYou, taskOutcomeDetail, taskStand } from "@/lib/botTasks";
import { cn } from "@/lib/cn";
import { navigationIconClass } from "@/lib/navigationIcons";
import { ago } from "@/lib/format";
import type { ThreadInfo, WaitingItem } from "@/lib/types";
import { resume, useApp } from "@/store/app";
import { approvalsOf, openWaiting, stopThread, useThreads, whereOf } from "@/store/threads";
import { openChatTab } from "@/store/workbench";
import { threadWord, useInBot } from "@/components/bots/words";
import { RAIL_TIP_DELAY, railButtonClass, RailName, railTip } from "./railParts";
import { activityLine } from "@/lib/activity";

// The open session's threads, the session a thread was started by, and what waits on the person: the header's
// threads button and back link, and the "waiting on you" count in the header and on the rail.

const STATES: Record<string, string> = {
  starting: "Starting",
  working: "Working",
  waiting: "Waiting on you",
  "waiting on you": "Waiting on you",
  done: "Done",
  stopped: "Stopped",
  failed: "Failed",
};
export const threadState = (s: string) => STATES[s] || s;

// A small count over an icon.
export function Badge({ n, strong, inline }: { n: number; strong?: boolean; inline?: boolean }) {
  if (!n) return null;
  return (
    <span
      className={cn(
        inline ? "ml-auto" : "absolute -right-0.5 -top-0.5",
        "enter-fade flex h-[15px] min-w-[15px] items-center justify-center rounded-full px-1 font-ui text-[10px] font-semibold leading-none",
        strong ? "bg-accent text-accent-text" : "border border-border-strong bg-bg text-text-2",
      )}
    >
      {n > 99 ? "99+" : n}
    </span>
  );
}

export function StateDot({ state }: { state: string }) {
  return (
    <span
      className={cn(
        "size-[7px] shrink-0 rounded-full",
        state === "working" || state === "starting"
          ? "animate-[pulse-dot_1.1s_ease-in-out_infinite] bg-text"
          : state === "waiting"
            ? "bg-text"
            : state === "failed"
              ? "border border-text"
              : "bg-border-strong",
      )}
    />
  );
}

// The header's threads button: how many threads the open session started (and whether one waits on the person), and
// the list of them, each with its state and last report, to open in the side panel or stop.
export function ThreadsButton() {
  const threads = useThreads((s) => s.threads);
  const bot = useInBot();
  // A bot's chat lists its tasks in the side panel's Tasks tab instead.
  if (!threads.length || bot) return null;
  const waiting = threads.filter((t) =>
    t.lifecycle_known || t.attempt_id || t.outcome ? taskNeedsYou(t) : t.state === "waiting",
  ).length;
  const working = threads.filter((t) => t.state === "working" || t.state === "starting").length;
  const label = `${bot ? "Tasks" : "Threads"} (${threads.length}${working ? `, ${working} working` : ""}${waiting ? `, ${waiting} waiting on you` : ""})`;
  return (
    <Menu>
      <Tip label={label}>
        <MenuTrigger asChild>
          <Button variant="ghost" size="icon" aria-label={label} className="relative">
            <Split />
            <Badge n={waiting || threads.length} strong={!!waiting} />
          </Button>
        </MenuTrigger>
      </Tip>
      <MenuContent align="start" className="w-[min(400px,calc(100vw-24px))]">
        <MenuHeading>{bot ? "Tasks" : "Threads"}</MenuHeading>
        {threads.map((t) => (
          <ThreadRow key={t.id} t={t} word={threadWord(bot)} />
        ))}
      </MenuContent>
    </Menu>
  );
}

function ThreadRow({ t, word }: { t: ThreadInfo; word: string }) {
  const live = t.state === "working" || t.state === "starting" || t.state === "waiting";
  const working = t.state === "working" || t.state === "starting";
  const stand = taskStand(t);
  const line = t.waiting
    ? `Asks to run ${t.waiting.tool}: ${t.waiting.what}`
    : working
      ? activityLine(t.doing)
      : oneLine(taskOutcomeDetail(t) || t.last || "");
  return (
    <DropdownMenu.Item
      onSelect={() => openChatTab(t.id, t.title)}
      className="group/t flex cursor-pointer select-none items-start gap-2.5 rounded-sm px-2.5 py-[7px] outline-none data-[highlighted]:bg-surface-2"
    >
      <span className="mt-[6px]">
        <StateDot state={stand} />
      </span>
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="flex items-baseline gap-2">
          <span className="truncate text-[13px] font-medium">{t.title || t.id}</span>
          <span
            className={cn(
              "ml-auto shrink-0 text-[11.5px] text-text-3",
              stand === "waiting" && "font-semibold text-text",
            )}
          >
            {t.lifecycle_known || t.attempt_id || t.outcome || t.complete ? taskLabel(t) : threadState(t.state)}
          </span>
        </span>
        {line && <span className="line-clamp-2 text-[12px] leading-snug text-text-2">{line}</span>}
        <span className="flex items-center gap-2 text-[11.5px] text-text-3">
          <span>
            {ago(t.updated)}
            {t.unread ? ` · ${t.unread} unread` : ""}
          </span>
          {t.plan && <PlanMeter p={t.plan} className="ml-auto" />}
        </span>
      </span>
      {live && (
        <Tip label={`Stop this ${word}'s turn`}>
          <button
            type="button"
            aria-label={`Stop ${t.title || t.id}`}
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
              void stopThread(t.id);
            }}
            className="mt-0.5 rounded-sm p-1 text-text-3 opacity-0 hover:bg-surface hover:text-text focus-visible:opacity-100 group-hover/t:opacity-100 group-data-[highlighted]/t:opacity-100"
          >
            <Square className="size-3.5" />
          </button>
        </Tip>
      )}
    </DropdownMenu.Item>
  );
}

// For a thread, the session that started it: a quiet link back to it.
export function ThreadOf() {
  const opened = useApp((s) => s.threadOf);
  const read = useThreads((s) => s.of);
  const parent = read || opened;
  const word = threadWord(useInBot());
  if (!parent) return null;
  const name = parent.title || parent.id;
  if (!parent.exists)
    return (
      <span className="ml-1 flex min-w-0 shrink items-center gap-1 text-[12px] text-text-3">
        <CornerUpLeft className="size-[13px] shrink-0" />
        <span className="truncate">{word === "task" ? "Task" : "Thread"} of a deleted chat</span>
      </span>
    );
  return (
    <Tip label={`Open the chat that started this ${word}: ${name}`}>
      <button
        type="button"
        onClick={() => void resume(parent.id).catch(() => {})}
        className="ml-1 flex min-w-0 max-w-[260px] shrink items-center gap-1 rounded-sm px-1.5 py-[3px] text-[12px] text-text-3 hover:bg-surface-2 hover:text-text"
      >
        <CornerUpLeft className="size-[13px] shrink-0" />
        <span className="shrink-0">{word === "task" ? "Task" : "Thread"} of</span>
        <span className="truncate font-medium text-text-2">{name}</span>
      </button>
    </Tip>
  );
}

const GROUPS: { kind: WaitingItem["kind"]; name: string }[] = [
  { kind: "approval", name: "Approvals" },
  { kind: "question", name: "Questions" },
  { kind: "review", name: "Ready to review" },
  { kind: "failed", name: "Failed runs" },
];

// What waits on the person, a group for each kind that has any, newest first, each row opening where it is answered.
function WaitingList({ list }: { list: WaitingItem[] }) {
  if (!list.length) return <p className="m-0 px-2.5 py-2 text-[12.5px] text-text-3">Nothing waits on you.</p>;
  return (
    <>
      {GROUPS.map(({ kind, name }) => {
        const rows = list.filter((w) => w.kind === kind).sort((a, b) => b.since - a.since);
        if (!rows.length) return null;
        return (
          <DropdownMenu.Group key={kind}>
            <MenuHeading className="flex justify-between">
              <span>{name}</span>
              <span>{rows.length}</span>
            </MenuHeading>
            {rows.map((w) => (
              <DropdownMenu.Item
                key={`${w.kind} ${w.session} ${w.since}`}
                onSelect={() => openWaiting(w)}
                className="flex cursor-pointer select-none flex-col gap-0.5 rounded-sm px-2.5 py-[7px] outline-none data-[highlighted]:bg-surface-2"
              >
                <span className="flex items-baseline gap-2">
                  <span className="truncate text-[13px] font-medium">{whereOf(w)}</span>
                  <span className="ml-auto shrink-0 text-[11.5px] text-text-3">{ago(w.since)}</span>
                </span>
                {kind === "approval" ? (
                  <span className="truncate font-code text-[12px] text-text-2">
                    {w.tool} {w.what}
                  </span>
                ) : (
                  w.what && <span className="truncate text-[12px] text-text-2">{w.what}</span>
                )}
              </DropdownMenu.Item>
            ))}
          </DropdownMenu.Group>
        );
      })}
    </>
  );
}

const countLabel = (n: number) => (n ? `${n} waiting on you` : "Nothing waits on you");

// The header's count of tool calls waiting for a yes, shown while one does.
export function WaitingPill() {
  const list = approvalsOf(useThreads((s) => s.waiting));
  if (!list.length) return null;
  return (
    <Menu>
      <MenuTrigger asChild>
        <button
          type="button"
          aria-label={countLabel(list.length)}
          className="enter-fade flex h-7 shrink-0 items-center gap-1.5 rounded-full bg-accent px-2.5 text-[12px] font-semibold text-accent-text hover:opacity-90"
        >
          <Hand className="size-3.5" />
          {list.length} waiting on you
        </button>
      </MenuTrigger>
      <MenuContent align="end" className="w-[min(380px,calc(100vw-24px))]">
        <WaitingList list={list} />
      </MenuContent>
    </Menu>
  );
}

// The rail's button: everything that waits, counted in a badge, always there.
export function WaitingRailButton({ expanded }: { expanded: boolean }) {
  const list = useThreads((s) => s.waiting);
  const label = countLabel(list.length);
  return (
    <Menu>
      <Tip
        label={expanded ? null : railTip("Waiting on you", list.length ? String(list.length) : undefined)}
        side="right"
        delay={RAIL_TIP_DELAY}
      >
        <MenuTrigger asChild>
          <Button variant="ghost" size="rail" aria-label={label} className={cn("relative", railButtonClass(expanded))}>
            <Hand className={navigationIconClass("amber")} />
            {expanded && <RailName name="Waiting on you" />}
            <Badge n={list.length} strong inline={expanded} />
          </Button>
        </MenuTrigger>
      </Tip>
      <DropdownMenu.Portal>
        <DropdownMenu.Content
          side="right"
          align="start"
          sideOffset={6}
          collisionPadding={8}
          className="float z-40 flex w-[min(380px,calc(100vw-24px))] max-h-[var(--radix-dropdown-menu-content-available-height)] flex-col overflow-y-auto rounded-md border border-border-strong bg-bg p-[5px] shadow-pop"
        >
          <WaitingList list={list} />
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </Menu>
  );
}

const oneLine = (t: string) => t.replace(/\s+/g, " ").trim();
