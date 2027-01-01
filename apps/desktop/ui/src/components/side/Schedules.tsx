// The side panel's Scheduled tasks: the schedules of the open chat's project, each with how it repeats and when it
// runs next, and the button that adds one to the project. A schedule opens on its own page.

import { CalendarClock, Plus } from "lucide-react";
import { useEffect } from "react";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { showPage, useApp } from "@/store/app";
import {
  nextLabel,
  openScheduleDialog,
  refreshSchedules,
  repeatsLabel,
  stateWord,
  useSched,
  waitingRun,
} from "@/store/schedules";

export function SchedulesView() {
  const project = useApp((s) => s.projectId);
  const space = useApp((s) => s.spaceId);
  const all = useSched((s) => s.list);
  const loaded = useSched((s) => s.loaded);
  useEffect(() => void refreshSchedules(), []);
  const list = all.filter((s) => (space ? s.space === space : !!project && s.project === project && !s.space));
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex items-center gap-2 border-b border-border px-3 py-2">
        <span className="flex-1 text-[12.5px] font-semibold text-text-2">Scheduled tasks</span>
        <Button
          variant="outline"
          size="sm"
          disabled={!project && !space}
          onClick={() => openScheduleDialog(null, project, null, space)}
        >
          <Plus />
          New schedule
        </Button>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        {!list.length ? (
          loaded && (
            <p className="m-0 px-3 py-6 text-center text-[12.5px] text-text-3">No scheduled tasks in this workspace.</p>
          )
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
                    <CalendarClock
                      className={cn("mt-px size-4 shrink-0", stateWord(s) ? "text-text-3" : "text-text-2")}
                    />
                    <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                      <span className="flex min-w-0 items-center gap-1.5 font-medium">
                        <span className="truncate">{s.name}</span>
                        {stateWord(s) && <Tag>{stateWord(s)}</Tag>}
                        {running && <Tag className="border-text text-text">{asks ? "needs you" : "running"}</Tag>}
                      </span>
                      <span className="text-[11.5px] text-text-3">
                        {repeatsLabel(s)}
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
