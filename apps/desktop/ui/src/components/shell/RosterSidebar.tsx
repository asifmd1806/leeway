import { ChevronRight, CircleOff, Folder, Hand, Home, LoaderCircle, Pause, Pin, Plus, Search } from "lucide-react";
import { useState } from "react";
import { VoiceCallAction } from "@/components/talk/VoiceCallButton";
import { BotPicture } from "@/components/bots/BotPicture";
import { openBotDialog, BotMenu } from "@/components/pages/BotsPage";
import { openSpaceDialog, SpaceMenu } from "@/components/pages/ProjectMenu";
import { useOverviewSessions } from "@/components/pages/RosterOverviews";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { ResizeHandle } from "@/components/ui/resize-handle";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import type { Bot, SpaceRow as SpaceRecord } from "@/lib/types";
import { newChatInSpace, openBot, openSpacePrimary, showPage, toggleCollapsed, useApp } from "@/store/app";
import { botRosterStatus } from "@/lib/botRosterStatus";
import { usePanelWidth } from "@/store/panelWidth";
import { ChatRow, nestForks, SpacePrimaryRow } from "./Sidebar";
import { useRowMenu } from "./SessionRow";
import { useSched } from "@/store/schedules";
import { useVoiceReady } from "@/store/talk";
import { useThreads } from "@/store/threads";

export type Roster = "spaces" | "bots";
const matches = (text: string, q: string) => text.toLowerCase().includes(q);

// A persistent list beside the main view, not a new rail or a second conversation system.
export function RosterSidebar({ kind }: { kind: Roster }) {
  const spaces = useApp((s) => s.spaces);
  const bots = useApp((s) => s.bots);
  const page = useApp((s) => s.page);
  const chats = useApp((s) => s.chats);
  const width = usePanelWidth((s) => s.widths.sessions);
  const [query, setQuery] = useState("");
  const [archiveOpen, setArchiveOpen] = useState(false);
  const q = query.trim().toLowerCase();
  const matchingSpaces = spaces.filter(
    (p) =>
      !q || matches(p.name, q) || chats.some((c) => c.space === p.id && !c.schedule && matches(c.title || c.id, q)),
  );
  const archivedSpaces = matchingSpaces.filter((p) => p.archived);
  const title = kind === "spaces" ? "Spaces" : "Bots";
  const add = kind === "spaces" ? () => openSpaceDialog(null) : openBotDialog;
  const overview = page?.kind === (kind === "spaces" ? "all" : "bots");
  return (
    <aside
      aria-label={`${title} list`}
      className={cn(
        "appearance-pane relative flex h-full w-[272px] flex-col gap-2.5 border-r border-border bg-side pb-2",
        !width && "max-[860px]:w-[236px]",
      )}
      style={width ? { width } : undefined}
    >
      <ResizeHandle panel="sessions" edge="right" label={`Resize the ${title} list`} />
      <div className="flex h-10 shrink-0 items-center gap-1 border-b border-border pl-[18px] pr-2">
        <h2 className="m-0 flex-1 truncate text-[13.5px] font-semibold">{title}</h2>
        <Tip label={kind === "spaces" ? "New Space" : "New bot"}>
          <Button variant="ghost" size="icon" aria-label={kind === "spaces" ? "New Space" : "New bot"} onClick={add}>
            <Plus />
          </Button>
        </Tip>
      </div>
      <label className="mx-3.5 flex items-center gap-1.5 rounded-sm border border-border bg-bg px-2 text-text-3 focus-within:border-text">
        <Search className="size-[14px] shrink-0" />
        <input
          type="search"
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setArchiveOpen(!!e.target.value.trim());
          }}
          aria-label={`Search ${title}`}
          placeholder={`Search ${title.toLowerCase()}`}
          className="min-w-0 flex-1 border-0 bg-transparent py-[5px] text-[13px] text-text outline-none"
        />
      </label>
      <nav aria-label={title} className="flex min-h-0 flex-1 flex-col gap-px overflow-y-auto px-2 pb-4">
        <button
          type="button"
          aria-current={overview || undefined}
          onClick={() => showPage({ kind: kind === "spaces" ? "all" : "bots" })}
          className={cn(
            "mb-2 flex items-center gap-2 rounded-sm px-2.5 py-2 text-left text-[13px] font-medium hover:bg-surface-2",
            overview && "bg-surface-2",
          )}
        >
          <Home className="size-[15px] text-text-2" />
          Overview
        </button>
        {kind === "spaces" ? (
          matchingSpaces.filter((p) => !p.archived).map((p) => <SpaceRow key={p.id} project={p} query={q} />)
        ) : (
          <BotRows bots={bots} query={q} />
        )}
        {kind === "spaces" && !!archivedSpaces.length && (
          <div className="mt-2 flex flex-col gap-px">
            <button
              type="button"
              aria-expanded={archiveOpen}
              onClick={() => setArchiveOpen(!archiveOpen)}
              className="flex items-center gap-1 rounded-sm px-2 py-1.5 text-left text-[12px] font-medium text-text-3 hover:bg-surface-2 hover:text-text"
            >
              <ChevronRight className={cn("size-3", archiveOpen && "rotate-90")} />
              Archived
            </button>
            {archiveOpen && archivedSpaces.map((p) => <SpaceRow key={p.id} project={p} query={q} />)}
          </div>
        )}
        {kind === "spaces" && !spaces.length && <p className="m-2 text-[12px] text-text-3">No Spaces yet.</p>}
        {kind === "bots" && !bots.length && <p className="m-2 text-[12px] text-text-3">No bots yet.</p>}
      </nav>
    </aside>
  );
}

function SpaceRow({ project: p, query }: { project: SpaceRecord; query: string }) {
  const selected = useApp((s) => (!s.page && s.spaceId === p.id) || (s.page?.kind === "space" && s.page.id === p.id));
  const chats = useApp((s) => s.chats);
  const collapsed = useApp((s) => !!s.collapsed[`space:${p.id}`]);
  const [manualOpen, setManualOpen] = useState(false);
  const expanded = (selected ? !collapsed : manualOpen) || !!query;
  const [more, setMore] = useState(false);
  const rows = chats.filter(
    (c) =>
      c.space === p.id &&
      c.id !== p.primary_session_id &&
      !c.schedule &&
      !c.archived &&
      (!query || matches(p.name, query) || matches(c.title || c.id, query)),
  );
  const nested = nestForks(rows);
  const open = async () => {
    if (p.primary_session_id && !p.offline && p.workdir.kind === "local") {
      try {
        await openSpacePrimary(p.id);
      } catch {
        showPage({ kind: "space", id: p.id });
      }
    } else {
      // No local substitute for an unavailable remote Coordinator.
      toggleCollapsed(`space:${p.id}`, true);
      showPage({ kind: "space", id: p.id });
    }
  };
  return (
    <div className="flex min-w-0 flex-col">
      <div
        className={cn(
          "group flex min-w-0 items-center gap-1 rounded-sm py-1 pl-1 pr-1 hover:bg-surface-2",
          selected && "bg-surface-2",
        )}
      >
        <button
          type="button"
          aria-label={`${expanded ? "Hide" : "Show"} conversations in ${p.name}`}
          aria-expanded={expanded}
          onClick={() => (selected ? toggleCollapsed(`space:${p.id}`, !expanded) : setManualOpen(!manualOpen))}
          className="shrink-0 p-1 text-text-3 hover:text-text"
        >
          <ChevronRight className={cn("size-3", expanded && "rotate-90")} />
        </button>
        <button
          type="button"
          aria-current={selected || undefined}
          aria-label={`Open ${p.name}`}
          className="flex min-w-0 flex-1 items-center gap-2 py-1 text-left text-[13px]"
          onClick={() => void open()}
        >
          <Folder className="size-4 shrink-0 text-text-2" />
          <span className="min-w-0 flex-1 truncate font-medium">{p.name}</span>
          {p.pinned && <Pin aria-label="Pinned" className="size-3 shrink-0 text-text-3" />}
          {p.offline && <Tag>offline</Tag>}
          {p.archived && <Tag>archived</Tag>}
        </button>
        <SpaceMenu p={p} inSidebar />
      </div>
      {expanded && (
        <div className="flex flex-col gap-px">
          <SpacePrimaryRow p={p} />
          {nested.slice(0, more || query ? undefined : 5).map(({ row, depth }) => (
            <ChatRow key={row.id} row={row} indent depth={depth} />
          ))}
          {!p.offline && p.workdir.kind === "local" && (
            <button
              type="button"
              onClick={() => void newChatInSpace(p.id)}
              className="py-1 pl-[46px] pr-2 text-left text-[12px] text-text-3 hover:text-text"
            >
              ＋ New conversation
            </button>
          )}
          {nested.length > 5 && !query && (
            <button
              type="button"
              onClick={() => setMore(!more)}
              className="py-1 pl-[46px] text-left text-[12px] text-text-3 hover:text-text"
            >
              {more ? "Show fewer" : `Show ${nested.length - 5} more`}
            </button>
          )}
        </div>
      )}
    </div>
  );
}

// One shared inventory read (also used by the overview), not a request or voice capability probe per bot.
function BotRows({ bots, query }: { bots: Bot[]; query: string }) {
  const { result } = useOverviewSessions();
  const chats = useApp((s) => s.chats);
  const running = useApp((s) => s.running);
  const busy = useApp((s) => (s.busy ? s.sessionId : null));
  const open = useApp((s) => (s.page ? null : s.sessionId));
  const waiting = useThreads((s) => s.waiting);
  const schedules = useSched((s) => s.list);
  const voiceReady = useVoiceReady();
  // The ordinary sidebar list can contain newer main-chat status/seen information than the task snapshot.
  const sessions = new Map((result ?? []).map((row) => [row.id, row]));
  for (const row of chats) sessions.set(row.id, row);
  const rows = [...sessions.values()];
  return bots
    .filter((b) => !b.archived && (!query || matches(b.name, query) || matches(b.purpose, query)))
    .sort((a, b) => Number(!!b.primary) - Number(!!a.primary))
    .map((bot) => (
      <BotRow
        key={bot.id}
        bot={bot}
        status={botRosterStatus(bot, rows, running, waiting, schedules, busy, open)}
        canCall={voiceReady && bot.workdir.kind === "local" && !bot.offline}
      />
    ));
}

type BotStatus = ReturnType<typeof botRosterStatus>;

function BotRow({ bot: b, status, canCall }: { bot: Bot; status: BotStatus; canCall: boolean }) {
  const selected = useApp((s) => (!s.page && s.projectId === b.id) || (s.page?.kind === "bot" && s.page.id === b.id));
  const menu = useRowMenu();
  const label =
    status === "waiting"
      ? "Waiting on you"
      : status === "running"
        ? "Running"
        : status === "paused"
          ? "Routines paused"
          : status === "offline"
            ? "Offline"
            : status === "unseen"
              ? "New since you last looked"
              : "";
  return (
    <div
      data-bot-row={b.id}
      onContextMenu={menu.onContextMenu}
      className={cn(
        "group flex min-w-0 items-center gap-1 rounded-sm px-2 py-1 hover:bg-surface-2",
        selected && "bg-surface-2",
      )}
    >
      <button
        type="button"
        aria-label={`Open ${b.name}`}
        aria-current={selected || undefined}
        onClick={() => (b.offline ? showPage({ kind: "bot", id: b.id }) : void openBot(b.id).catch(() => {}))}
        className="flex min-w-0 flex-1 items-center gap-2 rounded-sm text-left"
        title={label ? `${b.name} · ${label}` : b.name}
      >
        <BotPicture name={b.name} picture={b.picture} dim={b.paused || b.offline} size="pick" />
        <span className="min-w-0 flex-1 truncate text-[13px] font-medium">{b.name}</span>
      </button>
      {/* The status and the two separate actions share a fixed slot, so names never jump on hover. Keyboard
          users can tab to each action (focus reveals the slot); an open portal menu keeps its trigger visible. */}
      <div className="relative flex h-8 w-[58px] shrink-0 items-center justify-end">
        {status && (
          <span
            role="img"
            aria-label={label}
            title={label}
            className={cn(
              "flex size-7 items-center justify-center text-text-3 group-hover:opacity-0 group-focus-within:opacity-0",
              menu.open && "opacity-0",
            )}
          >
            {status === "waiting" ? (
              <Hand className="size-[14px] text-text" />
            ) : status === "running" ? (
              <LoaderCircle className="size-[14px] animate-spin motion-reduce:animate-none" />
            ) : status === "paused" ? (
              <Pause className="size-[14px]" />
            ) : status === "offline" ? (
              <CircleOff className="size-[14px]" />
            ) : (
              <span className="size-[7px] rounded-full bg-unseen" />
            )}
          </span>
        )}
        <div
          data-bot-actions
          className={cn(
            "absolute inset-0 flex items-center justify-end gap-0.5",
            menu.open
              ? "opacity-100"
              : "pointer-events-none opacity-0 group-hover:pointer-events-auto group-hover:opacity-100 group-focus-within:pointer-events-auto group-focus-within:opacity-100",
          )}
        >
          {canCall && <VoiceCallAction bot={b.id} name={b.name} className="size-7 p-1 [&_svg]:size-[14px]" />}
          <BotMenu
            b={b}
            open={menu.open}
            onOpenChange={menu.onOpenChange}
            className="m-0 size-7 p-1 [&_svg]:size-[15px]"
          />
        </div>
      </div>
    </div>
  );
}
