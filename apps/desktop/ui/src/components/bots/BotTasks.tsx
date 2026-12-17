// A bot's tasks, in the side panel of its chat. A task is a thread of the bot's chat: one its chat started, a routine
// run, work another bot asked for, or one the person added here.
// - All: the tasks still open, the routines the bot suggested, and the tasks marked complete, each in a group that folds.
// - Suggested: the routines the bot suggested in its chat that the person hasn't added or dismissed.
// - Scheduled: the bot's routines.

import { ArrowUp, ChevronRight, Circle, CircleCheck, CircleDashed, CircleDot, CircleDotDashed, CircleX, Lightbulb, ListFilter, Plus, Search, X } from "lucide-react";
import { useCallback, useEffect, useMemo, useState, type FormEvent, type ReactNode } from "react";
import { BotRoutines } from "@/components/bots/BotViews";
import { Button } from "@/components/ui/button";
import { Menu, MenuCheck, MenuContent, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { shortDate } from "@/lib/format";
import type { Bot, SessionThreads, ThreadInfo } from "@/lib/types";
import { call, refreshProjects, type BotView } from "@/store/app";
import { addSuggested, dismissSuggested, refreshSchedules, routineKey, suggestedWhen, useSched, type Suggested } from "@/store/schedules";
import { toast } from "@/store/toast";
import { openChatTab, setBotTasksView, useWb } from "@/store/workbench";

const VIEWS: { id: BotView; label: string }[] = [
  { id: "all", label: "All" },
  { id: "suggested", label: "Suggested" },
  { id: "scheduled", label: "Scheduled" },
];

// Where a task stands: the word under its title, its icon and whether it's the one thing in color.
type Stand = { key: string; word: string; icon: typeof Circle; tone: string; spin?: boolean };
const STANDS: Stand[] = [
  { key: "working", word: "Working", icon: CircleDashed, tone: "text-text", spin: true },
  { key: "waiting", word: "Waiting on you", icon: CircleDot, tone: "text-unseen" },
  { key: "done", word: "Ready for review", icon: Circle, tone: "text-unseen" },
  { key: "failed", word: "Failed", icon: CircleX, tone: "text-text" },
  { key: "stopped", word: "Stopped", icon: CircleDotDashed, tone: "text-text-3" },
  { key: "complete", word: "Complete", icon: CircleCheck, tone: "text-text-3" },
];
const standOf = (t: ThreadInfo): Stand =>
  STANDS.find((s) => s.key === (t.complete ? "complete" : t.state === "starting" ? "working" : t.state)) || STANDS[STANDS.length - 1];

export function BotTasks({ b }: { b: Bot }) {
  const view = useWb((s) => s.botTasks);
  const [searching, setSearching] = useState(false);
  const [query, setQuery] = useState("");
  const [only, setOnly] = useState<string[]>([]);
  const { tasks, loaded, again } = useTasks(b.chat);
  const suggested = useSuggested(b);
  const q = query.trim().toLowerCase();
  const match = (title: string) => !q || title.toLowerCase().includes(q);
  const shown = tasks.filter((t) => match(t.title || t.id) && (!only.length || only.includes(standOf(t).key))).sort((x, y) => y.updated - x.updated);
  const open = shown.filter((t) => !t.complete);
  const resolved = shown.filter((t) => t.complete);
  const ideas = (suggested || []).filter((r) => match(r.name));
  const toggle = (key: string) => setOnly((o) => (o.includes(key) ? o.filter((k) => k !== key) : [...o, key]));
  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center gap-0.5 px-2 pt-2" role="tablist" aria-label="Tasks">
        {VIEWS.map((v) => (
          <button
            key={v.id}
            type="button"
            role="tab"
            aria-selected={view === v.id}
            onClick={() => setBotTasksView(v.id)}
            className={cn("rounded-full px-2.5 py-[3px] text-[12.5px]", view === v.id ? "bg-surface-2 font-medium text-text" : "text-text-3 hover:text-text")}
          >
            {v.label}
          </button>
        ))}
        <span className="ml-auto flex items-center">
          {view === "all" && (
            <Menu>
              <MenuTrigger asChild>
                <Button variant="ghost" size="act" aria-label="Filter" className={cn("p-[5px] [&_svg]:size-[15px]", only.length && "text-text")}>
                  <ListFilter />
                </Button>
              </MenuTrigger>
              <MenuContent align="end">
                {STANDS.map((s) => (
                  <MenuCheck key={s.key} checked={only.includes(s.key)} onSelect={() => toggle(s.key)}>
                    {s.word}
                  </MenuCheck>
                ))}
              </MenuContent>
            </Menu>
          )}
          {view !== "scheduled" && (
            <Button
              variant="ghost"
              size="act"
              aria-label="Search"
              aria-pressed={searching}
              className={cn("p-[5px] [&_svg]:size-[15px]", searching && "text-text")}
              onClick={() => (setSearching(!searching), setQuery(""))}
            >
              <Search />
            </Button>
          )}
        </span>
      </div>
      {searching && view !== "scheduled" && (
        <input
          autoFocus
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => e.key === "Escape" && (setSearching(false), setQuery(""))}
          placeholder="Search"
          aria-label="Search tasks"
          className="mx-3 mt-2 rounded-sm border border-border-strong bg-bg px-2 py-[5px] text-[12.5px] outline-none placeholder:text-text-3 focus:border-text"
        />
      )}
      <div className="scroll-hidden min-h-0 flex-1 overflow-y-auto pb-4" aria-live="polite">
        {view === "all" && (
          <>
            <AddTask b={b} added={again} />
            <Group label="Important" count={open.length}>
              {open.map((t) => (
                <TaskRow key={t.id} t={t} />
              ))}
            </Group>
            {!!ideas.length && (
              <Group label="Suggested" count={ideas.length}>
                {ideas.map((r) => (
                  <SuggestedRow key={routineKey(r)} b={b} r={r} />
                ))}
              </Group>
            )}
            {!!resolved.length && (
              <Group label="Resolved" count={resolved.length} folded>
                {resolved.map((t) => (
                  <TaskRow key={t.id} t={t} />
                ))}
              </Group>
            )}
            {loaded && !tasks.length && <Empty>No tasks yet.</Empty>}
          </>
        )}
        {view === "suggested" && (
          <div className="pt-2">
            <ul className="m-0 list-none p-0 px-1.5">
              {ideas.map((r) => (
                <SuggestedRow key={routineKey(r)} b={b} r={r} />
              ))}
            </ul>
            {suggested && !ideas.length && <Empty>Nothing suggested.</Empty>}
          </div>
        )}
        {view === "scheduled" && <BotRoutines b={b} />}
      </div>
    </div>
  );
}

// A group that folds, its name and count in a pill.
function Group({ label, count, folded, children }: { label: string; count: number; folded?: boolean; children: ReactNode }) {
  const [open, setOpen] = useState(!folded);
  return (
    <section aria-label={label} className="pt-3">
      <button type="button" aria-expanded={open} onClick={() => setOpen(!open)} className="mx-2.5 mb-1 flex items-center gap-1 rounded-full bg-surface-2 py-[2px] pl-1.5 pr-2.5 text-[12px] text-text-2 hover:text-text">
        <ChevronRight className={cn("size-3.5 transition-transform", open && "rotate-90")} />
        <span className="font-medium">{label}</span>
        <span className="text-text-3">{count}</span>
      </button>
      {open && <ul className="m-0 list-none p-0 px-1.5">{children}</ul>}
    </section>
  );
}

const Empty = ({ children }: { children: ReactNode }) => <p className="m-0 px-3 py-3 text-[12.5px] text-text-3">{children}</p>;

// One task: its icon, title and time, then where it stands and its latest line. It opens in a tab beside the list.
function TaskRow({ t }: { t: ThreadInfo }) {
  const s = standOf(t);
  const line = taskLine(t);
  const Icon = s.icon;
  return (
    <li>
      <button type="button" onClick={() => openChatTab(t.id, t.title)} className="flex w-full items-start gap-2.5 rounded-sm px-1.5 py-1.5 text-left hover:bg-surface-2">
        <Icon className={cn("mt-[2px] size-[15px] shrink-0", s.key === "working" ? "text-text-2" : s.tone, s.spin && "animate-[spin_3s_linear_infinite]")} />
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="flex items-baseline gap-2 text-[13px]">
            <span className="truncate">{t.title || t.id}</span>
            <span className="ml-auto shrink-0 text-[11.5px] text-text-3">{short(t.updated)}</span>
          </span>
          <span className="truncate text-[11.5px] text-text-3">
            <span className={cn("font-medium", s.tone)}>{s.word}</span>
            {line && ` · ${line}`}
          </span>
        </span>
      </button>
    </li>
  );
}

// A routine the bot suggested: Start adds it, the cross dismisses it.
function SuggestedRow({ b, r }: { b: Bot; r: Suggested }) {
  const when = useMemo(() => {
    try {
      return suggestedWhen(r);
    } catch {
      return "";
    }
  }, [r]);
  return (
    <li className="group flex items-start gap-2.5 rounded-sm px-1.5 py-1.5 hover:bg-surface-2">
      <Lightbulb className="mt-[2px] size-[15px] shrink-0 text-text-2" />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-[13px]">{r.name}</span>
        {when && <span className="truncate text-[11.5px] text-text-3">{when}</span>}
      </span>
      <Tip label="Dismiss">
        <Button variant="ghost" size="act" aria-label={`Dismiss ${r.name}`} className="invisible p-[3px] group-hover:visible focus-visible:visible" onClick={() => void dismissSuggested(b.id, r)}>
          <X />
        </Button>
      </Tip>
      <Button size="sm" className="py-[2px]" onClick={() => void addSuggested(b.id, r)}>
        Start
      </Button>
    </li>
  );
}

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
  const label = `Add a task and ${b.name} starts on it`;
  return (
    <form onSubmit={(e) => void submit(e)} className="mx-2.5 mt-2.5 flex items-center gap-1.5 rounded-md border border-border-strong bg-bg py-1 pl-2 pr-1 focus-within:border-text">
      <Plus className="size-4 shrink-0 text-text-3" />
      <input
        value={text}
        onChange={(e) => setText(e.target.value)}
        placeholder={label}
        aria-label={label}
        disabled={b.offline}
        className="min-w-0 flex-1 bg-transparent py-[3px] text-[13px] text-text outline-none placeholder:text-text-3"
      />
      <Button type="submit" variant="primary" aria-label="Add task" disabled={!text.trim() || busy || b.offline} className="size-6 rounded-full p-0 [&_svg]:size-3.5">
        <ArrowUp />
      </Button>
    </form>
  );
}

// The bot's tasks, read again every few seconds while the list shows.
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

// The routines the bot suggested in its chat that aren't added or dismissed yet; null until read.
function useSuggested(b: Bot): Suggested[] | null {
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
  if (!list) return null;
  return list.filter((r) => !b.dismissed.includes(routineKey(r)) && !routines.some((s) => s.bot === b.id && s.name.toLowerCase() === r.name.trim().toLowerCase()));
}

const taskLine = (t: ThreadInfo) => {
  const working = t.state === "working" || t.state === "starting";
  return t.waiting ? `Asks to run ${t.waiting.tool}: ${t.waiting.what}` : working && t.plan?.now ? t.plan.now : t.last ? oneLine(t.last) : "";
};

const oneLine = (text: string) => text.replace(/[#*_`>]/g, "").replace(/\s+/g, " ").trim();

// How long ago, short enough for the end of a row: "now", "5m", "3h", then the date.
function short(ts: number): string {
  const s = Date.now() / 1000 - ts;
  if (s < 60) return "now";
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return shortDate(ts);
}
