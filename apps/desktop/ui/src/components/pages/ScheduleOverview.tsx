import {
  CalendarClock,
  CalendarDays,
  ChevronLeft,
  ChevronRight,
  ArrowUpRight,
  CircleCheck,
  History,
  Clock3,
  List,
  Pencil,
  Repeat2,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Tabs } from "radix-ui";
import { BotPicture } from "@/components/bots/BotPicture";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { Caption, Segmented, Tag } from "@/components/ui/misc";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/cn";
import { plural, runTime } from "@/lib/format";
import { agendaGroups, civilDate, civilLabel, dueClock, relativeDue, upcomingDue } from "@/lib/scheduleAgenda";
import type { Bot, Project, SpaceRow, Schedule, UpcomingWeek } from "@/lib/types";
import { showPage, useApp } from "@/store/app";
import {
  openScheduleDialog,
  repeatsLabel,
  sched,
  setPaused,
  statusWord,
  useSched,
  waitingRun,
} from "@/store/schedules";
import { running, ScheduleMore, ScheduleRunActions } from "./ScheduleControls";
import { RunList } from "./ScheduleRuns";

const MAX_WEEKS = 52; // Matches the bounded upcoming_week backend action.
const COLORS = [
  "border-l-violet-400",
  "border-l-sky-400",
  "border-l-emerald-400",
  "border-l-amber-400",
  "border-l-rose-400",
];
function color(id: string) {
  let n = 0;
  for (const c of id) n = (n * 31 + c.charCodeAt(0)) >>> 0;
  return COLORS[n % COLORS.length];
}

interface Owner {
  name: string;
  bot?: Bot;
  kind: "Routine" | "Schedule";
}
function owner(
  s: Schedule,
  bots: Map<string, Bot>,
  projects: Map<string, Project>,
  spaces: Map<string, SpaceRow>,
): Owner {
  const bot = s.bot ? bots.get(s.bot) : undefined;
  return s.bot
    ? { name: bot?.name || "Removed bot", bot, kind: "Routine" }
    : {
        name: s.space
          ? spaces.get(s.space)?.name || "Removed Space"
          : s.project
            ? projects.get(s.project)?.name || "Removed project"
            : "Home folder",
        kind: "Schedule",
      };
}

function OwnerIcon({ o, large = false }: { o: Owner; large?: boolean }) {
  return o.bot ? (
    <BotPicture name={o.name} picture={o.bot.picture} size={large ? "pick" : "sm"} dim={o.bot.paused} />
  ) : (
    <CalendarClock aria-hidden className={cn("shrink-0 text-text-3", large ? "size-7" : "size-4")} />
  );
}

function status(s: Schedule, o: Owner) {
  if (s.ended) return "Ended";
  if (s.paused) return "Paused";
  if (o.bot?.paused) return "Bot paused";
  if (waitingRun(s)) return "Needs you";
  if (s.runs.some((r) => r.status === "running")) return "Running";
  return s.next_run != null ? "Enabled" : "No next run";
}

function NextRuns({
  schedules,
  now,
  timezone,
  pausedBots,
  select,
}: {
  schedules: Schedule[];
  now: number;
  timezone: string;
  pausedBots: ReadonlySet<string>;
  select: (id: string) => void;
}) {
  const upcoming = schedules
    .map((s) => ({ s, due: upcomingDue(s, pausedBots) }))
    .filter((x) => x.due !== null)
    .sort((a, b) => a.due! - b.due! || a.s.name.localeCompare(b.s.name));
  const paused = schedules.filter((s) => !s.ended && (s.paused || (s.bot && pausedBots.has(s.bot)))).length;
  return (
    <section
      aria-label="Next runs"
      className="grid gap-3 rounded-lg border border-border bg-surface px-4 py-3.5 min-[800px]:grid-cols-[minmax(155px,1fr)_minmax(0,2.4fr)]"
    >
      <div className="flex items-center gap-3 min-[800px]:border-r min-[800px]:border-border min-[800px]:pr-3">
        <span className="grid size-10 shrink-0 place-items-center rounded-lg border border-border bg-surface-2 text-accent">
          <CalendarClock className="size-5" />
        </span>
        <div className="min-w-0">
          <h2 className="m-0 text-[15px] font-semibold">Next runs</h2>
          <p className="m-0 mt-1 text-[12px] text-text-3">
            {upcoming.length} upcoming · {paused} paused
          </p>
        </div>
      </div>
      {upcoming.length ? (
        <div className="grid content-center gap-1">
          {upcoming.slice(0, 3).map(({ s, due }) => (
            <button
              key={s.id}
              type="button"
              onClick={() => select(s.id)}
              className="grid grid-cols-[minmax(106px,auto)_minmax(0,1fr)] gap-3 rounded-md px-2 py-1 text-left hover:bg-surface-2"
            >
              <span className="whitespace-nowrap text-[12px] font-medium tabular-nums text-text-2">
                {relativeDue(due!, now)}
              </span>
              <span className="truncate text-[12px] font-medium" title={`${s.name} · ${runTime(due!, timezone)}`}>
                {s.name}
              </span>
            </button>
          ))}
        </div>
      ) : (
        <p className="m-0 self-center text-[13px] text-text-3">No scheduled runs are currently upcoming.</p>
      )}
    </section>
  );
}

function ScheduleRow({
  s,
  o,
  due,
  selected,
  select,
  now,
  timezone,
}: {
  s: Schedule;
  o: Owner;
  due: number | null;
  selected: boolean;
  select: () => void;
  now: number;
  timezone: string;
}) {
  const word = status(s, o);
  const on = !s.paused && !s.ended;
  return (
    <li
      className={cn(
        "flex min-w-0 items-center gap-2 rounded-md border bg-surface px-2.5 py-1.5 transition-colors",
        selected ? "border-accent bg-accent/10" : "border-border hover:border-border-strong",
      )}
    >
      <button
        type="button"
        aria-pressed={selected}
        aria-label={`Select ${s.name}`}
        onClick={select}
        className="grid min-w-0 flex-1 grid-cols-[88px_minmax(0,1fr)] items-center gap-2.5 rounded-sm py-2 text-left min-[1180px]:grid-cols-[100px_minmax(0,1fr)_minmax(130px,230px)]"
      >
        <span className="flex min-w-0 flex-col gap-0.5 text-[12px] tabular-nums">
          <span className="truncate font-semibold">{due !== null ? relativeDue(due, now) : word}</span>
          {due !== null && (
            <span className="truncate text-text-3">
              {civilDate(due, timezone) === civilDate(now, timezone)
                ? dueClock(due, timezone)
                : `${civilLabel(civilDate(due, timezone), { weekday: "short" })} · ${dueClock(due, timezone)}`}
            </span>
          )}
        </span>
        <span className={cn("flex min-w-0 flex-col gap-1 border-l-[3px] pl-3", color(s.id))}>
          <span className="flex items-center gap-1.5 min-w-0">
            <span className="truncate text-[14px] font-semibold" title={s.name}>
              {s.name}
            </span>
            {(word === "Running" || word === "Needs you") && <Tag>{word}</Tag>}
          </span>
          <span className="truncate text-[12px] text-text-2" title={s.description || s.instructions}>
            {s.description || s.instructions}
          </span>
          <span className="flex items-center gap-1 text-[11px] text-text-3 min-[1180px]:hidden">
            <OwnerIcon o={o} />
            <span className="truncate">
              {o.name} · {o.kind} · {repeatsLabel(s)}
            </span>
          </span>
        </span>
        <span className="hidden min-w-0 flex-col gap-1 min-[1180px]:flex">
          <span className="flex min-w-0 items-center gap-1.5">
            <OwnerIcon o={o} />
            <span className="truncate text-[12px] font-medium" title={o.name}>
              {o.name}
            </span>
          </span>
          <span className="truncate text-[11px] text-text-3" title={repeatsLabel(s)}>
            {o.kind} · {repeatsLabel(s)}
          </span>
        </span>
      </button>
      {!s.ended ? (
        <Switch
          on={on}
          label={`${on ? "Pause" : "Resume"} ${s.name}`}
          tip={on ? "Pause this schedule" : "Resume this schedule"}
          onChange={() => void setPaused(s, on)}
        />
      ) : (
        <span className="w-[34px] shrink-0" />
      )}
    </li>
  );
}

// Compact selected routine/schedule inspector. Recurrence and run state are still owned by the scheduler.
function Inspector({
  s,
  o,
  selectedDue,
  now,
  timezone,
}: {
  s: Schedule;
  o: Owner;
  selectedDue?: number;
  now: number;
  timezone: string;
}) {
  const last = s.runs[s.runs.length - 1];
  const active = running(s);
  const pending = waitingRun(s);
  const automatic = s.ended
    ? "Ended"
    : s.paused
      ? "Paused"
      : o.bot?.paused
        ? "Bot paused"
        : s.next_run != null
          ? "Enabled"
          : "No next run";
  const next = !s.ended && !s.paused && !o.bot?.paused ? s.next_run : null;
  const hasInstructions = !!s.instructions.trim();
  const [tab, setTab] = useState(() => (pending ? "runs" : "instructions"));
  const pendingId = pending?.id;
  useEffect(() => {
    if (pendingId) setTab("runs");
  }, [pendingId]);
  const open = () => showPage({ kind: "schedule", id: s.id });
  return (
    <aside
      aria-label="Selected schedule"
      className="flex min-w-0 flex-col gap-3 self-start rounded-lg border border-border bg-surface p-4"
    >
      <div className="flex items-center justify-between gap-2">
        <Caption>Selected {o.kind.toLowerCase()}</Caption>
        <div className="flex items-center gap-0.5">
          <Tip label="Edit">
            <Button size="icon" variant="ghost" aria-label={`Edit ${s.name}`} onClick={() => openScheduleDialog(s)}>
              <Pencil className="size-3.5" />
            </Button>
          </Tip>
          <ScheduleMore s={s} edit={false} />
        </div>
      </div>
      <div className="flex items-center gap-2.5">
        <OwnerIcon o={o} large />
        <div className="min-w-0 flex-1">
          <h2 className="m-0 text-[16px] font-semibold [overflow-wrap:anywhere]">{s.name}</h2>
          <p className="m-0 mt-0.5 text-[12px] text-text-3">
            {o.name} · {o.kind}
          </p>
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <ScheduleRunActions s={s} size="sm" />
        {active && <Tag>{pending ? "Needs you" : active.stop ? "Stopping" : "Running"}</Tag>}
      </div>
      <section
        aria-label="Automatic schedule"
        className="flex min-w-0 flex-col gap-2.5 rounded-md border border-border bg-surface-2 p-3"
      >
        <div className="flex items-center justify-between gap-2">
          <span className="text-[12px] text-text-3">Automatic schedule</span>
          <Tag className={cn(automatic === "Enabled" && "inline-flex items-center gap-1.5 text-text")}>
            {automatic === "Enabled" && <span aria-hidden="true" className="size-1.5 rounded-full bg-emerald-500" />}
            {automatic}
          </Tag>
        </div>
        <div className="grid grid-cols-2 gap-3 border-t border-border pt-2.5">
          <div className="min-w-0">
            <span className="flex items-center gap-1.5 text-[11.5px] text-text-3">
              <Clock3 className="size-3.5" /> Next run
            </span>
            <p className="m-0 mt-1 text-[13px] font-medium [overflow-wrap:anywhere]">
              {next != null
                ? civilDate(next, timezone) === civilDate(now, timezone)
                  ? `Today, ${dueClock(next, timezone)}`
                  : runTime(next, timezone)
                : "None scheduled"}
            </p>
            {next != null && <span className="text-[11.5px] text-text-3">{relativeDue(next, now)}</span>}
          </div>
          <div className="min-w-0">
            <span className="flex items-center gap-1.5 text-[11.5px] text-text-3">
              <Repeat2 className="size-3.5" /> Cadence
            </span>
            <p className="m-0 mt-1 text-[13px] font-medium [overflow-wrap:anywhere]">{repeatsLabel(s)}</p>
          </div>
        </div>
        {selectedDue !== undefined && selectedDue !== next && (
          <div className="flex items-start gap-1.5 border-t border-border pt-2 text-[12px]">
            <CalendarDays className="mt-0.5 size-3.5 shrink-0 text-text-3" />
            <span className="text-text-3">Selected occurrence</span>
            <strong className="min-w-0 flex-1 text-right font-medium [overflow-wrap:anywhere]">
              {runTime(selectedDue, timezone)}
            </strong>
          </div>
        )}
      </section>
      {s.description && s.description.trim() !== s.instructions.trim() && (
        <p className="line-clamp-2 m-0 whitespace-pre-wrap break-words text-[12.5px] leading-relaxed text-text-2">
          {s.description}
        </p>
      )}
      {hasInstructions ? (
        <Tabs.Root value={tab} onValueChange={setTab} className="flex min-w-0 flex-col gap-2.5">
          <Tabs.List
            aria-label="Selected schedule details"
            className="grid grid-cols-2 gap-0.5 rounded-md border border-border bg-surface-2 p-0.5"
          >
            <Tabs.Trigger
              value="instructions"
              className="rounded-sm px-2 py-1.5 text-[12px] font-medium text-text-3 data-[state=active]:bg-surface data-[state=active]:text-text data-[state=active]:shadow-[0_0_0_1px_var(--border)]"
            >
              Instructions
            </Tabs.Trigger>
            <Tabs.Trigger
              value="runs"
              className="rounded-sm px-2 py-1.5 text-[12px] font-medium text-text-3 data-[state=active]:bg-surface data-[state=active]:text-text data-[state=active]:shadow-[0_0_0_1px_var(--border)]"
            >
              Runs {s.runs.length > 0 ? <span className="text-text-3">({s.runs.length})</span> : null}
            </Tabs.Trigger>
          </Tabs.List>
          <Tabs.Content value="instructions" className="flex min-w-0 flex-col gap-3">
            <InstructionPreview text={s.instructions} />
            <div className="flex flex-col gap-1.5 border-t border-border pt-3">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[12px] font-semibold">Last run</span>
                {last && (
                  <span className="text-[11.5px] text-text-3">
                    {civilLabel(civilDate(last.finished || last.started, timezone), { month: "short", day: "numeric" })}
                  </span>
                )}
              </div>
              {last ? (
                <div className="flex min-w-0 items-start gap-2 rounded-md border border-border bg-surface-2 p-2.5">
                  {last.status === "done" ? (
                    <CircleCheck className="mt-0.5 size-4 shrink-0 text-emerald-500" />
                  ) : (
                    <History className="mt-0.5 size-4 shrink-0 text-text-3" />
                  )}
                  <div className="min-w-0 flex-1">
                    <div className="text-[13px] font-medium">{statusWord(last)}</div>
                    <div className="text-[11.5px] text-text-3">{runTime(last.finished || last.started, timezone)}</div>
                    {last.summary && (
                      <p className="line-clamp-2 m-0 mt-1 break-words text-[12px] text-text-2">{last.summary}</p>
                    )}
                  </div>
                </div>
              ) : (
                <span className="text-[12px] text-text-3">No runs yet</span>
              )}
            </div>
          </Tabs.Content>
          <Tabs.Content value="runs" className="min-w-0 max-h-[360px] overflow-auto">
            <RunList s={s} compact />
          </Tabs.Content>
        </Tabs.Root>
      ) : (
        <section aria-label="Runs" className="flex min-w-0 flex-col gap-2.5">
          <Caption>Runs</Caption>
          <div className="max-h-[360px] overflow-auto">
            <RunList s={s} compact />
          </div>
        </section>
      )}
      <div className="flex items-center justify-between gap-2 border-t border-border pt-2.5">
        <Button variant="ghost" size="sm" className="px-0 text-text-2" onClick={open}>
          <ArrowUpRight className="size-3.5" /> Open {o.kind.toLowerCase()}
        </Button>
        <span className="text-[11.5px] text-text-3">Full details</span>
      </div>
    </aside>
  );
}

// Limit the actual visible preview to three lines, including wrapped text. Measure the collapsed
// content so short instructions don't acquire an unnecessary button. Full text is opt-in and scrollable.
function InstructionPreview({ text }: { text: string }) {
  const ref = useRef<HTMLParagraphElement>(null);
  const [expanded, setExpanded] = useState(false);
  const [overflow, setOverflow] = useState(false);
  useEffect(() => {
    const el = ref.current;
    if (!el || expanded) return;
    const check = () => setOverflow(el.scrollHeight > el.clientHeight + 1);
    check();
    const observer = new ResizeObserver(check);
    observer.observe(el);
    return () => observer.disconnect();
  }, [text, expanded]);
  return (
    <div className="flex min-w-0 flex-col gap-1.5">
      <p
        ref={ref}
        className={cn(
          "m-0 whitespace-pre-wrap break-words text-[13px] leading-relaxed text-text-2 [overflow-wrap:anywhere]",
          expanded ? "max-h-64 overflow-auto" : "line-clamp-3",
        )}
      >
        {text}
      </p>
      {(overflow || expanded) && (
        <Button
          variant="link"
          size="sm"
          className="self-start"
          aria-expanded={expanded}
          onClick={() => setExpanded((v) => !v)}
        >
          {expanded ? "Show less" : "Read full instructions"}
        </Button>
      )}
    </div>
  );
}

function WeekCalendar({
  week,
  now,
  offset,
  setOffset,
  error,
  retry,
  schedules,
  owners,
  selected,
  select,
}: {
  week: UpcomingWeek | null;
  now: number;
  offset: number;
  setOffset: (n: number) => void;
  error: string;
  retry: () => void;
  schedules: Map<string, Schedule>;
  owners: Map<string, Owner>;
  selected: string;
  select: (id: string, due: number) => void;
}) {
  const range =
    week && week.days.length
      ? `${civilLabel(week.days[0].date, { month: "short", day: "numeric" })} – ${civilLabel(week.days[week.days.length - 1].date, { month: "short", day: "numeric", year: "numeric" })}`
      : offset
        ? `In ${offset} ${offset === 1 ? "week" : "weeks"}`
        : "This week";
  const available = (s: Schedule | undefined, o: Owner | undefined, due: number) =>
    !!s && !s.paused && !s.ended && !o?.bot?.paused && s.next_run != null && due >= Math.max(now, s.next_run);
  return (
    <section
      aria-label="Upcoming calendar"
      className="min-w-0 overflow-hidden rounded-lg border border-border bg-surface"
    >
      <div className="flex flex-wrap items-center gap-2 border-b border-border px-3 py-3">
        <Button
          size="icon"
          variant="outline"
          disabled={offset === 0}
          aria-label="Previous week"
          onClick={() => setOffset(offset - 1)}
        >
          <ChevronLeft />
        </Button>
        <Button
          size="icon"
          variant="outline"
          disabled={offset >= MAX_WEEKS}
          aria-label="Next week"
          onClick={() => setOffset(offset + 1)}
        >
          <ChevronRight />
        </Button>
        <Button variant="ghost" size="sm" disabled={offset === 0} onClick={() => setOffset(0)}>
          Today
        </Button>
        <h2 className="m-0 min-w-0 flex-1 text-[14px] font-semibold">{range}</h2>
        <span className="text-[11.5px] text-text-3">Calendar week{week ? ` · ${week.timezone}` : ""}</span>
      </div>
      {error ? (
        <div className="p-5 text-[13px] text-text-2">
          <p role="alert" className="m-0 mb-3">
            Couldn't load upcoming runs: {error}
          </p>
          <Button onClick={retry}>Retry</Button>
        </div>
      ) : !week ? (
        <p role="status" className="m-0 p-5 text-text-3">
          Loading upcoming runs…
        </p>
      ) : (
        <div className="max-h-[620px] min-h-[430px] overflow-auto">
          <div className="grid min-w-[700px] grid-cols-7 divide-x divide-border">
            {week.days.map((day) => {
              const entries = day.occurrences.filter((r) =>
                available(schedules.get(r.schedule), owners.get(r.schedule), r.due),
              );
              const today = day.date === week.today;
              return (
                <div key={day.date} className="min-w-0 pb-3">
                  <header
                    className={cn(
                      "sticky top-0 z-10 flex flex-col items-center gap-0.5 border-b border-border bg-surface-2 py-2.5",
                      today && "text-accent",
                    )}
                  >
                    <span className="text-[11px] font-medium uppercase">
                      {civilLabel(day.date, { weekday: "short" })}
                    </span>
                    <span
                      className={cn(
                        "grid size-7 place-items-center rounded-full text-[14px] font-semibold",
                        today && "bg-accent text-accent-text",
                      )}
                    >
                      {civilLabel(day.date, { day: "numeric" })}
                    </span>
                  </header>
                  <div className="flex flex-col gap-1.5 px-1.5 pt-2">
                    {!entries.length && <span className="px-1 py-2 text-center text-[11px] text-text-3">No runs</span>}
                    {entries.map(({ schedule, due }) => {
                      const s = schedules.get(schedule)!;
                      const o = owners.get(schedule)!;
                      return (
                        <button
                          type="button"
                          key={`${schedule}:${due}`}
                          aria-label={`Edit ${s.name} at ${runTime(due, week.timezone)}`}
                          onClick={() => select(s.id, due)}
                          title={`${s.name} · ${o.name} · ${repeatsLabel(s)} · ${runTime(due, week.timezone)}`}
                          className={cn(
                            "flex min-w-0 flex-col gap-1 rounded-md border border-l-[3px] bg-surface-2 px-2 py-2 text-left hover:bg-accent/10",
                            selected === s.id ? "border-accent" : "border-border",
                            color(s.id),
                          )}
                        >
                          <span className="flex items-center gap-1">
                            <OwnerIcon o={o} />
                            <span className="text-[11px] font-semibold tabular-nums">
                              {dueClock(due, week.timezone)}
                            </span>
                          </span>
                          <span className="line-clamp-2 text-[12px] font-semibold leading-tight">{s.name}</span>
                          <span className="line-clamp-2 text-[10.5px] leading-tight text-text-3">
                            {repeatsLabel(s)}
                          </span>
                        </button>
                      );
                    })}
                    {day.truncated && (
                      <span className="px-1 py-1 text-center text-[11px] text-text-3">More runs not shown</span>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      )}
      <p className="m-0 border-t border-border px-3 py-2 text-[11.5px] text-text-3">
        Scheduled due times only. Actual execution depends on the scheduler and whether the previous run is still
        running.
      </p>
    </section>
  );
}

export function ScheduleOverview({ schedules }: { schedules: Schedule[] }) {
  const bots = useApp((s) => s.bots);
  const projects = useApp((s) => s.projects);
  const spaces = useApp((s) => s.spaces);
  const timezone = useSched((s) => s.timezone) || undefined;
  const clockOffset = useSched((s) => s.clockOffset);
  const [tick, setTick] = useState(() => Date.now() / 1000);
  useEffect(() => {
    const timer = setInterval(() => setTick(Date.now() / 1000), 30_000);
    return () => clearInterval(timer);
  }, []);
  const now = tick + clockOffset;
  const today = civilDate(now, timezone);
  const pausedBots = useMemo(() => new Set(bots.filter((b) => b.paused).map((b) => b.id)), [bots]);
  const byId = useMemo(() => new Map(schedules.map((s) => [s.id, s])), [schedules]);
  const owners = useMemo(() => {
    const byBot = new Map(bots.map((b) => [b.id, b]));
    const byProject = new Map(projects.map((p) => [p.id, p]));
    const bySpace = new Map(spaces.map((p) => [p.id, p]));
    return new Map(schedules.map((s) => [s.id, owner(s, byBot, byProject, bySpace)]));
  }, [schedules, bots, projects, spaces]);
  const groups = agendaGroups(schedules, now, timezone || "", pausedBots);
  const [view, setView] = useState<"agenda" | "calendar">("agenda");
  const [choice, setChoice] = useState<{ id: string; due?: number } | null>(null);
  const s = (choice && byId.get(choice.id)) || groups[0]?.schedules[0] || schedules[0];
  const [offset, setOffset] = useState(0);
  const [week, setWeek] = useState<UpcomingWeek | null>(null);
  const [error, setError] = useState("");
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    if (view !== "calendar") return;
    let current = true;
    setWeek(null);
    setError("");
    void sched<UpcomingWeek>("upcoming_week", { offset })
      .then((result) => {
        if (current) setWeek(result);
      })
      .catch((e) => {
        if (current) setError(String(e).replace(/^Error: /, ""));
      });
    return () => {
      current = false;
    };
  }, [view, offset, schedules, pausedBots, timezone, today, retry]);
  const select = (id: string) => setChoice({ id });
  const selectOccurrence = (id: string, due: number) => {
    setChoice({ id, due });
    const schedule = byId.get(id);
    if (schedule) openScheduleDialog(schedule);
  };
  if (!s) return null;
  return (
    <div className="flex min-w-0 flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <Segmented
          label="Schedule view"
          value={view}
          onChange={setView}
          options={[
            {
              value: "agenda",
              label: (
                <span className="flex items-center gap-1.5">
                  <List className="size-4" /> Agenda
                </span>
              ),
            },
            {
              value: "calendar",
              label: (
                <span className="flex items-center gap-1.5">
                  <CalendarDays className="size-4" /> Calendar
                </span>
              ),
            },
          ]}
        />
        <span className="text-[12px] text-text-3">
          {timezone ? `Times in ${timezone}` : "Times on this computer’s clock"}
        </span>
      </div>
      {view === "agenda" && (
        <NextRuns schedules={schedules} now={now} timezone={timezone || ""} pausedBots={pausedBots} select={select} />
      )}
      <div className="grid min-w-0 items-start gap-4 min-[1050px]:grid-cols-[minmax(0,1fr)_320px]">
        {view === "agenda" ? (
          <section className="flex min-w-0 flex-col gap-4" aria-label="Upcoming agenda">
            {groups.map((g) => (
              <section key={g.key} className="flex min-w-0 flex-col gap-2" aria-label={g.label}>
                <div className="flex items-center justify-between px-1">
                  <h2 className="m-0 text-[15px] font-semibold">{g.label}</h2>
                  <span className="text-[11.5px] text-text-3">
                    {plural(g.schedules.length, "schedule", "schedules")}
                  </span>
                </div>
                <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
                  {g.schedules.map((row) => (
                    <ScheduleRow
                      key={row.id}
                      s={row}
                      o={owners.get(row.id)!}
                      due={upcomingDue(row, pausedBots)}
                      now={now}
                      timezone={timezone || ""}
                      selected={row.id === s.id}
                      select={() => select(row.id)}
                    />
                  ))}
                </ul>
              </section>
            ))}
          </section>
        ) : (
          <div className="flex min-w-0 flex-col gap-3">
            <WeekCalendar
              week={week}
              now={now}
              offset={offset}
              setOffset={setOffset}
              error={error}
              retry={() => setRetry((n) => n + 1)}
              schedules={byId}
              owners={owners}
              selected={s.id}
              select={selectOccurrence}
            />
            {groups
              .filter((g) => g.key === "inactive")
              .map((g) => (
                <section key={g.key} aria-label="Not upcoming" className="flex flex-col gap-2">
                  <h2 className="m-0 text-[15px] font-semibold">Not upcoming</h2>
                  <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
                    {g.schedules.map((row) => (
                      <ScheduleRow
                        key={row.id}
                        s={row}
                        o={owners.get(row.id)!}
                        due={null}
                        now={now}
                        timezone={timezone || ""}
                        selected={row.id === s.id}
                        select={() => select(row.id)}
                      />
                    ))}
                  </ul>
                </section>
              ))}
          </div>
        )}
        <Inspector
          key={s.id}
          s={s}
          o={owners.get(s.id)!}
          selectedDue={
            view === "calendar" &&
            choice?.id === s.id &&
            week?.days.some((day) =>
              day.occurrences.some((r) => r.schedule === s.id && r.due === choice.due && r.due >= now),
            )
              ? choice.due
              : undefined
          }
          now={now}
          timezone={timezone || ""}
        />
      </div>
    </div>
  );
}
