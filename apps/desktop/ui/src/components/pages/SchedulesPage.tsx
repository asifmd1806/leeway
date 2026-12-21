import {
  CalendarClock,
  Ellipsis,
  LoaderCircle,
  Pause,
  Pencil,
  Play,
  Plus,
  Sparkles,
  Square,
  Trash2,
} from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Caption, Tag } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { ago, plural, runTime } from "@/lib/format";
import type { Schedule, ScheduleRun } from "@/lib/types";
import { resume, showPage, useApp } from "@/store/app";
import { openBotTasks } from "@/store/workbench";
import {
  answerRun,
  describeWhen,
  nextLabel,
  openScheduleDialog,
  recommendSchedule,
  refreshSchedules,
  removeSchedule,
  repeatsLabel,
  runNow,
  setPaused,
  stateWord,
  statusWord,
  stopRun,
  useSched,
  waitingRun,
} from "@/store/schedules";
import { BackButton, PageHead, PageWrap } from "./common";

// Scheduled sessions: every schedule, with when it runs next and how its last run went; and one schedule's page, with
// its runs (each a session) and its settings.

const lastRun = (s: Schedule) => s.runs[s.runs.length - 1];
const running = (s: Schedule) => s.runs.find((r) => r.status === "running");

// Where schedules run now, in words, when nothing runs them after a restart.
function RunnerNote() {
  const runners = useSched((s) => s.runners);
  const always = runners.some((r) => r.kind === "daemon");
  if (always)
    return (
      <p className="m-0 text-[12.5px] text-text-3">
        Schedules run all the time on this computer, also while the app is closed.
      </p>
    );
  return (
    <p className="m-0 text-[12.5px] text-text-3">
      Schedules run while Leeway is open and after you quit it, until the computer restarts. Times it misses are
      skipped. Run <code>leeway scheduler install</code> once in a terminal to run them after a restart too.
    </p>
  );
}

export function SchedulesPage() {
  const list = useSched((s) => s.list);
  const loaded = useSched((s) => s.loaded);
  useEffect(() => void refreshSchedules(), []);
  const bots = useApp((s) => s.bots);
  const paused = list.filter((s) => s.paused && !s.ended).length;
  const plain = list.filter((s) => !s.bot);
  // Routines, under their bot, in the order the bots are listed.
  const routines = bots.map((b) => ({ bot: b, list: list.filter((s) => s.bot === b.id) })).filter((g) => g.list.length);
  return (
    <PageWrap>
      <PageHead
        title="Scheduled"
        sub={
          <p className="m-0 text-[12.5px] text-text-3">{`${plural(list.length, "schedule", "schedules")}${paused ? `, ${paused} paused` : ""}`}</p>
        }
      >
        <RecommendButton />
        <Button variant="primary" onClick={() => openScheduleDialog(null)}>
          <Plus />
          New schedule
        </Button>
      </PageHead>
      <RunnerNote />
      {list.length ? (
        <>
          {plain.length > 0 && <ScheduleList list={plain} />}
          {routines.map((g) => (
            <section key={g.bot.id} aria-label={`${g.bot.name}'s routines`} className="flex flex-col gap-2">
              <button
                type="button"
                className="self-start text-left"
                onClick={() => void openBotTasks(g.bot.id, "scheduled")}
              >
                <Caption>{g.bot.name}</Caption>
              </button>
              <ScheduleList list={g.list} />
            </section>
          ))}
        </>
      ) : (
        loaded && (
          <div className="flex flex-col items-start gap-2 rounded-md border border-dashed border-border-strong px-5 py-6">
            <CalendarClock className="size-5 text-text-3" />
            <p className="m-0 font-medium">No scheduled sessions yet.</p>
            <p className="m-0 max-w-[520px] text-[13px] text-text-2">
              A scheduled session starts on its own, on the days and at the times you choose, with the instructions you
              write. Each run is a session you can open afterwards.
            </p>
            <span className="mt-1 flex gap-2">
              <Button onClick={() => openScheduleDialog(null)}>
                <Plus />
                New schedule
              </Button>
              <RecommendButton />
            </span>
          </div>
        )
      )}
    </PageWrap>
  );
}

// Suggests a schedule from the recent chats and opens it in the new-schedule dialog; it makes nothing itself.
function RecommendButton() {
  const busy = useSched((s) => s.recommending);
  return (
    <Button disabled={busy} onClick={() => void recommendSchedule()}>
      {busy ? <LoaderCircle className="animate-spin" /> : <Sparkles />}
      {busy ? "Recommending…" : "Recommend schedule"}
    </Button>
  );
}

const ScheduleList = ({ list }: { list: Schedule[] }) => (
  <ul className="m-0 list-none overflow-hidden rounded-md border border-border p-0 [&>li+li]:border-t [&>li+li]:border-border">
    {list.map((s) => (
      <ScheduleLine key={s.id} s={s} />
    ))}
  </ul>
);

function StatusTag({ r }: { r: ScheduleRun }) {
  return (
    <Tag
      className={cn(
        r.status === "running" && "border-text text-text",
        r.status === "failed" && "border-text-2 text-text",
      )}
    >
      {statusWord(r)}
    </Tag>
  );
}

function ScheduleLine({ s }: { s: Schedule }) {
  const open = () => showPage({ kind: "schedule", id: s.id });
  const last = lastRun(s);
  const now = running(s);
  const asks = waitingRun(s);
  const next = nextLabel(s);
  const project = useApp((st) => (s.project ? st.projects.find((p) => p.id === s.project) : undefined));
  return (
    <li
      role="link"
      tabIndex={0}
      onClick={open}
      onKeyDown={(e) => {
        if (e.key === "Enter" && e.target === e.currentTarget) open();
      }}
      className="group flex cursor-pointer items-center gap-3 px-3.5 py-3 hover:bg-side"
    >
      <CalendarClock className={cn("size-[18px] shrink-0", stateWord(s) ? "text-text-3" : "text-text-2")} />
      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className={cn("flex min-w-0 items-center gap-1.5 font-medium", stateWord(s) && "text-text-2")}>
          <span className="truncate">{s.name}</span>
          {stateWord(s) && <Tag>{stateWord(s)}</Tag>}
          {now && <Tag className="border-text text-text">{asks ? "needs you" : "running"}</Tag>}
        </span>
        {s.description && <span className="truncate text-[12.5px] text-text-2">{s.description}</span>}
        <span className="text-[11.5px] text-text-3">
          {repeatsLabel(s)}
          {project && !s.bot ? ` · ${project.name}` : ""}
          {next ? ` · next ${next}` : ""}
          {last && last.status !== "running"
            ? ` · last ${statusWord(last).toLowerCase()} ${ago(last.finished || last.started)}`
            : ""}
        </span>
      </div>
      <span onClick={(e) => e.stopPropagation()} className="flex items-center gap-0.5">
        <ScheduleActions s={s} compact />
      </span>
    </li>
  );
}

// Run now (or Stop), Pause or Resume (not once it has ended), and a menu with Edit and Delete.
function ScheduleActions({ s, compact }: { s: Schedule; compact?: boolean }) {
  const now = running(s);
  const quiet = compact ? "opacity-0 focus-visible:opacity-100 group-hover:opacity-100" : "";
  return (
    <>
      {now ? (
        <Tip label="Stop this run">
          <Button
            variant={compact ? "ghost" : "outline"}
            size={compact ? "icon" : "md"}
            aria-label={`Stop ${s.name}'s run`}
            className={cn(compact && "p-[5px]")}
            onClick={() => void stopRun(s, now.id)}
          >
            <Square />
            {!compact && "Stop"}
          </Button>
        </Tip>
      ) : (
        <Tip label="Run it now">
          <Button
            variant={compact ? "ghost" : "primary"}
            size={compact ? "icon" : "md"}
            aria-label={`Run ${s.name} now`}
            className={cn(compact && "p-[5px]", quiet)}
            onClick={() => void runNow(s)}
          >
            <Play />
            {!compact && "Run now"}
          </Button>
        </Tip>
      )}
      {!s.ended && (
        <Tip label={s.paused ? "Resume" : "Pause"}>
          <Button
            variant={compact ? "ghost" : "outline"}
            size={compact ? "icon" : "md"}
            aria-label={s.paused ? `Resume ${s.name}` : `Pause ${s.name}`}
            className={cn(compact && "p-[5px]", compact && !s.paused && quiet)}
            onClick={() => void setPaused(s, !s.paused)}
          >
            {s.paused ? <Play /> : <Pause />}
            {!compact && (s.paused ? "Resume" : "Pause")}
          </Button>
        </Tip>
      )}
      <Menu>
        <MenuTrigger asChild>
          <Button
            variant={compact ? "ghost" : "outline"}
            size="icon"
            aria-label={`More for ${s.name}`}
            className={cn(compact && "p-[5px]")}
          >
            <Ellipsis />
          </Button>
        </MenuTrigger>
        <MenuContent>
          <MenuItem onSelect={() => openScheduleDialog(s)}>
            <Pencil />
            Edit
          </MenuItem>
          <MenuSep />
          <MenuItem danger onSelect={() => void removeSchedule(s)}>
            <Trash2 />
            Delete
          </MenuItem>
        </MenuContent>
      </Menu>
    </>
  );
}

const TRIGGER_WORDS: Record<string, string> = { manual: "run now" };

export function SchedulePage({ s }: { s: Schedule }) {
  const next = nextLabel(s);
  const bot = useApp((st) => (s.bot ? st.bots.find((b) => b.id === s.bot) : undefined));
  return (
    <div className="flex-1 overflow-y-auto px-8 pb-10 pt-7 max-[700px]:px-4" aria-live="polite">
      <div className="mx-auto flex max-w-[1080px] flex-col gap-[18px]">
        {bot ? (
          <BackButton onClick={() => void openBotTasks(bot.id, "scheduled")}>{bot.name}</BackButton>
        ) : (
          <BackButton onClick={() => showPage({ kind: "scheduled" })}>All schedules</BackButton>
        )}
        <PageHead
          title={
            <span className="flex flex-wrap items-center gap-2">
              {s.name}
              {stateWord(s) && <Tag>{stateWord(s)}</Tag>}
            </span>
          }
          sub={
            s.bot ? undefined : (
              <p className="m-0 text-[12.5px] text-text-3">
                {repeatsLabel(s)}
                {stateWord(s) ? ` (${stateWord(s)})` : next ? ` · next ${next}` : ""}
              </p>
            )
          }
        >
          <ScheduleActions s={s} />
        </PageHead>
        {s.bot ? (
          <RoutineBody s={s} />
        ) : (
          <div className="grid grid-cols-[minmax(0,1fr)_300px] items-start gap-6 max-[900px]:grid-cols-1">
            <section aria-label="Runs" className="flex min-w-0 flex-col gap-2.5">
              <div className="flex items-baseline gap-2">
                <Caption>Runs</Caption>
                <RunCount s={s} />
              </div>
              <RunList s={s} />
            </section>
            <ScheduleDetails s={s} />
          </div>
        )}
      </div>
    </div>
  );
}

const RunCount = ({ s }: { s: Schedule }) => (
  <span className="text-[12px] text-text-3">
    {s.runs.length
      ? `${plural(s.runs.length, "run", "runs")}, ${s.runs.filter((r) => r.status === "done").length} done`
      : ""}
  </span>
);

function RunList({ s }: { s: Schedule }) {
  const next = nextLabel(s);
  const runs = [...s.runs].reverse();
  return (
    <ul className="m-0 list-none overflow-hidden rounded-md border border-border p-0 [&>li+li]:border-t [&>li+li]:border-border">
      {!runs.length && (
        <li className="px-3.5 py-6 text-center text-text-3">
          {s.ended
            ? "No runs. It has ended."
            : s.paused
              ? "No runs yet. It's paused."
              : `No runs yet. ${next ? `The first is ${next}.` : ""}`}
        </li>
      )}
      {runs.map((r) => (
        <RunLine key={r.id || r.started} s={s} r={r} />
      ))}
    </ul>
  );
}

// A bot's routine: its instructions and its runs, each on a tab, with when it runs on the side.
const ROUTINE_TABS = ["Instructions", "Runs"] as const;

function RoutineBody({ s }: { s: Schedule }) {
  const [tab, setTab] = useState<(typeof ROUTINE_TABS)[number]>(() => (waitingRun(s) ? "Runs" : "Instructions"));
  const next = nextLabel(s);
  const tz = useSched((st) => st.timezone) || undefined;
  return (
    <div className="grid grid-cols-[minmax(0,1fr)_240px] items-start gap-6 max-[900px]:grid-cols-1">
      <section className="flex min-w-0 flex-col gap-3">
        <div
          role="tablist"
          aria-label={`${s.name}'s pages`}
          className="flex items-baseline gap-1 border-b border-border"
        >
          {ROUTINE_TABS.map((t) => (
            <button
              key={t}
              type="button"
              role="tab"
              aria-selected={tab === t}
              onClick={() => setTab(t)}
              className={cn(
                "-mb-px border-b-2 px-3 pb-2 pt-1",
                tab === t ? "border-text font-medium" : "border-transparent text-text-2 hover:text-text",
              )}
            >
              {t}
              {t === "Runs" && s.runs.length ? (
                <span className="ml-1.5 text-[12px] text-text-3">{s.runs.length}</span>
              ) : null}
            </button>
          ))}
        </div>
        {tab === "Instructions" ? (
          <p
            role="tabpanel"
            className="m-0 whitespace-pre-wrap rounded-md border border-border px-3.5 py-3 text-[13px] leading-relaxed [overflow-wrap:anywhere]"
          >
            {s.instructions}
          </p>
        ) : (
          <div role="tabpanel">
            <RunList s={s} />
          </div>
        )}
      </section>
      <aside
        aria-label="When it runs"
        className="flex flex-col gap-3 rounded-md border border-border bg-side px-4 py-3.5 max-[900px]:order-first"
      >
        <Detail label="Repeats">{describeWhen(s.when)}</Detail>
        {s.ends_at ? <Detail label={s.ended ? "Ended" : "Ends"}>{runTime(s.ends_at, tz)}</Detail> : null}
        <Detail label="Next">{s.ended ? "None" : s.paused ? "Paused" : next || "Not set"}</Detail>
      </aside>
    </div>
  );
}

function RunLine({ s, r }: { s: Schedule; r: ScheduleRun }) {
  const tz = useSched((st) => st.timezone);
  const openable = !!r.session && r.status !== "running";
  const go = () => {
    if (openable) void resume(r.session!);
  };
  const bits = [runTime(r.started, tz || undefined)];
  if (TRIGGER_WORDS[r.trigger]) bits.push(TRIGGER_WORDS[r.trigger]);
  if (r.finished && r.status !== "missed" && r.status !== "skipped")
    bits.push(`took ${Math.max(1, Math.round((r.finished - r.started) / 60))} min`);
  if (r.cost != null) bits.push(`$${r.cost.toFixed(2)}`);
  return (
    <li
      role={openable ? "link" : undefined}
      tabIndex={openable ? 0 : undefined}
      title={openable ? "Open this run's session" : undefined}
      onClick={go}
      onKeyDown={(e) => {
        if (e.key === "Enter" && e.target === e.currentTarget) go();
      }}
      className={cn("flex items-start gap-3 px-3.5 py-2.5", openable && "cursor-pointer hover:bg-side")}
    >
      <StatusTag r={r} />
      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="text-[12px] text-text-3">{bits.join(" · ")}</span>
        {r.summary && <span className="line-clamp-3 whitespace-pre-wrap text-[13px] text-text-2">{r.summary}</span>}
        {r.status === "running" && !r.waiting && (
          <span className="text-[12.5px] text-text-2">
            {r.stop ? "Stopping…" : "Under way. Its session opens once it finishes."}
          </span>
        )}
        {r.status === "running" && r.waiting && !r.stop && (
          <div className="mt-1 flex flex-col gap-2 rounded-sm border border-border-strong bg-surface px-3 py-2.5">
            <span className="text-[13px]">
              <span className="font-semibold">It wants to run {r.waiting.tool}</span>
              {r.waiting.what ? <span className="font-code text-[12px] text-text-2"> {r.waiting.what}</span> : null}
            </span>
            {r.waiting.reason && (
              <span className="text-[12.5px] text-text-2">Auto-approve's check asks you: {r.waiting.reason}</span>
            )}
            <span className="flex gap-1.5">
              <Button size="sm" onClick={() => void answerRun(s, r.id, false)}>
                Decline
              </Button>
              <Button size="sm" variant="primary" onClick={() => void answerRun(s, r.id, true)}>
                Allow
              </Button>
            </span>
          </div>
        )}
      </div>
      {r.status === "running" && !r.stop && (
        <Button size="sm" onClick={() => void stopRun(s, r.id)}>
          <Square className="size-[13px]" />
          Stop
        </Button>
      )}
    </li>
  );
}

const Detail = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="flex flex-col gap-1">
    <span className="text-[11.5px] font-semibold text-text-3">{label}</span>
    <div className="text-[13px] [overflow-wrap:anywhere]">{children}</div>
  </div>
);

function ScheduleDetails({ s }: { s: Schedule }) {
  const project = useApp((st) => (s.project ? st.projects.find((p) => p.id === s.project) : undefined));
  const bot = useApp((st) => (s.bot ? st.bots.find((b) => b.id === s.bot) : undefined));
  return (
    <aside
      aria-label="Schedule details"
      className="flex flex-col gap-4 rounded-md border border-border bg-side px-4 py-3.5 max-[900px]:order-first"
    >
      <div className="flex items-center">
        <Caption>Details</Caption>
        <span className="flex-1" />
        <Button variant="ghost" size="sm" onClick={() => openScheduleDialog(s)}>
          <Pencil className="size-[13px]" />
          Edit
        </Button>
      </div>
      {s.description && <Detail label="What it's for">{s.description}</Detail>}
      <Detail label="When">
        {repeatsLabel(s)}
        <div className="text-[12px] text-text-3">On this computer's clock. Times Leeway misses are skipped.</div>
      </Detail>
      {s.bot ? (
        <Detail label="Bot">
          {bot ? (
            <button
              type="button"
              className="text-left underline underline-offset-[3px]"
              onClick={() => showPage({ kind: "bot", id: bot.id })}
            >
              {bot.name}
            </button>
          ) : (
            "Removed"
          )}
        </Detail>
      ) : (
        <Detail label="Project">
          {project ? (
            <button
              type="button"
              className="text-left underline underline-offset-[3px]"
              onClick={() => showPage({ kind: "project", id: project.id })}
            >
              {project.name}
            </button>
          ) : (
            "None: it runs in your home folder"
          )}
        </Detail>
      )}
      {!s.bot && (
        <Detail label="Model">
          {s.model ? <span className="font-code text-[12px]">{s.model}</span> : "The one new sessions use"}
        </Detail>
      )}
      <Detail label="Permissions">{s.allows}</Detail>
      <Detail label="Instructions">
        <p className="m-0 max-h-[240px] overflow-y-auto whitespace-pre-wrap rounded-sm border border-border bg-bg px-2.5 py-2 font-code text-[12px]">
          {s.instructions}
        </p>
      </Detail>
    </aside>
  );
}
