import { ChevronRight, Folder, Home, Pin, Plus, Search, Star } from "lucide-react";
import { useState } from "react";
import { BotPicture } from "@/components/bots/BotPicture";
import { openBotDialog, BotMenu } from "@/components/pages/BotsPage";
import { openProjectDialog, ProjectMenu } from "@/components/pages/ProjectMenu";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { ResizeHandle } from "@/components/ui/resize-handle";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import type { Bot, Project, SessionRow } from "@/lib/types";
import { newChatIn, openBot, openSpacePrimary, plainProjects, showPage, toggleCollapsed, useApp } from "@/store/app";
import { usePanelWidth } from "@/store/panelWidth";
import { ChatRow, nestForks, SpacePrimaryRow } from "./Sidebar";
import { StatusMark } from "./SessionRow";

export type Roster = "spaces" | "bots";
const matches = (text: string, q: string) => text.toLowerCase().includes(q);

// A persistent list beside the main view, not a new rail or a second conversation system.
export function RosterSidebar({ kind }: { kind: Roster }) {
  const spaces = useApp((s) => s.projects);
  const bots = useApp((s) => s.bots);
  const page = useApp((s) => s.page);
  const chats = useApp((s) => s.chats);
  const filter = useApp((s) => s.projectFilter);
  const width = usePanelWidth((s) => s.widths.sessions);
  const [query, setQuery] = useState("");
  const q = query.trim().toLowerCase();
  const title = kind === "spaces" ? "Spaces" : "Bots";
  const add = kind === "spaces" ? () => openProjectDialog(null) : openBotDialog;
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
          onChange={(e) => setQuery(e.target.value)}
          aria-label={`Search ${title}`}
          placeholder={`Search ${title.toLowerCase()}`}
          className="min-w-0 flex-1 border-0 bg-transparent py-[5px] text-[13px] text-text outline-none"
        />
      </label>
      {kind === "spaces" && (
        <label className="mx-3.5 flex items-center gap-2 text-[11px] text-text-3">
          Show
          <select
            aria-label="Which Spaces"
            value={filter}
            onChange={(e) => useApp.setState({ projectFilter: e.target.value as typeof filter })}
            className="min-w-0 flex-1 rounded-sm border border-border bg-bg px-2 py-1 text-text"
          >
            <option value="active">Active</option>
            <option value="all">All</option>
            <option value="pinned">Pinned</option>
            <option value="archived">Archived</option>
          </select>
        </label>
      )}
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
        {kind === "spaces"
          ? plainProjects(spaces)
              .filter(
                (p) =>
                  filter === "all" ||
                  (filter === "archived" ? p.archived : !p.archived && (filter !== "pinned" || p.pinned)),
              )
              .filter(
                (p) => !q || matches(p.name, q) || chats.some((c) => c.project === p.id && matches(c.title || c.id, q)),
              )
              .map((p) => <SpaceRow key={p.id} project={p} query={q} />)
          : bots
              .filter((b) => !b.archived && (!q || matches(b.name, q) || matches(b.purpose, q)))
              .sort((a, b) => Number(!!b.primary) - Number(!!a.primary))
              .map((b) => <BotRow key={b.id} bot={b} />)}
        {kind === "spaces" && !spaces.some((p) => p.kind !== "bot") && (
          <p className="m-2 text-[12px] text-text-3">No Spaces yet.</p>
        )}
        {kind === "bots" && !bots.length && <p className="m-2 text-[12px] text-text-3">No bots yet.</p>}
      </nav>
    </aside>
  );
}

function SpaceRow({ project: p, query }: { project: Project; query: string }) {
  const selected = useApp(
    (s) => (!s.page && s.projectId === p.id) || (s.page?.kind === "project" && s.page.id === p.id),
  );
  const chats = useApp((s) => s.chats);
  const collapsed = useApp((s) => !!s.collapsed[`p:${p.id}`]);
  const [manualOpen, setManualOpen] = useState(false);
  const expanded = (selected ? !collapsed : manualOpen) || !!query;
  const [more, setMore] = useState(false);
  const rows = chats.filter(
    (c) =>
      c.project === p.id &&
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
        showPage({ kind: "project", id: p.id });
      }
    } else {
      // No local substitute for an unavailable remote Coordinator.
      toggleCollapsed(`p:${p.id}`, true);
      showPage({ kind: "project", id: p.id });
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
          onClick={() => (selected ? toggleCollapsed(`p:${p.id}`, !expanded) : setManualOpen(!manualOpen))}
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
        <ProjectMenu p={p} inSidebar />
      </div>
      {expanded && (
        <div className="flex flex-col gap-px">
          <SpacePrimaryRow p={p} visible={expanded} />
          {nested.slice(0, more || query ? undefined : 5).map(({ row, depth }) => (
            <ChatRow key={row.id} row={row} indent depth={depth} />
          ))}
          {!p.offline && (
            <button
              type="button"
              onClick={() => void newChatIn(p.id)}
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

function BotRow({ bot: b }: { bot: Bot }) {
  const selected = useApp((s) => (!s.page && s.projectId === b.id) || (s.page?.kind === "bot" && s.page.id === b.id));
  const row = useApp((s) => s.chats.find((c) => c.id === b.chat));
  return (
    <div
      className={cn(
        "group flex min-w-0 items-center gap-1 rounded-sm px-2 py-1.5 hover:bg-surface-2",
        selected && "bg-surface-2",
      )}
    >
      <button
        type="button"
        aria-label={`Open ${b.name}`}
        aria-current={selected || undefined}
        onClick={() => (b.offline ? showPage({ kind: "bot", id: b.id }) : void openBot(b.id).catch(() => {}))}
        className="flex min-w-0 flex-1 items-center gap-2 text-left"
        title={b.purpose}
      >
        <BotPicture name={b.name} picture={b.picture} dim={b.paused || b.offline} size="pick" />
        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="flex items-center gap-1">
            <span className="min-w-0 truncate text-[13px] font-medium">{b.name}</span>
            {b.primary && <Star aria-label="Primary bot" className="size-3 shrink-0 fill-current text-text-2" />}
          </span>
          <span className="truncate text-[10.5px] text-text-3">{b.purpose}</span>
        </span>
        {b.offline ? (
          <Tag>offline</Tag>
        ) : b.paused ? (
          <Tag>paused</Tag>
        ) : (
          b.chat && <StatusMark row={row ?? ({ id: b.chat } as SessionRow)} />
        )}
      </button>
      <BotMenu b={b} />
    </div>
  );
}
