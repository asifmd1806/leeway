import { Square } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { runTime } from "@/lib/format";
import type { Schedule, ScheduleRun } from "@/lib/types";
import { resume } from "@/store/app";
import { answerRun, nextLabel, statusWord, stopRun, useSched } from "@/store/schedules";

const TRIGGER_WORDS: Record<string, string> = { manual: "run now" };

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

export function RunList({ s, compact = false }: { s: Schedule; compact?: boolean }) {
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
        <RunLine key={r.id || r.started} s={s} r={r} compact={compact} />
      ))}
    </ul>
  );
}

function RunLine({ s, r, compact }: { s: Schedule; r: ScheduleRun; compact: boolean }) {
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
      className={cn(
        "flex items-start gap-3 px-3.5 py-2.5",
        compact && "flex-col gap-1.5 px-2.5 py-2",
        openable && "cursor-pointer hover:bg-side",
      )}
    >
      <StatusTag r={r} />
      <div className={cn("flex min-w-0 flex-1 flex-col gap-0.5", compact && "w-full")}>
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
      {!compact && r.status === "running" && !r.stop && (
        <Button size="sm" onClick={() => void stopRun(s, r.id)}>
          <Square className="size-[13px]" />
          Stop
        </Button>
      )}
    </li>
  );
}
