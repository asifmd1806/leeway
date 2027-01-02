import { useEffect, useState } from "react";
import { AlertCircle, CalendarClock, ChevronRight, MessageSquare, Play } from "lucide-react";
import { BotPicture } from "@/components/bots/BotPicture";
import { Button } from "@/components/ui/button";
import { ownsBotWait } from "@/lib/botRosterStatus";
import { ago } from "@/lib/format";
import { invoke } from "@/lib/transport";
import type { Bot, SessionRow, WaitingItem } from "@/lib/types";
import { openSpacePrimary, resume, showPage, useApp } from "@/store/app";
import { nextLabel, useSched } from "@/store/schedules";
import { openWaiting, useThreads } from "@/store/threads";

const Empty = ({ children }: { children: string }) => (
  <p className="m-0 rounded-md border border-border p-4 text-[13px] text-text-3">{children}</p>
);
const Heading = ({ children }: { children: string }) => (
  <h2 className="m-0 mb-2 text-[15px] font-semibold">{children}</h2>
);
const Row = ({
  title,
  detail,
  onClick,
  icon,
}: {
  title: string;
  detail: string;
  onClick: () => void;
  icon?: React.ReactNode;
}) => (
  <button
    type="button"
    onClick={onClick}
    className="flex w-full items-center gap-3 border-b border-border px-3 py-2.5 text-left last:border-b-0 hover:bg-surface-2"
  >
    {icon}
    <span className="min-w-0 flex-1">
      <span className="block truncate text-[13px] font-medium">{title}</span>
      <span className="mt-0.5 block truncate text-[11.5px] text-text-3">{detail}</span>
    </span>
    <ChevronRight className="size-4 shrink-0 text-text-3" />
  </button>
);

// The overview needs thread rows too; the ordinary conversation list intentionally excludes them.
// One bounded existing list operation on mount / running or waiting ID changes (not a poll per bot).
const pendingOverview = new Map<string, Promise<SessionRow[]>>();

// The overview and roster may mount in the same render. Coalesce the identical in-flight read.
function overviewSessions(key: string) {
  const existing = pendingOverview.get(key);
  if (existing) return existing;
  const request = invoke<SessionRow[]>("list_sessions", {
    include_threads: true,
    include_archived: false,
    limit: 5000,
  }).finally(() => pendingOverview.delete(key));
  pendingOverview.set(key, request);
  return request;
}

export function useOverviewSessions() {
  const running = useApp((s) => s.running);
  const waiting = useThreads((s) => s.waiting);
  const changed = [...running, ...waiting.map((w) => w.session)].sort().join("\n");
  const [result, setResult] = useState<SessionRow[] | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let live = true;
    overviewSessions(changed)
      .then((rows) => {
        if (live) {
          setResult(rows);
          setFailed(false);
        }
      })
      .catch(() => {
        if (live) {
          setResult(null);
          setFailed(true);
        }
      });
    return () => {
      live = false;
    };
  }, [changed]);
  return { result, failed };
}

function WaitingRows({ items, names }: { items: WaitingItem[]; names: (w: WaitingItem) => string }) {
  return items.length ? (
    <div className="overflow-hidden rounded-md border border-border bg-surface">
      {items.map((w) => (
        <Row
          key={`${w.kind}:${w.session}:${w.schedule_id}:${w.since}`}
          title={w.title || w.schedule || w.tool || "Needs attention"}
          detail={`${names(w)} · ${w.kind === "approval" ? "Approval required" : w.kind === "question" ? "Question" : w.kind === "failed" ? "Failed run" : "Ready for review"}`}
          icon={<AlertCircle className="size-4 shrink-0 text-text-2" />}
          onClick={() => openWaiting(w)}
        />
      ))}
    </div>
  ) : (
    <Empty>Nothing waiting for you.</Empty>
  );
}

const ownerOf = (
  w: WaitingItem,
  rows: SessionRow[],
  bots: Bot[],
  schedules: ReturnType<typeof useSched.getState>["list"],
) => bots.find((b) => ownsBotWait(b, w, rows, schedules));

export function BotOverview() {
  const bots = useApp((s) => s.bots);
  const schedules = useSched((s) => s.list);
  const loaded = useSched((s) => s.loaded);
  const running = useApp((s) => s.running);
  const chats = useApp((s) => s.chats);
  const waiting = useThreads((s) => s.waiting);
  const { result, failed } = useOverviewSessions();
  const rows = result ?? chats;
  const live = bots.filter((b) => !b.archived);
  const botNames = new Map(live.map((b) => [b.id, b]));
  const upcoming = schedules
    .filter(
      (s) =>
        !!s.bot &&
        botNames.has(s.bot) &&
        !botNames.get(s.bot)?.paused &&
        !botNames.get(s.bot)?.offline &&
        !!s.next_run &&
        !s.paused &&
        !s.ended,
    )
    .sort((a, b) => (a.next_run ?? 0) - (b.next_run ?? 0))
    .slice(0, 8);
  const active = rows
    .filter(
      (r) =>
        !!r.project &&
        botNames.has(r.project) &&
        !botNames.get(r.project)?.offline &&
        (running.includes(r.id) || r.running) &&
        !waiting.some((w) => w.session === r.id && (w.kind === "approval" || w.kind === "question")) &&
        !r.archived,
    )
    .sort((a, b) => b.updated - a.updated)
    .slice(0, 12);
  const attention = waiting.filter((w) => !!ownerOf(w, rows, live, schedules));
  return (
    <div className="flex min-w-0 flex-col gap-5">
      <p className="m-0 text-[13px] text-text-2">Independent bots and their scheduled and current work.</p>
      <section aria-label="Things waiting for me">
        <Heading>Things waiting for me</Heading>
        <WaitingRows items={attention} names={(w) => ownerOf(w, rows, live, schedules)?.name || "Bot"} />
      </section>
      <div className="grid grid-cols-1 gap-5 min-[1050px]:grid-cols-[minmax(0,1.2fr)_minmax(0,1fr)]">
        <section aria-label="Upcoming bot routines">
          <div className="mb-2 flex items-center justify-between">
            <h2 className="m-0 text-[15px] font-semibold">Upcoming bot routines</h2>
            <Button variant="ghost" size="act" onClick={() => showPage({ kind: "scheduled" })}>
              Scheduled
            </Button>
          </div>
          {upcoming.length ? (
            <div className="overflow-hidden rounded-md border border-border bg-surface">
              {upcoming.map((s) => (
                <Row
                  key={s.id}
                  title={s.name}
                  detail={`${botNames.get(s.bot!)?.name} · ${nextLabel(s) || "Scheduled"}`}
                  icon={<CalendarClock className="size-4 shrink-0 text-text-2" />}
                  onClick={() => showPage({ kind: "schedule", id: s.id })}
                />
              ))}
            </div>
          ) : (
            <Empty>{loaded ? "No upcoming enabled bot routines." : "Loading routines…"}</Empty>
          )}
        </section>
        <section aria-label="Current work">
          <Heading>Current work</Heading>
          {active.length ? (
            <div className="overflow-hidden rounded-md border border-border bg-surface">
              {active.map((r) => {
                const bot = botNames.get(r.project!)!;
                return (
                  <Row
                    key={r.id}
                    title={r.title || r.id}
                    detail={`${bot.name} · Working`}
                    icon={<BotPicture name={bot.name} picture={bot.picture} size="sm" />}
                    onClick={() => void resume(r.id).catch(() => {})}
                  />
                );
              })}
            </div>
          ) : (
            <Empty>
              {failed
                ? "Current tasks could not be listed."
                : result
                  ? "No running bot sessions."
                  : "Loading current work…"}
            </Empty>
          )}
          {live.some((b) => b.offline) && (
            <p className="mb-0 text-[11px] text-text-3">Offline bot hosts are not included in current work.</p>
          )}
        </section>
      </div>
    </div>
  );
}

export function SpaceOverview() {
  const allSpaces = useApp((s) => s.spaces);
  const chats = useApp((s) => s.chats);
  const waiting = useThreads((s) => s.waiting);
  const { result } = useOverviewSessions();
  const spaces = allSpaces.filter((p) => !p.archived);
  const map = new Map(spaces.map((p) => [p.id, p]));
  const rows = result ?? chats;
  const schedules = useSched((s) => s.list);
  const owner = (w: WaitingItem) =>
    map.get(rows.find((r) => r.id === w.session || r.id === w.thread_of?.id)?.space || "") ||
    spaces.find(
      (p) => !!p.primary_session_id && (p.primary_session_id === w.thread_of?.id || p.primary_session_id === w.session),
    ) ||
    map.get(schedules.find((s) => s.id === w.schedule_id)?.space || "");
  const recent = chats
    .filter((r) => !!r.space && map.has(r.space) && !r.archived && !r.schedule && !map.get(r.space)?.offline)
    .sort((a, b) => b.updated - a.updated)
    .slice(0, 8);
  return (
    <div className="flex min-w-0 flex-col gap-5">
      <p className="m-0 text-[13px] text-text-2">
        Choose a Space from the list to continue its Primary conversation, or pick up recent work.
      </p>
      <section aria-label="Things waiting for me">
        <Heading>Things waiting for me</Heading>
        <WaitingRows items={waiting.filter((w) => !!owner(w))} names={(w) => owner(w)?.name || "Space"} />
      </section>
      <section aria-label="Recent conversations">
        <Heading>Recent conversations</Heading>
        {recent.length ? (
          <div className="overflow-hidden rounded-md border border-border bg-surface">
            {recent.map((r) => {
              const p = map.get(r.space!)!;
              const primary = r.id === p.primary_session_id;
              return (
                <Row
                  key={r.id}
                  title={primary ? "Primary conversation" : r.title || r.id}
                  detail={`${p.name} · ${ago(r.updated)}`}
                  icon={
                    primary ? <Play className="size-4 text-text-2" /> : <MessageSquare className="size-4 text-text-2" />
                  }
                  onClick={() => void (primary ? openSpacePrimary(p.id) : resume(r.id)).catch(() => {})}
                />
              );
            })}
          </div>
        ) : (
          <Empty>No recent Space conversations.</Empty>
        )}
      </section>
    </div>
  );
}
