import { ChevronRight, Ellipsis, GitFork, Plus, Search } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Menu, MenuCheck, MenuContent, MenuTrigger } from "@/components/ui/menu";
import { ResizeHandle } from "@/components/ui/resize-handle";
import { Tip } from "@/components/ui/tip";
import { Reveal } from "@/components/ui/reveal";
import { taskLabel, taskOutcomeDetail } from "@/lib/botTasks";
import { cn } from "@/lib/cn";
import type { SpaceRow, SessionRow } from "@/lib/types";
import { standaloneChats } from "@/lib/standaloneChats";
import { newChatInFolder, openSpacePrimary, renameRow, resume, toggleCollapsed, useApp } from "@/store/app";
import { useSched } from "@/store/schedules";
import { useSessionTasks } from "@/store/sessionThreads";
import { usePanelWidth } from "@/store/panelWidth";
import { ChatMenu, InlineName, StatusMark, useRowMenu } from "./SessionRow";

// A list of chats with each fork right under the chat it was forked from (when that one is in the list too), one level
// further in. A chat and its forks keep the place of the newest of them, so a new fork brings its family up.
export function nestForks(rows: SessionRow[]): { row: SessionRow; depth: number }[] {
  const byId = new Map(rows.map((r) => [r.id, r]));
  const kids = new Map<string, SessionRow[]>();
  const top = (r: SessionRow) => {
    let at = r;
    const seen = new Set([at.id]);
    while (at.forked_from && byId.has(at.forked_from) && !seen.has(at.forked_from)) {
      at = byId.get(at.forked_from)!;
      seen.add(at.id);
    }
    return at;
  };
  for (const r of rows) {
    if (r.forked_from && byId.has(r.forked_from) && top(r).id !== r.id) {
      const list = kids.get(r.forked_from) || [];
      list.push(r);
      kids.set(r.forked_from, list);
    }
  }
  const out: { row: SessionRow; depth: number }[] = [];
  const done = new Set<string>();
  const add = (r: SessionRow, depth: number) => {
    if (done.has(r.id)) return;
    done.add(r.id);
    out.push({ row: r, depth });
    for (const k of kids.get(r.id) || []) add(k, depth + 1);
  };
  for (const r of rows) add(top(r), 0);
  return out;
}
const has = (text: string | null | undefined, q: string) => (text || "").toLowerCase().includes(q);

// The global Chats list is exclusively standalone chats; workspace-owned sessions have their own rosters.
export function Sidebar() {
  const chats = useApp((s) => s.chats);
  const bots = useApp((s) => s.bots);
  const schedules = useSched((s) => s.list);
  const withArchived = useApp((s) => s.sidebarArchived);
  const [query, setQuery] = useState("");
  const width = usePanelWidth((s) => s.widths.sessions);
  const q = query.trim().toLowerCase();
  const all = standaloneChats(chats, bots, schedules).filter((c) => withArchived || !c.archived);
  const shown = all.filter((c) => !q || has(c.title || c.id, q));
  const pinned = shown.filter((c) => c.pinned);
  const loose = shown.filter((c) => !c.pinned);

  return (
    <aside
      aria-label="Chats list"
      className={cn(
        "appearance-pane relative flex h-full w-[272px] flex-col gap-2.5 border-r border-border bg-side pb-2",
        !width && "max-[860px]:w-[236px]",
      )}
      style={width ? { width } : undefined}
    >
      <ResizeHandle panel="sessions" edge="right" label="Resize the chats list" />
      <div className="flex h-10 shrink-0 select-none items-center gap-1 border-b border-border pl-[18px] pr-2">
        <h2 className="m-0 flex-1 truncate text-[13.5px] font-semibold">Chats</h2>
        <Tip label="New chat">
          <Button
            variant="ghost"
            size="icon"
            aria-label="New chat"
            className="p-[5px]"
            onClick={() => void newChatInFolder()}
          >
            <Plus />
          </Button>
        </Tip>
        <ViewMenu />
      </div>
      <label className="mx-3.5 flex items-center gap-1.5 rounded-sm border border-border bg-bg px-2 text-text-3 focus-within:border-text">
        <Search className="size-[14px] shrink-0" />
        <input
          type="search"
          value={query}
          placeholder="Search chats"
          aria-label="Search chats"
          spellCheck={false}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape" && query) {
              e.preventDefault();
              setQuery("");
            }
          }}
          className="min-w-0 flex-1 border-0 bg-transparent py-[5px] text-[13px] text-text outline-none"
        />
      </label>
      <nav aria-label="Chats" className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-2 pb-4">
        {!all.length && (
          <p className="m-0 px-2.5 py-1 text-[12.5px] text-text-3">Start a standalone chat with the + button.</p>
        )}
        {q && !!all.length && !shown.length && (
          <p className="m-0 px-2.5 py-1 text-[12.5px] text-text-3">Nothing matches.</p>
        )}
        {!!pinned.length && (
          <Group id="pinned" title="Pinned" forceOpen={!!q}>
            {nestForks(pinned).map(({ row, depth }) => (
              <ChatRow key={row.id} row={row} depth={depth} />
            ))}
          </Group>
        )}
        {!!loose.length && (
          <Group id="loose" title="Chats" forceOpen={!!q}>
            {nestForks(loose).map(({ row, depth }) => (
              <ChatRow key={row.id} row={row} depth={depth} />
            ))}
          </Group>
        )}
      </nav>
    </aside>
  );
}

function ViewMenu() {
  const withArchived = useApp((s) => s.sidebarArchived);
  return (
    <Menu>
      <Tip label="View">
        <MenuTrigger asChild>
          <Button variant="ghost" size="icon" aria-label="Sidebar view" className="-mr-1.5 p-[5px]">
            <Ellipsis />
          </Button>
        </MenuTrigger>
      </Tip>
      <MenuContent>
        <MenuCheck checked={withArchived} onSelect={() => useApp.setState({ sidebarArchived: !withArchived })}>
          Show archived chats
        </MenuCheck>
      </MenuContent>
    </Menu>
  );
}

// A heading that folds its rows away: Pinned, Other chats.
function Group({
  id,
  title,
  children,
  forceOpen,
  actions,
}: {
  id: string;
  title: ReactNode;
  children: ReactNode;
  forceOpen?: boolean;
  actions?: ReactNode;
}) {
  const shut = useApp((s) => !!s.collapsed[id]) && !forceOpen;
  return (
    <section className="flex flex-col">
      <Heading title={title} open={!shut} onToggle={() => toggleCollapsed(id)} actions={actions} />
      <Reveal open={!shut} className="flex flex-col gap-px">
        {children}
      </Reveal>
    </section>
  );
}

function Heading({
  title,
  open,
  onToggle,
  actions,
  className,
}: {
  title: ReactNode;
  open: boolean;
  onToggle: () => void;
  actions?: ReactNode;
  className?: string;
}) {
  return (
    <div className={cn("group/h flex items-center rounded-sm pr-1 hover:bg-surface-2/60", className)}>
      <button
        type="button"
        aria-expanded={open}
        onClick={onToggle}
        className="flex min-w-0 flex-1 items-center gap-1 py-[5px] pl-1.5 text-left text-[11px] font-semibold uppercase tracking-[.07em] text-text-3 hover:text-text-2"
      >
        <ChevronRight className={cn("size-3 shrink-0 transition-transform", open && "rotate-90")} />
        <span className="truncate">{title}</span>
      </button>
      {actions && (
        <span className="flex opacity-0 focus-within:opacity-100 group-hover/h:opacity-100 has-[[data-state=open]]:opacity-100">
          {actions}
        </span>
      )}
    </div>
  );
}

// The reserved primary is a distinct row, not a Bot or an ordinary conversation. The
// backend supplies its ID; no session is created or polled simply for displaying a Space.
export function SpacePrimaryRow({ p, visible }: { p: SpaceRow; visible: boolean }) {
  const row = useApp((s) => s.chats.find((c) => c.id === p.primary_session_id));
  const selected = useApp((s) => !s.page && !!p.primary_session_id && s.sessionId === p.primary_session_id);
  const active = useApp((s) => !s.page && s.spaceId === p.id);
  const [expanded, setExpanded] = useState(true);
  const [opening, setOpening] = useState(false);
  const id = p.primary_session_id;
  const tasks = useSessionTasks(visible && active && expanded && row && id ? id : null);
  // A remote Space remains usable as an ordinary project; don't substitute a local coordinator.
  if (!id && p.workdir.kind !== "ssh") return null;
  const unavailable = !id || !!p.offline;
  const open = async () => {
    if (!id || unavailable || opening) return;
    setOpening(true);
    try {
      await openSpacePrimary(p.id);
    } catch {
      // call() already reports the real backend error.
    } finally {
      setOpening(false);
    }
  };
  return (
    <div className="ml-5 flex min-w-0 flex-col border-l border-border pl-1">
      <div className={cn("flex min-w-0 items-center gap-1 rounded-sm pr-1", selected && "bg-surface-2")}>
        <button
          type="button"
          aria-label={expanded ? "Hide primary background tasks" : "Show primary background tasks"}
          aria-expanded={expanded}
          className="p-1 text-text-3 hover:text-text"
          onClick={() => setExpanded(!expanded)}
          disabled={!row || !id || unavailable}
        >
          <ChevronRight className={cn("size-3", expanded && row && "rotate-90")} />
        </button>
        <button
          type="button"
          aria-current={selected || undefined}
          aria-label={`Open primary conversation in ${p.name}`}
          disabled={unavailable || opening}
          title={
            unavailable
              ? "Coordinator is unavailable on this host. Ordinary conversations are unchanged."
              : "Open the stable Coordinator conversation"
          }
          onClick={() => void open()}
          className="flex min-w-0 flex-1 items-center gap-1.5 rounded-sm py-1.5 text-left text-[12px] text-text-2 hover:text-text disabled:opacity-60"
        >
          <span className="min-w-0 flex-1 truncate">Primary conversation</span>
          <span className="shrink-0 rounded-full border border-border px-1.5 text-[9px] leading-4 text-text-3">
            {unavailable ? "Unavailable" : "Coordinator"}
          </span>
          {row && <StatusMark row={row} />}
        </button>
      </div>
      {visible && active && expanded && tasks.tasks.length > 0 && (
        <div className="ml-3 flex flex-col border-l border-border pl-2">
          {tasks.tasks.map((task) => (
            <button
              key={task.id}
              type="button"
              title={taskOutcomeDetail(task) || task.last || task.title}
              className="flex min-w-0 items-center gap-1 rounded-sm px-1 py-1.5 text-left hover:bg-surface-2"
              onClick={() => void resume(task.id).catch(() => {})}
            >
              <span className="min-w-0 flex-1 truncate text-[11px] text-text-2">{task.title}</span>
              <span className="shrink-0 rounded-md border border-border px-1 text-[9px] text-text-3">
                {taskLabel(task)}
              </span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

// One chat: its name (or the label given) and its status mark; on hover the ⋯ menu takes the mark's place, to
// rename, pin, archive or delete it (a right-click on the row opens that menu too). A fork listed under its chat (`depth` > 0) sits further in, marked with a fork.
export function ChatRow({
  row,
  indent,
  label,
  depth = 0,
}: {
  row: SessionRow;
  indent?: boolean;
  label?: string;
  depth?: number;
}) {
  const open = useApp((s) => s.sessionId === row.id && !s.page);
  const renaming = useApp((s) => s.editing === `chat:${row.id}`);
  const title = row.title || row.id;
  const pad = (indent ? 46 : 10) + Math.min(depth, 3) * 14;
  const menu = useRowMenu();
  if (renaming)
    return (
      <div className="flex py-0.5 pr-1" style={{ paddingLeft: pad - 4 }}>
        <InlineName
          value={title}
          label={`New name for ${title}`}
          onDone={(v) => void (v === null ? useApp.setState({ editing: null }) : renameRow(row, v))}
        />
      </div>
    );
  return (
    <div
      role="button"
      tabIndex={0}
      title={`${title}${row.archived ? " (archived)" : ""}${depth ? "\nA fork of the chat above it" : ""}`}
      aria-current={open || undefined}
      onClick={() => void resume(row.id)}
      onContextMenu={menu.onContextMenu}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          void resume(row.id);
        }
      }}
      className={cn(
        "group/c relative flex cursor-pointer items-center gap-1.5 rounded-sm py-[5px] pr-8 text-[13px] text-text-2 hover:bg-surface-2 hover:text-text",
        open &&
          "bg-surface-2 font-medium text-text before:absolute before:inset-y-1.5 before:left-0 before:w-0.5 before:rounded-sm before:bg-accent",
        row.archived && "text-text-3",
      )}
      style={{ paddingLeft: pad }}
    >
      {depth > 0 && <GitFork aria-label="Fork" className="size-[12px] shrink-0 text-text-3" />}
      <span className="min-w-0 flex-1 truncate">{label || title}</span>
      <StatusMark
        row={row}
        className="absolute right-1 top-1/2 -translate-y-1/2 group-hover/c:opacity-0 group-has-[[data-actions]:focus-within]/c:opacity-0 group-has-[[data-state=open]]/c:opacity-0"
      />
      <span
        data-actions
        className="absolute right-1 top-1/2 flex -translate-y-1/2 opacity-0 focus-within:opacity-100 group-hover/c:opacity-100 has-[[data-state=open]]:opacity-100"
      >
        <ChatMenu row={row} open={menu.open} onOpenChange={menu.onOpenChange} />
      </span>
    </div>
  );
}
