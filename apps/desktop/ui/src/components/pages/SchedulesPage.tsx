import { CalendarClock, LoaderCircle, Pencil, Plus, Sparkles } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Caption, Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { plural, runTime } from "@/lib/format";
import type { Schedule } from "@/lib/types";
import { showPage, useApp } from "@/store/app";
import { openBotTasks } from "@/store/workbench";
import {
  describeWhen,
  nextLabel,
  openScheduleDialog,
  recommendSchedule,
  refreshSchedules,
  repeatsLabel,
  stateWord,
  useSched,
  waitingRun,
} from "@/store/schedules";
import { BackButton, PageHead } from "./common";
import { ScheduleOverview } from "./ScheduleOverview";
import { ScheduleMore, ScheduleRunActions } from "./ScheduleControls";
import { RunList } from "./ScheduleRuns";

// Scheduled sessions: every schedule, with when it runs next and how its last run went; and one schedule's page, with
// its runs (each a session) and its settings.

// Where schedules run now, in words.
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
      Schedules run while Leeway is open, after you quit it and, with Start at login on, after a restart. Times it
      misses are skipped.
    </p>
  );
}

export function SchedulesPage() {
  const list = useSched((s) => s.list);
  const loaded = useSched((s) => s.loaded);
  useEffect(() => void refreshSchedules(), []);
  return (
    <div className="min-w-0 flex-1 overflow-y-auto px-8 pb-10 pt-6 max-[700px]:px-4" aria-live="polite">
      <div className="mx-auto flex max-w-[1360px] flex-col gap-4">
        <PageHead
          title="Schedules"
          sub={
            <p className="m-0 text-[12.5px] text-text-3">
              Automate work with scheduled agent runs. {plural(list.length, "schedule", "schedules")}
            </p>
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
          <ScheduleOverview schedules={list} />
        ) : (
          loaded && (
            <div className="flex flex-col items-start gap-2 rounded-md border border-dashed border-border-strong px-5 py-6">
              <CalendarClock className="size-5 text-text-3" />
              <p className="m-0 font-medium">No scheduled sessions yet.</p>
              <p className="m-0 max-w-[520px] text-[13px] text-text-2">
                A scheduled session starts on its own, on the days and at the times you choose, with the instructions
                you write. Each run is a session you can open afterwards.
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
      </div>
    </div>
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
          <ScheduleRunActions s={s} />
          <ScheduleMore s={s} />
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

const Detail = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="flex flex-col gap-1">
    <span className="text-[11.5px] font-semibold text-text-3">{label}</span>
    <div className="text-[13px] [overflow-wrap:anywhere]">{children}</div>
  </div>
);

function ScheduleDetails({ s }: { s: Schedule }) {
  const project = useApp((st) =>
    s.space
      ? st.spaces.find((p) => p.id === s.space)
      : s.project
        ? st.projects.find((p) => p.id === s.project)
        : undefined,
  );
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
              onClick={() => showPage({ kind: s.space ? "space" : "project", id: project.id })}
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
