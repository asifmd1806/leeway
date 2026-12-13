import { Ellipsis, MessageSquare, Pause, Pencil, Play, Plus, Trash2 } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { BotMemory } from "@/components/bots/BotMemory";
import { BotPicture } from "@/components/bots/BotPicture";
import { BotSettings } from "@/components/bots/BotSettings";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Tag } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { runTime } from "@/lib/format";
import type { Bot, Schedule } from "@/lib/types";
import { call, openBot, refreshProjects, removeBot, showPage } from "@/store/app";
import { describeWhen, openScheduleDialog, refreshSchedules, removeSchedule, runNow, setPaused, statusWord, useSched } from "@/store/schedules";
import { BackButton } from "./common";
import { ProjectArtifacts } from "./ProjectArtifacts";

const TABS = ["Routines", "Memory", "Library", "Settings"] as const;
type BotTab = (typeof TABS)[number];

// One bot: its picture, name and purpose, then its routines, its own memory and its library (the artifacts its chat,
// threads and routine runs kept), and its settings.
export function BotPage({ b }: { b: Bot }) {
  const [tab, setTab] = useState<BotTab>("Routines");
  const list = useSched((s) => s.list);
  const routines = useMemo(() => list.filter((x) => x.bot === b.id), [list, b.id]);
  const loaded = useSched((s) => s.loaded);
  useEffect(() => void refreshSchedules(), []);
  return (
    <div className="flex-1 overflow-y-auto px-8 pb-10 pt-7 max-[700px]:px-4" aria-live="polite">
      <div className="mx-auto flex max-w-[1080px] flex-col gap-[18px]">
        <BackButton onClick={() => showPage({ kind: "bots" })}>All bots</BackButton>
        <header className="flex items-center gap-4">
          <BotPicture name={b.name} picture={b.picture} dim={b.paused || b.offline} />
          <div className="flex min-w-0 flex-1 flex-col gap-1">
            <div className="flex min-w-0 items-center gap-2">
              <h1 className="m-0 truncate text-[22px] font-semibold tracking-[-.015em]">{b.name}</h1>
              {b.primary && <Tag>primary</Tag>}
              {b.offline && <Tag>offline</Tag>}
              {b.paused && <Tag>paused</Tag>}
            </div>
            <p className="m-0 line-clamp-2 text-[13px] text-text-2">{b.purpose}</p>
          </div>
          <Button onClick={() => void call("update_bot", { id: b.id, paused: !b.paused }).finally(() => void refreshProjects())}>
            {b.paused ? <Play /> : <Pause />}
            {b.paused ? "Resume" : "Pause"}
          </Button>
          <Button variant="danger" onClick={() => void removeBot(b)}>
            <Trash2 />
            Delete
          </Button>
          <Button onClick={() => void openBot(b.id)}>
            <MessageSquare />
            Open chat
          </Button>
        </header>
        <div role="tablist" aria-label={`${b.name}'s pages`} className="flex gap-1 border-b border-border">
          {TABS.map((t) => (
            <button
              key={t}
              type="button"
              role="tab"
              aria-selected={tab === t}
              onClick={() => setTab(t)}
              className={cn("-mb-px border-b-2 px-3 pb-2 pt-1", tab === t ? "border-text font-medium" : "border-transparent text-text-2 hover:text-text")}
            >
              {t}
            </button>
          ))}
        </div>
        {tab === "Memory" && <BotMemory b={b} />}
        {tab === "Library" && <ProjectArtifacts p={b} />}
        {tab === "Settings" && <BotSettings b={b} />}
        {tab === "Routines" && (
          <>
            <div className="flex items-center">
              <span className="flex-1" />
              <Button onClick={() => openScheduleDialog(null, b.id, b.id)}>
                <Plus />
                New routine
              </Button>
            </div>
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
              loaded && (
                <p className="m-0 rounded-md border border-dashed border-border-strong px-4 py-5 text-text-3">
                  No routines yet. Ask {b.name} in its chat, or add one.
                </p>
              )
            )}
          </>
        )}
      </div>
    </div>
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
        {r.paused && <Tag>paused</Tag>}
      </span>
      <span role="cell" className="truncate text-[12.5px] text-text-2">
        {describeWhen(r.when)}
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
            <MenuItem onSelect={() => void setPaused(r, !r.paused)}>
              {r.paused ? <Play /> : <Pause />}
              {r.paused ? "Resume" : "Pause"}
            </MenuItem>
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
