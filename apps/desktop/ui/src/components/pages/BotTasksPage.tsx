import { Ellipsis, Pause, Pencil, Play, Plus, Repeat, Trash2 } from "lucide-react";
import { useCallback, useEffect, useMemo, useState, type FormEvent } from "react";
import { PlanMeter } from "@/components/chat/Plan";
import { StateDot, threadState } from "@/components/shell/Threads";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Caption, Tag } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { ago, runTime } from "@/lib/format";
import type { Bot, Schedule, SessionThreads, ThreadInfo } from "@/lib/types";
import { call, openBot, refreshProjects, showPage, type BotView } from "@/store/app";
import {
  addSuggested,
  repeatsLabel,
  stateWord,
  suggestedWhen,
  dismissSuggested,
  openScheduleDialog,
  refreshSchedules,
  removeSchedule,
  routineKey,
  runNow,
  setPaused,
  statusWord,
  useSched,
  type Suggested,
} from "@/store/schedules";
import { toast } from "@/store/toast";
import { openChatTab } from "@/store/workbench";
import { PageHead } from "./common";

// A bot's tasks, as the sidebar lists them under the bot. A task is a thread of the bot's chat: one its chat started,
// a routine run, work another bot asked for, or one the person added here.
// - All: every task, grouped by where it stands, with a box to add one.
// - Suggested: the routines the bot suggested in its chat that the person hasn't added or dismissed.
// - Scheduled: the bot's routines.
export function BotTasksPage({ b, view }: { b: Bot; view: BotView }) {
  return (
    <div className="flex-1 overflow-y-auto px-8 pb-10 pt-7 max-[700px]:px-4" aria-live="polite">
      <div className="mx-auto flex max-w-[860px] flex-col gap-[18px]">
        {view === "all" && <AllTasks b={b} />}
        {view === "suggested" && <SuggestedRoutines b={b} />}
        {view === "scheduled" && <Scheduled b={b} />}
      </div>
    </div>
  );
}

// The bot's tasks, read again every few seconds while the page is open.
function useTasks(chat: string | null | undefined): { tasks: ThreadInfo[]; loaded: boolean; again: () => void } {
  const [tasks, setTasks] = useState<ThreadInfo[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [tick, setTick] = useState(0);
  useEffect(() => {
    if (!chat) {
      setTasks([]);
      setLoaded(true);
      return;
    }
    let live = true;
    const read = () =>
      call<SessionThreads>("session_threads", { id: chat })
        .then((r) => live && (setTasks(r.threads), setLoaded(true)))
        .catch(() => live && setLoaded(true));
    void read();
    const timer = window.setInterval(read, 3000);
    return () => {
      live = false;
      window.clearInterval(timer);
    };
  }, [chat, tick]);
  return { tasks, loaded, again: useCallback(() => setTick((t) => t + 1), []) };
}

// Where a task stands, in the order All shows them.
const GROUPS: { key: string; label: string; states: string[] }[] = [
  { key: "waiting", label: "Waiting on you", states: ["waiting"] },
  { key: "working", label: "Working", states: ["working", "starting"] },
  { key: "failed", label: "Failed", states: ["failed"] },
  { key: "stopped", label: "Stopped", states: ["stopped"] },
  { key: "done", label: "Done", states: ["done"] },
  { key: "complete", label: "Complete", states: [] }, // the ones the person marked complete
];
const groupOf = (t: ThreadInfo) => (t.complete ? "complete" : GROUPS.find((g) => g.states.includes(t.state))?.key);

// The groups that have tasks, newest first in each.
const useGrouped = (tasks: ThreadInfo[]) =>
  useMemo(() => GROUPS.map((g) => ({ ...g, list: tasks.filter((t) => groupOf(t) === g.key).sort((x, y) => y.updated - x.updated) })).filter((g) => g.list.length), [tasks]);

function AllTasks({ b }: { b: Bot }) {
  const { tasks, loaded, again } = useTasks(b.chat);
  const groups = useGrouped(tasks);
  return (
    <>
      <PageHead title="All tasks" />
      <AddTask b={b} added={again} />
      {groups.map((g) => (
        <section key={g.key} aria-label={g.label} className="flex flex-col gap-2">
          <Caption>
            {g.label} · {g.list.length}
          </Caption>
          <div className="overflow-hidden rounded-md border border-border">
            {g.list.map((t) => (
              <TaskRow key={t.id} b={b} t={t} />
            ))}
          </div>
        </section>
      ))}
      {loaded && !tasks.length && <p className="m-0 rounded-md border border-dashed border-border-strong px-4 py-5 text-text-3">No tasks yet.</p>}
    </>
  );
}

// The same groups in the side panel of the bot's chat, which opens on them. A task opens in a tab beside them.
export function BotTaskGroups({ b }: { b: Bot }) {
  const { tasks, loaded } = useTasks(b.chat);
  const groups = useGrouped(tasks);
  return (
    <div className="scroll-hidden h-full overflow-y-auto pb-4" aria-live="polite">
      {groups.map((g) => (
        <section key={g.key} aria-label={g.label} className="pt-3">
          <h3 className="m-0 px-3 pb-1 text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">
            {g.label} <span className="font-normal">{g.list.length}</span>
          </h3>
          <ul className="m-0 list-none p-0 px-1.5">
            {g.list.map((t) => (
              <li key={t.id}>
                <PanelTask t={t} />
              </li>
            ))}
          </ul>
        </section>
      ))}
      {loaded && !tasks.length && <p className="m-0 px-3 py-3 text-[12.5px] text-text-3">No tasks yet.</p>}
    </div>
  );
}

function PanelTask({ t }: { t: ThreadInfo }) {
  const line = taskLine(t);
  return (
    <button type="button" onClick={() => openChatTab(t.id, t.title)} className="flex w-full items-start gap-2.5 rounded-sm px-1.5 py-1.5 text-left hover:bg-surface-2">
      <span className="mt-[6px] flex">
        <StateDot state={t.state} />
      </span>
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="flex items-baseline gap-2 text-[13px]">
          <span className="truncate">{t.title || t.id}</span>
          <span className="ml-auto shrink-0 text-[11.5px] text-text-3">{ago(t.updated)}</span>
        </span>
        {line && <span className="truncate text-[11.5px] text-text-3">{line}</span>}
      </span>
      <span className="sr-only">{threadState(t.state)}</span>
    </button>
  );
}

const taskLine = (t: ThreadInfo) => {
  const working = t.state === "working" || t.state === "starting";
  return t.waiting ? `Asks to run ${t.waiting.tool}: ${t.waiting.what}` : working && t.plan?.now ? `Now: ${t.plan.now}` : t.last ? oneLine(t.last) : "";
};

// A box to add a task: it starts at once, as a task of the bot's chat.
function AddTask({ b, added }: { b: Bot; added: () => void }) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const task = text.trim();
    if (!task || busy) return;
    setBusy(true);
    try {
      const chat = b.chat || (await call<string>("bot_chat", { id: b.id }));
      if (!b.chat) void refreshProjects();
      await call("add_task", { chat, text: task });
      setText("");
      added();
    } catch (err) {
      toast(`Couldn't add the task: ${String(err)}`, 7000);
    } finally {
      setBusy(false);
    }
  };
  return (
    <form onSubmit={(e) => void submit(e)} className="flex items-center gap-2">
      <input
        value={text}
        onChange={(e) => setText(e.target.value)}
        placeholder={`Add a task for ${b.name}`}
        aria-label={`Add a task for ${b.name}`}
        disabled={b.offline}
        className="min-w-0 flex-1 rounded-sm border border-border-strong bg-bg px-[10px] py-[7px] text-text outline-none placeholder:text-text-3 focus:border-text"
      />
      <Button type="submit" variant="primary" disabled={!text.trim() || busy || b.offline}>
        <Plus />
        Add task
      </Button>
    </form>
  );
}

// One task: where it stands and its latest line. It opens beside the bot's chat.
function TaskRow({ b, t }: { b: Bot; t: ThreadInfo }) {
  const line = taskLine(t);
  const open = async () => {
    await openBot(b.id);
    openChatTab(t.id, t.title);
  };
  return (
    <button
      type="button"
      onClick={() => void open().catch((e) => toast(String(e), 6000))}
      className="flex w-full items-start gap-2.5 px-3.5 py-2.5 text-left hover:bg-side [&+&]:border-t [&+&]:border-border"
    >
      <span className="mt-[7px] flex">
        <StateDot state={t.state} />
      </span>
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="flex items-baseline gap-2">
          <span className="truncate font-medium">{t.title || t.id}</span>
          {t.plan && <PlanMeter p={t.plan} className="ml-auto" />}
          <span className={cn("shrink-0 text-[12px] text-text-3", !t.plan && "ml-auto")}>{ago(t.updated)}</span>
        </span>
        {line && <span className="line-clamp-2 text-[12.5px] leading-snug text-text-2">{line}</span>}
      </span>
      <span className="sr-only">{threadState(t.state)}</span>
    </button>
  );
}

const oneLine = (text: string) => text.replace(/[#*_`>]/g, "").replace(/\s+/g, " ").trim();

// The routines the bot suggested in its chat, to add or dismiss.
function SuggestedRoutines({ b }: { b: Bot }) {
  const [list, setList] = useState<Suggested[] | null>(null);
  const routines = useSched((s) => s.list);
  useEffect(() => void refreshSchedules(), []);
  useEffect(() => {
    if (!b.chat) return setList([]);
    let live = true;
    call<Suggested[]>("chat_suggestions", { chat: b.chat })
      .then((r) => live && setList(r))
      .catch(() => live && setList([]));
    return () => {
      live = false;
    };
  }, [b.chat]);
  const open = (list || []).filter(
    (r) => !b.dismissed.includes(routineKey(r)) && !routines.some((s) => s.bot === b.id && s.name.toLowerCase() === r.name.trim().toLowerCase()),
  );
  return (
    <>
      <PageHead title="Suggested" />
      {open.map((r) => (
        <SuggestedCard key={routineKey(r)} b={b} r={r} />
      ))}
      {list && !open.length && <p className="m-0 rounded-md border border-dashed border-border-strong px-4 py-5 text-text-3">Nothing suggested.</p>}
    </>
  );
}

function SuggestedCard({ b, r }: { b: Bot; r: Suggested }) {
  const when = useMemo(() => {
    try {
      return suggestedWhen(r);
    } catch {
      return "";
    }
  }, [r]);
  return (
    <div className="overflow-hidden rounded-md border border-border">
      <div className="flex items-center gap-2 border-b border-border bg-surface px-3.5 py-2">
        <Repeat className="size-3.5 shrink-0 text-text-3" />
        <span className="min-w-0 truncate font-semibold">{r.name}</span>
        <span className="ml-auto shrink-0 text-[12px] text-text-3">{when}</span>
      </div>
      <div className="px-3.5 py-2.5">
        <div className="line-clamp-4 whitespace-pre-wrap text-[13px] text-text-2 [overflow-wrap:anywhere]">{r.instructions}</div>
        <div className="mt-2.5 flex justify-end gap-2">
          <Button size="sm" variant="ghost" onClick={() => void dismissSuggested(b.id, r)}>
            Dismiss
          </Button>
          <Button size="sm" onClick={() => void addSuggested(b.id, r)}>
            Add
          </Button>
        </div>
      </div>
    </div>
  );
}

// The bot's routines.
function Scheduled({ b }: { b: Bot }) {
  const list = useSched((s) => s.list);
  const routines = useMemo(() => list.filter((x) => x.bot === b.id), [list, b.id]);
  const loaded = useSched((s) => s.loaded);
  useEffect(() => void refreshSchedules(), []);
  return (
    <>
      <PageHead title="Scheduled">
        <Button onClick={() => openScheduleDialog(null, b.id, b.id)}>
          <Plus />
          New routine
        </Button>
      </PageHead>
      {routines.length ? (
        <div role="table" aria-label="Routines" className="overflow-hidden rounded-md border border-border">
          <div
            role="row"
            className="grid grid-cols-[minmax(0,1.6fr)_minmax(0,1fr)_minmax(0,1.4fr)_64px] gap-3 border-b border-border bg-surface px-3.5 py-2 text-[12px] text-text-3"
          >
            <span role="columnheader">Routine</span>
            <span role="columnheader">Repeats</span>
            <span role="columnheader">Last run</span>
            <span />
          </div>
          {routines.map((r) => (
            <RoutineRow key={r.id} r={r} />
          ))}
        </div>
      ) : (
        loaded && <p className="m-0 rounded-md border border-dashed border-border-strong px-4 py-5 text-text-3">Nothing scheduled.</p>
      )}
    </>
  );
}

// How the latest finished or waiting run went: when it started and its outcome, or a run of failures.
function lastRun(r: Schedule, tz?: string): { text: string; asks: boolean } | null {
  const last = r.runs[r.runs.length - 1];
  if (!last) return null;
  const asks = last.status === "running" && !!last.waiting;
  let failed = 0;
  for (const x of [...r.runs].reverse()) {
    if (x.status === "missed" || x.status === "skipped") continue;
    if (x.status !== "failed") break;
    failed++;
  }
  const outcome = failed > 1 ? `failed ${failed} times` : statusWord(last).toLowerCase();
  return { text: `${runTime(last.started, tz)}, ${outcome}`, asks };
}

function RoutineRow({ r }: { r: Schedule }) {
  const tz = useSched((s) => s.timezone) || undefined;
  const last = lastRun(r, tz);
  const running = r.runs.some((x) => x.status === "running");
  const open = () => showPage({ kind: "schedule", id: r.id });
  return (
    <div
      role="row"
      tabIndex={0}
      onClick={open}
      onKeyDown={(e) => {
        if (e.key === "Enter" && e.target === e.currentTarget) open();
      }}
      className="group grid cursor-pointer grid-cols-[minmax(0,1.6fr)_minmax(0,1fr)_minmax(0,1.4fr)_64px] items-center gap-3 px-3.5 py-2 [&+&]:border-t [&+&]:border-border hover:bg-side"
    >
      <span role="cell" className="flex min-w-0 items-center gap-2 font-medium">
        <span className="truncate">{r.name}</span>
        {stateWord(r) && <Tag>{stateWord(r)}</Tag>}
      </span>
      <span role="cell" className="line-clamp-2 text-[12.5px] text-text-2">
        {repeatsLabel(r)}
      </span>
      <span role="cell" className={cn("flex min-w-0 items-center gap-2 text-[12.5px]", last?.asks ? "font-medium text-text" : "text-text-2")}>
        {last ? (
          <>
            <span className={cn("size-[7px] shrink-0 rounded-full", last.asks ? "bg-text" : "bg-border-strong")} />
            <span className="truncate">{last.text}</span>
          </>
        ) : (
          <span className="text-text-3">Not yet</span>
        )}
      </span>
      <span role="cell" className="flex items-center justify-end gap-0.5" onClick={(e) => e.stopPropagation()}>
        <Tip label="Run it now">
          <Button variant="ghost" size="icon" aria-label={`Run ${r.name} now`} className="p-[5px]" disabled={running} onClick={() => void runNow(r)}>
            <Play />
          </Button>
        </Tip>
        <Menu>
          <MenuTrigger asChild>
            <Button variant="ghost" size="icon" aria-label={`More for ${r.name}`} className="p-[5px]">
              <Ellipsis />
            </Button>
          </MenuTrigger>
          <MenuContent>
            <MenuItem onSelect={() => openScheduleDialog(r)}>
              <Pencil />
              Edit
            </MenuItem>
            {!r.ended && (
              <MenuItem onSelect={() => void setPaused(r, !r.paused)}>
                {r.paused ? <Play /> : <Pause />}
                {r.paused ? "Resume" : "Pause"}
              </MenuItem>
            )}
            <MenuSep />
            <MenuItem danger onSelect={() => void removeSchedule(r)}>
              <Trash2 />
              Delete
            </MenuItem>
          </MenuContent>
        </Menu>
      </span>
    </div>
  );
}
