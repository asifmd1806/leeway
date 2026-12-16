// The side panel's Scheduled tasks: the schedules of the open chat's project, each with how it repeats and when it
// runs next, and the button that adds one to the project. A schedule opens on its own page. In a bot's chat they are
// the bot's routines.

import { CalendarClock, Plus } from "lucide-react";
import { useEffect } from "react";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { showPage, useApp } from "@/store/app";
import { describeWhen, nextLabel, openScheduleDialog, refreshSchedules, useSched, waitingRun } from "@/store/schedules";

export function SchedulesView() {
  const project = useApp((s) => s.projectId);
  const bot = useApp((s) => (s.bots.some((b) => b.id === s.projectId) ? s.projectId : null));
  const all = useSched((s) => s.list);
  const loaded = useSched((s) => s.loaded);
  useEffect(() => void refreshSchedules(), []);
  const list = all.filter((s) => s.project === project);
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex items-center gap-2 border-b border-border px-3 py-2">
        <span className="flex-1 text-[12.5px] font-semibold text-text-2">{bot ? "Routines" : "Scheduled tasks"}</span>
        <Button variant="outline" size="sm" disabled={!project} onClick={() => openScheduleDialog(null, project, bot)}>
          <Plus />
          {bot ? "New routine" : "New schedule"}
        </Button>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        {!list.length ? (
          loaded && <p className="m-0 px-3 py-6 text-center text-[12.5px] text-text-3">{bot ? "No routines yet." : "No scheduled tasks in this project."}</p>
        ) : (
          <ul className="m-0 list-none p-0 [&>li+li]:border-t [&>li+li]:border-border">
            {list.map((s) => {
              const next = nextLabel(s);
              const running = s.runs.some((r) => r.status === "running");
              const asks = waitingRun(s);
              return (
                <li key={s.id}>
                  <button
                    type="button"
                    onClick={() => showPage({ kind: "schedule", id: s.id })}
                    className="flex w-full items-start gap-2.5 px-3 py-2.5 text-left hover:bg-surface"
                  >
                    <CalendarClock className={cn("mt-px size-4 shrink-0", s.paused ? "text-text-3" : "text-text-2")} />
                    <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                      <span className="flex min-w-0 items-center gap-1.5 font-medium">
                        <span className="truncate">{s.name}</span>
                        {s.paused && <Tag>paused</Tag>}
                        {running && <Tag className="border-text text-text">{asks ? "needs you" : "running"}</Tag>}
                      </span>
                      <span className="text-[11.5px] text-text-3">
                        {describeWhen(s.when)}
                        {next ? ` · next ${next}` : ""}
                      </span>
                    </span>
                  </button>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </div>
  );
}
