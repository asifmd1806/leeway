import { CalendarClock, Ellipsis, Pause, Pencil, Play, Plus, Square, Trash2 } from "lucide-react";
import { useEffect, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Caption, Tag } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { ago, plural, when as whenText } from "@/lib/format";
import type { Schedule, ScheduleRun } from "@/lib/types";
import { resume, showPage, useApp } from "@/store/app";
import { openScheduleDialog, refreshSchedules, removeSchedule, runNow, setPaused, STATUS_WORDS, stopRun, useSched } from "@/store/schedules";
import { BackButton, BackToChat, PageHead, PageWrap } from "./common";

// Scheduled sessions: every schedule, with when it runs next and how its last run went; and one schedule's page, with
// its runs (each a session) and its settings.

const lastRun = (s: Schedule) => s.runs[s.runs.length - 1];
const running = (s: Schedule) => s.runs.find((r) => r.status === "running");

// Where schedules run now, in words, when nothing runs them while the app is closed.
function RunnerNote() {
  const runners = useSched((s) => s.runners);
  const always = runners.some((r) => r.kind === "daemon");
  if (always) return <p className="m-0 text-[12.5px] text-text-3">Schedules run all the time on this computer, also while the app is closed.</p>;
  return (
    <p className="m-0 text-[12.5px] text-text-3">
      Schedules run while Leeway is open. To run them while it's closed too, run <code>leeway scheduler install</code> once in a terminal.
    </p>
  );
}

export function SchedulesPage() {
  const list = useSched((s) => s.list);
  const loaded = useSched((s) => s.loaded);
  useEffect(() => void refreshSchedules(), []);
  const paused = list.filter((s) => s.paused).length;
  return (
    <PageWrap>
      <BackToChat />
      <PageHead
        title="Scheduled"
        sub={<p className="m-0 text-[12.5px] text-text-3">{`${plural(list.length, "schedule", "schedules")}${paused ? `, ${paused} paused` : ""}`}</p>}
      >
        <Button variant="primary" onClick={() => openScheduleDialog(null)}>
          <Plus />
          New schedule
        </Button>
      </PageHead>
      <RunnerNote />
      {list.length ? (
        <ul className="m-0 list-none overflow-hidden rounded-md border border-border p-0 [&>li+li]:border-t [&>li+li]:border-border">
          {list.map((s) => (
            <ScheduleLine key={s.id} s={s} />
          ))}
        </ul>
      ) : (
        loaded && (
          <div className="flex flex-col items-start gap-2 rounded-md border border-dashed border-border-strong px-5 py-6">
            <CalendarClock className="size-5 text-text-3" />
            <p className="m-0 font-medium">No scheduled sessions yet.</p>
            <p className="m-0 max-w-[520px] text-[13px] text-text-2">
              A scheduled session starts on its own, on the days and at the times you choose, with the instructions you write. Each run is a session you can
              open afterwards.
            </p>
            <Button className="mt-1" onClick={() => openScheduleDialog(null)}>
              <Plus />
              New schedule
            </Button>
          </div>
        )
      )}
    </PageWrap>
  );
}

function StatusTag({ r }: { r: ScheduleRun }) {
  return <Tag className={cn(r.status === "running" && "border-text text-text", r.status === "failed" && "border-text-2 text-text")}>{STATUS_WORDS[r.status] || r.status}</Tag>;
}

function ScheduleLine({ s }: { s: Schedule }) {
  const open = () => showPage({ kind: "schedule", id: s.id });
  const last = lastRun(s);
  const now = running(s);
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
      <CalendarClock className={cn("size-[18px] shrink-0", s.paused ? "text-text-3" : "text-text-2")} />
      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className={cn("flex min-w-0 items-center gap-1.5 font-medium", s.paused && "text-text-2")}>
          <span className="truncate">{s.name}</span>
          {s.paused && <Tag>paused</Tag>}
          {now && <Tag className="border-text text-text">running</Tag>}
        </span>
        {s.description && <span className="truncate text-[12.5px] text-text-2">{s.description}</span>}
        <span className="text-[11.5px] text-text-3">
          {s.describe}
          {project ? ` · ${project.name}` : ""}
          {!s.paused && s.next_label ? ` · next ${s.next_label}` : ""}
          {last && last.status !== "running" ? ` · last ${(STATUS_WORDS[last.status] || last.status).toLowerCase()} ${ago(last.finished || last.started)}` : ""}
        </span>
      </div>
      <span onClick={(e) => e.stopPropagation()} className="flex items-center gap-0.5">
        <ScheduleActions s={s} compact />
      </span>
    </li>
  );
}

// Run now (or Stop), Pause or Resume, and a menu with Edit and Delete.
function ScheduleActions({ s, compact }: { s: Schedule; compact?: boolean }) {
  const now = running(s);
  const quiet = compact ? "opacity-0 focus-visible:opacity-100 group-hover:opacity-100" : "";
  return (
    <>
      {now ? (
        <Tip label="Stop this run">
          <Button variant={compact ? "ghost" : "outline"} size={compact ? "icon" : "md"} aria-label={`Stop ${s.name}'s run`} className={cn(compact && "p-[5px]")} onClick={() => void stopRun(s, now.id)}>
            <Square />
            {!compact && "Stop"}
          </Button>
        </Tip>
      ) : (
        <Tip label="Run it now">
          <Button variant={compact ? "ghost" : "primary"} size={compact ? "icon" : "md"} aria-label={`Run ${s.name} now`} className={cn(compact && "p-[5px]", quiet)} onClick={() => void runNow(s)}>
            <Play />
            {!compact && "Run now"}
          </Button>
        </Tip>
      )}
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
      <Menu>
        <MenuTrigger asChild>
          <Button variant={compact ? "ghost" : "outline"} size="icon" aria-label={`More for ${s.name}`} className={cn(compact && "p-[5px]")}>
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

const TRIGGER_WORDS: Record<string, string> = { manual: "run now", catch_up: "catch-up" };

export function SchedulePage({ s }: { s: Schedule }) {
  const runs = [...s.runs].reverse();
  const done = s.runs.filter((r) => r.status === "done").length;
  return (
    <div className="flex-1 overflow-y-auto px-8 pb-10 pt-7 max-[700px]:px-4" aria-live="polite">
      <div className="mx-auto flex max-w-[1080px] flex-col gap-[18px]">
        <div className="flex flex-wrap gap-1.5">
          <BackButton onClick={() => showPage({ kind: "scheduled" })}>All schedules</BackButton>
          <BackToChat />
        </div>
        <PageHead
          title={
            <span className="flex flex-wrap items-center gap-2">
              {s.name}
              {s.paused && <Tag>paused</Tag>}
            </span>
          }
          sub={
            <p className="m-0 text-[12.5px] text-text-3">
              Runs {s.describe}
              {s.paused ? " (paused)" : s.next_label ? ` · next ${s.next_label}` : ""}
            </p>
          }
        >
          <ScheduleActions s={s} />
        </PageHead>
        <div className="grid grid-cols-[minmax(0,1fr)_300px] items-start gap-6 max-[900px]:grid-cols-1">
          <section aria-label="Runs" className="flex min-w-0 flex-col gap-2.5">
            <div className="flex items-baseline gap-2">
              <Caption>Runs</Caption>
              <span className="text-[12px] text-text-3">{s.runs.length ? `${plural(s.runs.length, "run", "runs")}, ${done} done` : ""}</span>
            </div>
            <ul className="m-0 list-none overflow-hidden rounded-md border border-border p-0 [&>li+li]:border-t [&>li+li]:border-border">
              {!runs.length && (
                <li className="px-3.5 py-6 text-center text-text-3">
                  {s.paused ? "No runs yet. It's paused." : `No runs yet. ${s.next_label ? `The first is ${s.next_label}.` : ""}`}
                </li>
              )}
              {runs.map((r) => (
                <RunLine key={r.id || r.started} s={s} r={r} />
              ))}
            </ul>
          </section>
          <ScheduleDetails s={s} />
        </div>
      </div>
    </div>
  );
}

function RunLine({ s, r }: { s: Schedule; r: ScheduleRun }) {
  const openable = !!r.session && r.status !== "running";
  const go = () => {
    if (openable) void resume(r.session!);
  };
  const bits = [whenText(r.started)];
  if (TRIGGER_WORDS[r.trigger]) bits.push(TRIGGER_WORDS[r.trigger]);
  if (r.count && r.count > 1) bits.push(`for ${r.count} missed times`);
  if (r.finished && r.status !== "missed" && r.status !== "skipped") bits.push(`took ${Math.max(1, Math.round((r.finished - r.started) / 60))} min`);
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
        {r.status === "running" && <span className="text-[12.5px] text-text-2">{r.stop ? "Stopping…" : "Under way. Its session opens once it finishes."}</span>}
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
  return (
    <aside aria-label="Schedule details" className="flex flex-col gap-4 rounded-md border border-border bg-side px-4 py-3.5 max-[900px]:order-first">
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
        {s.describe}
        <div className="text-[12px] text-text-3">{s.timezone}</div>
      </Detail>
      <Detail label="Runs in">
        {project ? (
          <button type="button" className="text-left underline underline-offset-[3px]" onClick={() => showPage({ kind: "project", id: project.id })}>
            {project.name}
          </button>
        ) : (
          <span className="font-code text-[12px]">{s.workdir}</span>
        )}
      </Detail>
      <Detail label="Model">{s.model ? <span className="font-code text-[12px]">{s.model}</span> : "The one new sessions use"}</Detail>
      <Detail label="Permission set">{s.allows.charAt(0).toUpperCase() + s.allows.slice(1)}</Detail>
      <Detail label="Times missed while Leeway wasn't running">{s.missed === "skip" ? "Skipped" : "One catch-up run"}</Detail>
      <Detail label="Instructions">
        <p className="m-0 max-h-[240px] overflow-y-auto whitespace-pre-wrap rounded-sm border border-border bg-bg px-2.5 py-2 font-code text-[12px]">{s.instructions}</p>
      </Detail>
    </aside>
  );
}
