import { Ellipsis, Pause, Pencil, Play, Square, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import type { Schedule } from "@/lib/types";
import { openScheduleDialog, removeSchedule, runNow, setPaused, stopRun } from "@/store/schedules";

export const running = (s: Schedule) => s.runs.find((r) => r.status === "running");

// A manual run is independent of the automatic schedule: it remains available when paused or ended.
export function ScheduleRunActions({ s, size = "md" }: { s: Schedule; size?: "sm" | "md" }) {
  const now = running(s);
  return (
    <>
      {now ? (
        <Tip label="Stop this run">
          <Button
            variant="outline"
            size={size}
            aria-label={`Stop ${s.name}'s run`}
            disabled={!!now.stop}
            onClick={() => void stopRun(s, now.id)}
          >
            <Square />
            {now.stop ? "Stopping…" : "Stop"}
          </Button>
        </Tip>
      ) : (
        <Tip label="Run it now">
          <Button variant="primary" size={size} aria-label={`Run ${s.name} now`} onClick={() => void runNow(s)}>
            <Play />
            Run now
          </Button>
        </Tip>
      )}
      {!s.ended && (
        <Tip label={s.paused ? "Resume automatic runs" : "Pause automatic runs"}>
          <Button
            variant="outline"
            size={size}
            aria-label={s.paused ? `Resume ${s.name}` : `Pause ${s.name}`}
            onClick={() => void setPaused(s, !s.paused)}
          >
            {s.paused ? <Play /> : <Pause />}
            {s.paused ? "Resume" : "Pause"}
          </Button>
        </Tip>
      )}
    </>
  );
}

export function ScheduleMore({ s, edit = true }: { s: Schedule; edit?: boolean }) {
  return (
    <Menu>
      <MenuTrigger asChild>
        <Button variant={edit ? "outline" : "ghost"} size="icon" aria-label={`More for ${s.name}`}>
          <Ellipsis />
        </Button>
      </MenuTrigger>
      <MenuContent>
        {edit && (
          <>
            <MenuItem onSelect={() => openScheduleDialog(s)}>
              <Pencil />
              Edit
            </MenuItem>
            <MenuSep />
          </>
        )}
        <MenuItem danger onSelect={() => void removeSchedule(s)}>
          <Trash2 />
          Delete
        </MenuItem>
      </MenuContent>
    </Menu>
  );
}
