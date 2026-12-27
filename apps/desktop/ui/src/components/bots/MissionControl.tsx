import { Activity, CircleAlert, Clock, LayoutGrid } from "lucide-react";
import { useEffect, useState } from "react";
import { BotPicture } from "@/components/bots/BotPicture";
import { taskStand } from "@/lib/botTasks";
import { agoWords } from "@/lib/format";
import { missionControl, overviewLine, statusLabel, type Snapshots } from "@/lib/missionControl";
import { invoke } from "@/lib/transport";
import type { Bot, SessionThreads, ThreadInfo } from "@/lib/types";
import { openBot, resume } from "@/store/app";
import { SearchBox } from "@/components/pages/common";

// Read the same session_threads snapshots as BotTasks. Bounded batches and a delay after each sweep
// prevent overlapping polling rounds. Retain last known data on failures and explicitly mark it stale.
function useTaskSnapshots(bots: Bot[]): Snapshots {
  const [snapshots, setSnapshots] = useState<Snapshots>({});
  const key = JSON.stringify(bots.map((b) => [b.id, b.chat || null]));
  useEffect(() => {
    const targets = JSON.parse(key) as [string, string | null][];
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    async function sweep() {
      for (let i = 0; i < targets.length && live; i += 6) {
        const batch = await Promise.all(
          targets.slice(i, i + 6).map(async ([id, chat]) => {
            try {
              const tasks = chat ? (await invoke<SessionThreads>("session_threads", { id: chat })).threads : [];
              return { id, chat, tasks };
            } catch {
              return { id, chat, tasks: null };
            }
          }),
        );
        if (!live) return;
        const checkedAt = Date.now() / 1000;
        setSnapshots((old) => {
          const next = { ...old };
          for (const { id, chat, tasks } of batch) {
            next[id] = tasks
              ? { chat, tasks, checkedAt }
              : { ...(old[id]?.chat === chat ? old[id] : { chat, tasks: [] }), error: true };
          }
          return next;
        });
      }
      if (live) timer = setTimeout(() => void sweep(), 3000);
    }
    void sweep();
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [key]);
  return snapshots;
}

function TaskPreview({ b, t, stale }: { b?: Bot; t: ThreadInfo; stale?: boolean }) {
  const stand = taskStand(t);
  const line = overviewLine(t);
  return (
    <button
      type="button"
      onClick={() => void resume(t.id).catch(() => {})}
      className="flex w-full min-w-0 flex-col gap-1 rounded-lg p-2 text-left hover:bg-surface-2 focus-visible:outline focus-visible:outline-text"
    >
      <span className="flex min-w-0 items-center gap-2 text-[12px] text-text-3">
        {b && <span className="truncate">{b.name} · </span>}
        <span className="shrink-0">{statusLabel[stand]}</span>
        <span className="ml-auto shrink-0">{agoWords(t.updated)}</span>
      </span>
      <span className="truncate text-[13px] font-medium text-text">{t.title || t.id}</span>
      {line && <span className="line-clamp-2 text-[12px] text-text-2">{line}</span>}
      {stale && <span className="text-[11px] text-text-3">Last known state</span>}
    </button>
  );
}

export function MissionControl({ bots }: { bots: Bot[] }) {
  const snapshots = useTaskSnapshots(bots);
  const [query, setQuery] = useState("");
  const q = query.toLowerCase().trim();
  const { cards, rows, attention, working, unavailable } = missionControl(bots, snapshots);
  const loading = cards.filter(({ snapshot }) => !snapshot).length;
  const matches = (b: Bot) => !q || `${b.name} ${b.purpose}`.toLowerCase().includes(q);
  const shown = cards.filter(({ bot }) => matches(bot));
  const panel = "min-w-0 rounded-xl border border-border bg-surface p-3";
  const summary = [
    ["Bots", bots.length],
    ["Working tasks", working],
    ["Need attention (last known)", attention.length],
    ["Unavailable bots", unavailable],
  ] as const;
  return (
    <div className="flex min-w-0 flex-col gap-4">
      <p className="m-0 text-[13px] text-text-2">
        Existing bot task activity. Updates approximately every 3 seconds when available; recent activity shows each
        task's latest snapshot, not a shared chat or event history. {loading > 0 && `Loading ${loading} bot snapshots.`}
      </p>
      <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
        {summary.map(([label, count]) => (
          <div key={label} className={panel}>
            <p className="m-0 text-[12px] text-text-3">{label}</p>
            <p className="mb-0 mt-1 text-[24px] font-semibold tabular-nums text-text">{count}</p>
          </div>
        ))}
      </div>
      <SearchBox value={query} onChange={setQuery} label="Filter activity by bot" />
      <div className="grid min-w-0 gap-3 xl:grid-cols-[minmax(0,1fr)_minmax(260px,320px)]">
        <section
          aria-label="Bot activity"
          className="grid content-start grid-cols-[repeat(auto-fit,minmax(min(220px,100%),1fr))] gap-3"
        >
          {shown.map(({ bot, tasks, counts, snapshot }) => (
            <article key={bot.id} className={panel}>
              <button
                type="button"
                onClick={() => void openBot(bot.id).catch(() => {})}
                className="flex w-full min-w-0 items-center gap-2 rounded-lg text-left focus-visible:outline focus-visible:outline-text"
              >
                <BotPicture name={bot.name} picture={bot.picture} dim={bot.paused || bot.offline} />
                <span className="min-w-0 flex-1">
                  <span className="block truncate font-semibold text-text">{bot.name}</span>
                  <span className="block truncate text-[12px] text-text-3">
                    {bot.workdir.kind === "ssh" ? bot.workdir.host : "This computer"}
                  </span>
                </span>
              </button>
              <p className="my-3 line-clamp-2 text-[12px] text-text-2">{bot.purpose}</p>
              <div className="flex flex-wrap gap-1.5 border-y border-border py-2 text-[11px] text-text-2">
                <span>{counts.working} working</span>
                <span>·</span>
                <span>{counts.waiting} waiting</span>
                <span>·</span>
                <span>{counts.done} review</span>
                <span>·</span>
                <span>{counts.complete} complete</span>
                {!!counts.failed && <span>· {counts.failed} failed</span>}
              </div>
              <p className="mb-1 mt-2 text-[11px] text-text-3">
                {bot.offline
                  ? "Offline · last known tasks"
                  : snapshot?.error
                    ? "Unavailable · last known tasks"
                    : !snapshot
                      ? "Loading tasks…"
                      : snapshot.checkedAt
                        ? `Checked ${agoWords(snapshot.checkedAt)}`
                        : "No snapshot yet"}
                {bot.paused && " · Routines paused"}
              </p>
              {tasks.slice(0, 3).map((t) => (
                <TaskPreview key={t.id} t={t} stale={bot.offline || snapshot?.error} />
              ))}
              {snapshot && !snapshot.error && !tasks.length && !bot.offline && (
                <p className="m-0 py-2 text-[12px] text-text-3">No tasks yet.</p>
              )}
            </article>
          ))}
          {!shown.length && (
            <div className={panel}>
              <LayoutGrid className="size-5 text-text-3" />
              <p className="text-text-3">{q ? "No bots match." : "Create a bot to see its activity."}</p>
            </div>
          )}
        </section>
        <aside className="flex min-w-0 flex-col gap-3">
          <section className={panel} aria-label="Needs attention">
            <h2 className="m-0 flex items-center gap-2 text-[14px] font-semibold">
              <CircleAlert className="size-4 text-unseen" />
              Needs attention
            </h2>
            {attention.filter(({ bot }) => matches(bot)).length === 0 && (
              <p className="mb-0 text-[12px] text-text-3">No reported items needing attention.</p>
            )}
            <div className="mt-2 flex flex-col divide-y divide-border">
              {attention
                .filter(({ bot }) => matches(bot))
                .map(({ bot, task, stale }) => (
                  <TaskPreview key={`${bot.id}:${task.id}`} b={bot} t={task} stale={stale} />
                ))}
            </div>
          </section>
          <section className={panel} aria-label="Recent task updates">
            <h2 className="m-0 flex items-center gap-2 text-[14px] font-semibold">
              <Activity className="size-4 text-text-3" />
              Recent task updates
            </h2>
            <p className="mt-1 mb-2 flex items-center gap-1 text-[11px] text-text-3">
              <Clock className="size-3" />
              Latest recorded state per task
            </p>
            <div className="flex flex-col divide-y divide-border">
              {rows
                .filter(({ bot }) => matches(bot))
                .slice(0, 15)
                .map(({ bot, task, stale }) => (
                  <TaskPreview key={`${bot.id}:${task.id}`} b={bot} t={task} stale={stale} />
                ))}
            </div>
            {!rows.some(({ bot }) => matches(bot)) && (
              <p className="mb-0 text-[12px] text-text-3">No task updates yet.</p>
            )}
          </section>
        </aside>
      </div>
    </div>
  );
}
