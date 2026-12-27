// A bot's tasks, in the side panel of its chat, under the bot's picture and name. A task is a thread of the bot's chat:
// one its chat started, a routine run, work another bot asked for, or one the person added from the ⋯ menu.
// - All: the tasks still open, the routines the bot suggested, and the tasks marked complete, each in a group that folds
//   and shows its first few rows, then what the bot made. A board lays the same tasks out by status instead.
// - Suggested: the routines the bot suggested in its chat that the person hasn't added or dismissed, and a button that
//   asks the bot in its chat for a few more.
// - Scheduled: the bot's routines.

import {
  ArrowUp,
  ChevronDown,
  Circle,
  CircleCheck,
  CircleDashed,
  CircleDot,
  CircleDotDashed,
  CircleX,
  Ellipsis,
  Kanban,
  Lightbulb,
  List,
  ListFilter,
  Pencil,
  Plus,
  Search,
  Settings,
  Sparkles,
  X,
} from "lucide-react";
import { Popover } from "radix-ui";
import { useCallback, useEffect, useMemo, useState, type FormEvent, type ReactNode } from "react";
import { BotPicture } from "@/components/bots/BotPicture";
import { BotRoutines, useArtifacts } from "@/components/bots/BotViews";
import { PicturePicker } from "@/components/bots/PicturePicker";
import { ArtifactThumbs, useFreshArtifacts, useTaskArtifacts } from "@/components/bots/TaskArtifacts";
import { ArtifactRow } from "@/components/side/Artifacts";
import { Button } from "@/components/ui/button";
import { Menu, MenuCheck, MenuContent, MenuItem, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { tasksByStand, taskStand, visibleTasks, type TaskStand } from "@/lib/botTasks";
import { cn } from "@/lib/cn";
import { agoWords } from "@/lib/format";
import { usePersisted, type Kept } from "@/lib/persisted";
import type { Artifact, Bot, BotPictureValue, ProjectArtifact, SessionThreads, ThreadInfo } from "@/lib/types";
import { call, openBot, refreshProjects, sendText, showPage, useApp, type BotView } from "@/store/app";
import { invoke } from "@/lib/transport";
import { useArt } from "@/store/artifacts";
import {
  addSuggested,
  dismissSuggested,
  refreshSchedules,
  routineKey,
  suggestedWhen,
  useSched,
  type Suggested,
} from "@/store/schedules";
import { toast } from "@/store/toast";
import { openChatTab, setBotTasksView, showBotView, useWb } from "@/store/workbench";
import { activityLine } from "@/lib/activity";

const VIEWS: { id: BotView; label: string }[] = [
  { id: "all", label: "All" },
  { id: "suggested", label: "Suggested" },
  { id: "scheduled", label: "Scheduled" },
];

// Where a task stands: the word under its title, its icon and whether it's the one thing in color.
// The ones waiting on the person are in the theme's one color; the rest stay grey.
type Stand = { key: TaskStand; word: string; icon: typeof Circle; tone: string; ring: string; spin?: boolean };
const STANDS: Stand[] = [
  { key: "working", word: "Working", icon: CircleDashed, tone: "text-text", ring: "text-text-2", spin: true },
  { key: "waiting", word: "Waiting on you", icon: CircleDot, tone: "text-unseen", ring: "text-unseen" },
  { key: "done", word: "Ready for review", icon: Circle, tone: "text-unseen", ring: "text-unseen" },
  { key: "failed", word: "Failed", icon: CircleX, tone: "text-text", ring: "text-text" },
  { key: "stopped", word: "Stopped", icon: CircleDotDashed, tone: "text-text-2", ring: "text-text-3" },
  { key: "complete", word: "Complete", icon: CircleCheck, tone: "text-text-2", ring: "text-text-3" },
];
const standOf = (t: ThreadInfo): Stand => STANDS.find((s) => s.key === taskStand(t)) || STANDS[STANDS.length - 1];

// Each bot remembers its preferred task layout in this window.
const BOARD_BOTS: Kept<string[]> = {
  key: "leeway-bot-task-boards",
  fallback: [],
  read: (raw) => (Array.isArray(raw) ? raw.filter((id): id is string => typeof id === "string") : undefined),
};

export function BotTasks({ b }: { b: Bot }) {
  const view = useWb((s) => s.botTasks);
  const [searching, setSearching] = useState(false);
  const [adding, setAdding] = useState(false);
  const [query, setQuery] = useState("");
  const [only, setOnly] = useState<TaskStand[]>([]);
  const [boardBots, setBoardBots] = usePersisted(BOARD_BOTS);
  const board = boardBots.includes(b.id);
  const toggleBoard = () => {
    if (view === "all" || !board) setBoardBots((ids) => (board ? ids.filter((id) => id !== b.id) : [...ids, b.id]));
    setBotTasksView("all");
  };
  const { tasks, loaded, again } = useTasks(b.chat);
  const suggested = useSuggested(b);
  const made = useArtifacts();
  const byTask = useTaskArtifacts();
  useFreshArtifacts(tasks.reduce((n, t) => Math.max(n, t.updated), 0));
  const q = query.trim().toLowerCase();
  const match = (title: string) => !q || title.toLowerCase().includes(q);
  const shown = visibleTasks(tasks, query, only);
  const open = shown.filter((t) => !t.complete);
  const resolved = shown.filter((t) => t.complete);
  const ideas = (suggested || []).filter((r) => match(r.name));
  const needYou = open.filter((t) => t.state === "waiting" || t.state === "done").length;
  const toggle = (key: TaskStand) => setOnly((o) => (o.includes(key) ? o.filter((k) => k !== key) : [...o, key]));
  return (
    <div className="scroll-hidden flex h-full flex-col overflow-y-auto pb-4" aria-live="polite">
      <Head
        b={b}
        searching={searching}
        board={view === "all" && board}
        toggleBoard={toggleBoard}
        search={() => (setSearching(!searching), setQuery(""))}
        add={() => (setAdding(true), setBotTasksView("all"))}
      />
      <div className="flex items-center gap-1 px-3 pt-3" role="tablist" aria-label="Tasks">
        {VIEWS.map((v) => (
          <button
            key={v.id}
            type="button"
            role="tab"
            aria-selected={view === v.id}
            onClick={() => setBotTasksView(v.id)}
            className={cn(
              "rounded-md px-3 py-1 text-[13px]",
              view === v.id ? "bg-surface-2 font-medium text-text" : "text-text-2 hover:text-text",
            )}
          >
            {v.label}
          </button>
        ))}
        {view === "all" && (
          <Menu>
            <MenuTrigger asChild>
              <Button
                variant="ghost"
                size="act"
                aria-label="Filter"
                className={cn("ml-auto p-[5px] [&_svg]:size-[15px]", only.length && "text-text")}
              >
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
      </div>
      {searching && view !== "scheduled" && (
        <input
          autoFocus
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => e.key === "Escape" && (setSearching(false), setQuery(""))}
          placeholder="Search"
          aria-label="Search tasks"
          className="control-field mx-3 mt-2 px-3 py-2 text-[12.5px] outline-none placeholder:text-text-3 focus:border-text"
        />
      )}
      {view === "all" && (
        <>
          {adding && <AddTask b={b} added={again} done={() => setAdding(false)} />}
          {board && <TaskBoard tasks={shown} only={only} byTask={byTask} />}
          {!board && !!open.length && (
            <Group label="Important" count={open.length} note={needYou ? `${needYou} need you` : ""}>
              {open.map((t) => (
                <TaskRow key={t.id} t={t} arts={byTask.get(t.id)} />
              ))}
            </Group>
          )}
          {!!ideas.length && (
            <Group label="Suggested" count={ideas.length}>
              {ideas.map((r) => (
                <SuggestedRow key={routineKey(r)} b={b} r={r} />
              ))}
            </Group>
          )}
          {!board && !!resolved.length && (
            <Group label="Resolved" count={resolved.length} folded>
              {resolved.map((t) => (
                <TaskRow key={t.id} t={t} arts={byTask.get(t.id)} />
              ))}
            </Group>
          )}
          {loaded && !tasks.length && <Empty>No tasks yet.</Empty>}
          {loaded && !!tasks.length && !shown.length && board && <Empty>No tasks match these filters.</Empty>}
          {!q && !!made.length && <MadeHere arts={made} />}
        </>
      )}
      {view === "suggested" && (
        <div className="pt-2">
          {!!ideas.length && (
            <ul className="m-0 list-none p-0 px-1.5">
              {ideas.map((r) => (
                <SuggestedRow key={routineKey(r)} b={b} r={r} />
              ))}
            </ul>
          )}
          {suggested && !ideas.length && (
            <p className="m-0 px-3 pt-8 text-center text-[12.5px] text-text-3">Nothing suggested.</p>
          )}
          <AskForIdeas b={b} />
        </div>
      )}
      {view === "scheduled" && (
        <div className="min-h-0 flex-1">
          <BotRoutines b={b} />
        </div>
      )}
    </div>
  );
}

// The bot itself on top of its tasks: its picture, with a pencil to change it, and its name; search, task layout
// and a menu at the top right.
function Head({
  b,
  searching,
  search,
  board,
  toggleBoard,
  add,
}: {
  b: Bot;
  searching: boolean;
  search: () => void;
  board: boolean;
  toggleBoard: () => void;
  add: () => void;
}) {
  return (
    <div className="relative flex flex-col items-center px-3 pt-4">
      <span className="absolute right-2 top-2 flex items-center">
        <Tip label="Search">
          <Button
            variant="ghost"
            size="act"
            aria-label="Search"
            aria-pressed={searching}
            className={cn("p-[5px] [&_svg]:size-4", searching && "text-text")}
            onClick={search}
          >
            <Search />
          </Button>
        </Tip>
        <Tip label={board ? "List view" : "Board view"}>
          <Button
            variant="ghost"
            size="act"
            aria-label="Board view"
            aria-pressed={board}
            className={cn("p-[5px] [&_svg]:size-4", board && "text-text")}
            onClick={toggleBoard}
          >
            {board ? <List /> : <Kanban />}
          </Button>
        </Tip>
        <Menu>
          <MenuTrigger asChild>
            <Button variant="ghost" size="act" aria-label={`More for ${b.name}`} className="p-[5px] [&_svg]:size-4">
              <Ellipsis />
            </Button>
          </MenuTrigger>
          <MenuContent align="end">
            <MenuItem onSelect={add} disabled={b.offline}>
              <Plus />
              New task
            </MenuItem>
            <MenuItem onSelect={() => showPage({ kind: "bot", id: b.id, tab: "Settings" })}>
              <Settings />
              Bot settings
            </MenuItem>
          </MenuContent>
        </Menu>
      </span>
      <PictureEdit b={b} />
      <h2 className="m-0 mt-2 max-w-full truncate text-[22px] font-semibold tracking-[-.01em] text-text">{b.name}</h2>
    </div>
  );
}

// The bot's picture, large, with a pencil that opens the picture choices; a pick saves at once.
function PictureEdit({ b }: { b: Bot }) {
  const [own, setOwn] = useState<BotPictureValue | null>(b.picture.kind === "image" ? b.picture : null);
  useEffect(() => {
    if (b.picture.kind === "image") setOwn(b.picture);
  }, [b.picture]);
  const save = async (picture: BotPictureValue) => {
    try {
      await call("update_bot", { id: b.id, picture });
    } catch (err) {
      toast(`Couldn't change the picture: ${String(err)}`, 7000);
    } finally {
      await refreshProjects();
    }
  };
  return (
    <Popover.Root>
      <span className="relative">
        <BotPicture name={b.name} picture={b.picture} size="lg" dim={b.paused} />
        <Popover.Trigger asChild>
          <button
            type="button"
            aria-label="Change picture"
            className="absolute -bottom-0.5 -right-0.5 grid size-7 place-items-center rounded-full border border-border-strong bg-bg text-text-2 shadow-pop hover:text-text [&_svg]:size-3.5"
          >
            <Pencil />
          </button>
        </Popover.Trigger>
      </span>
      <Popover.Portal>
        <Popover.Content
          align="center"
          sideOffset={6}
          collisionPadding={8}
          className="float z-40 max-w-[300px] rounded-md border border-border-strong bg-bg p-2 shadow-pop"
        >
          <PicturePicker name={b.name} value={b.picture} own={own} onChange={(p) => void save(p)} />
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}

// The few rows a group shows before "Show more".
const FIRST = 4;

// A group that folds: its name, a dot and its count, a chevron, and a note after (how many need the person).
function Group({
  label,
  count,
  note,
  folded,
  children,
}: {
  label: string;
  count: number;
  note?: string;
  folded?: boolean;
  children: ReactNode[];
}) {
  const [open, setOpen] = useState(!folded);
  const [all, setAll] = useState(false);
  const rows = all ? children : children.slice(0, FIRST);
  const more = children.length - rows.length;
  return (
    <section aria-label={label} className="pt-4">
      <div className="mx-3 mb-1 flex items-center gap-2.5 text-[13.5px]">
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
          className="flex items-center gap-1 text-text hover:text-text"
        >
          <span className="font-medium">{label}</span>
          <span className="text-text-3">· {count}</span>
          <ChevronDown className={cn("size-3.5 text-text-3 transition-transform", !open && "-rotate-90")} />
        </button>
        {note && <span className="text-text-3">{note}</span>}
      </div>
      {open && (
        <ul className="m-0 list-none p-0 px-1.5">
          {rows}
          {more > 0 && (
            <li>
              <button
                type="button"
                onClick={() => setAll(true)}
                className="ml-7 rounded-sm px-1.5 py-1.5 text-[12.5px] text-text-2 hover:text-text"
              >
                Show {more} more
              </button>
            </li>
          )}
        </ul>
      )}
    </section>
  );
}

// What the bot made: its latest artifacts, and See all for the rest in their own tab.
function MadeHere({ arts }: { arts: ReturnType<typeof useArtifacts> }) {
  const session = useArt((s) => s.session);
  return (
    <section aria-label="Made here" className="pt-5">
      <div className="mx-3 mb-1 flex items-center text-[13.5px]">
        <span className="font-medium">Made here</span>
        <button
          type="button"
          onClick={() => showBotView("bot-artifacts")}
          className="ml-auto text-[12.5px] text-text-3 hover:text-text"
        >
          See all
        </button>
      </div>
      <ul className="m-0 list-none p-0 px-1.5">
        {arts.slice(0, 3).map((a) => {
          const other = "chat" in a ? (a as ProjectArtifact) : null;
          return (
            <ArtifactRow
              key={`${a.made_by.session}:${a.id}`}
              a={a}
              session={other ? a.made_by.session : session || ""}
              gone={!!other?.gone}
              chat={other?.chat}
            />
          );
        })}
      </ul>
    </section>
  );
}

const Empty = ({ children }: { children: ReactNode }) => (
  <p className="m-0 px-3 py-3 text-[12.5px] text-text-3">{children}</p>
);

// A view of the same tasks, ordered newest first within each real status. Columns scroll sideways in a narrow panel.
// Cards open the same task as a list row; nothing on the board changes a task's status.
function TaskBoard({
  tasks,
  only,
  byTask,
}: {
  tasks: ThreadInfo[];
  only: TaskStand[];
  byTask: Map<string, Artifact[]>;
}) {
  const grouped = tasksByStand(tasks);
  return (
    <section
      aria-label="Task board"
      className="flex min-w-0 max-w-full shrink-0 items-stretch gap-3 overflow-x-auto px-3 pb-2 pt-4 [scrollbar-width:thin]"
    >
      {STANDS.filter((s) => !only.length || only.includes(s.key)).map((s) => {
        const rows = grouped.get(s.key) || [];
        const Icon = s.icon;
        return (
          <section
            key={s.key}
            aria-label={s.word}
            className="flex max-h-[60vh] w-[232px] shrink-0 flex-col rounded-md border border-border bg-surface p-2"
          >
            <h3 className="mb-2 mt-0 flex shrink-0 items-center gap-2 text-[13px] font-semibold text-text">
              <Icon className={cn("size-3.5 shrink-0", s.ring)} />
              <span className="min-w-0 flex-1">{s.word}</span>
              <span className="text-text-3">{rows.length}</span>
            </h3>
            <ul className="m-0 flex min-h-0 list-none flex-col gap-2 overflow-y-auto p-0 [scrollbar-width:thin]">
              {rows.map((t) => (
                <TaskRow key={t.id} t={t} arts={byTask.get(t.id)} card />
              ))}
            </ul>
            {!rows.length && <p className="m-0 py-3 text-center text-[12px] text-text-3">No tasks</p>}
          </section>
        );
      })}
    </section>
  );
}

// One task: its ring and title, then where it stands, how long ago it last moved and its latest line, and the first
// few things it made. It opens in a tab beside the list; a picture opens beside the task's conversation.
function TaskRow({ t, arts, card = false }: { t: ThreadInfo; arts?: Artifact[]; card?: boolean }) {
  const s = standOf(t);
  const line = taskLine(t);
  const Icon = s.icon;
  return (
    <li className={cn("rounded-sm hover:bg-surface-2", card && "shrink-0 border border-border bg-bg")}>
      <button
        type="button"
        onClick={() => openChatTab(t.id, t.title)}
        className={cn(
          "flex w-full items-start gap-2 rounded-sm text-left focus-visible:outline-offset-[-2px]",
          card ? "px-3" : "px-2",
          arts?.length ? "pb-1 pt-2" : "py-2",
        )}
      >
        <Icon
          strokeWidth={2.25}
          className={cn("mt-[1px] size-[18px] shrink-0", s.ring, s.spin && "animate-[spin_3s_linear_infinite]")}
        />
        <span className="flex min-w-0 flex-1 flex-col gap-1">
          <span
            className={cn(
              "text-[13px] font-medium text-text",
              card ? "line-clamp-3 [overflow-wrap:anywhere]" : "truncate",
            )}
          >
            {t.title || t.id}
          </span>
          <span className={cn("text-[12px] text-text-3", !card && "truncate")}>
            <span className={s.tone}>{s.word}</span>
            {` · ${agoWords(t.updated)}`}
            {!card && line && ` · ${line}`}
          </span>
          {card && line && (
            <span className="line-clamp-3 text-[12px] text-text-3 [overflow-wrap:anywhere]" title={line}>
              {line}
            </span>
          )}
          {card && t.waiting?.reason && (
            <span title={t.waiting.reason} className="line-clamp-3 text-[12px] text-text-3 [overflow-wrap:anywhere]">
              {t.waiting.reason}
            </span>
          )}
        </span>
      </button>
      {!!arts?.length && (
        <div className="pb-2 pl-8 pr-2">
          <ArtifactThumbs arts={arts} size="sm" max={4} />
        </div>
      )}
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
        {when && <span className="text-[11.5px] text-text-3">{when}</span>}
      </span>
      <Tip label="Dismiss">
        <Button
          variant="ghost"
          size="act"
          aria-label={`Dismiss ${r.name}`}
          className="hidden p-[3px] focus-visible:inline-flex group-hover:inline-flex"
          onClick={() => void dismissSuggested(b.id, r)}
        >
          <X />
        </Button>
      </Tip>
      <Button size="sm" className="py-[2px]" onClick={() => void addSuggested(b.id, r)}>
        Start
      </Button>
    </li>
  );
}

// The message the Suggested tab's button sends in the bot's chat, as the person's own.
const ASK_FOR_IDEAS =
  "Look at what we’ve been working on here, and suggest a few tasks you could take on next. Add them to suggested";

// Asks the bot, in its chat, for a few tasks it could take on next; what it suggests shows in this list.
function AskForIdeas({ b }: { b: Bot }) {
  const [busy, setBusy] = useState(false);
  const ask = async () => {
    if (busy) return;
    setBusy(true);
    try {
      if (useApp.getState().sessionId !== b.chat || !useApp.getState().worker) await openBot(b.id);
      await sendText(ASK_FOR_IDEAS);
    } catch (err) {
      toast(`Couldn't ask ${b.name}: ${String(err)}`, 7000);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="flex justify-center px-3 py-4">
      <Button size="sm" onClick={() => void ask()} disabled={busy || b.offline}>
        <Sparkles className="size-3.5" />
        Suggest tasks
      </Button>
    </div>
  );
}

// A box to add a task, from the ⋯ menu: it starts at once, as a task of the bot's chat. Escape closes it.
function AddTask({ b, added, done }: { b: Bot; added: () => void; done: () => void }) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const task = text.trim();
    if (!task || busy) return;
    setBusy(true);
    try {
      // The bot's chat as it is now: a new one when the one listed was deleted.
      const chat = await call<string>("bot_chat", { id: b.id });
      if (chat !== b.chat) void refreshProjects();
      await call("add_task", { chat, text: task });
      setText("");
      added();
      done();
    } catch (err) {
      toast(`Couldn't add the task: ${String(err)}`, 7000);
    } finally {
      setBusy(false);
    }
  };
  const label = `Add a task and ${b.name} starts on it`;
  return (
    <form
      onSubmit={(e) => void submit(e)}
      className="mx-2.5 mt-3 flex items-center gap-1.5 rounded-md border border-border-strong bg-bg py-1 pl-2 pr-1 focus-within:border-text"
    >
      <Plus className="size-4 shrink-0 text-text-3" />
      <input
        autoFocus
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => e.key === "Escape" && done()}
        placeholder={label}
        aria-label={label}
        disabled={b.offline}
        className="min-w-0 flex-1 bg-transparent py-[3px] text-[13px] text-text outline-none placeholder:text-text-3"
      />
      <Button
        type="submit"
        variant="primary"
        aria-label="Add task"
        disabled={!text.trim() || busy || b.offline}
        className="size-6 rounded-full p-0 [&_svg]:size-3.5"
      >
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
    // Read every few seconds: a chat that is gone (deleted) is no news to toast each time.
    const read = () =>
      invoke<SessionThreads>("session_threads", { id: chat })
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
    invoke<Suggested[]>("chat_suggestions", { chat: b.chat })
      .then((r) => live && setList(r))
      .catch(() => live && setList([]));
    return () => {
      live = false;
    };
  }, [b.chat]);
  if (!list) return null;
  return list.filter(
    (r) =>
      !b.dismissed.includes(routineKey(r)) &&
      !routines.some((s) => s.bot === b.id && s.name.toLowerCase() === r.name.trim().toLowerCase()),
  );
}

const taskLine = (t: ThreadInfo) => {
  const working = t.state === "working" || t.state === "starting";
  return t.waiting
    ? `Asks to run ${t.waiting.tool}: ${t.waiting.what}`
    : working
      ? activityLine(t.doing)
      : t.last
        ? oneLine(t.last)
        : "";
};

const oneLine = (text: string) =>
  text
    .replace(/[#*_`>]/g, "")
    .replace(/\s+/g, " ")
    .trim();
