import {
  DndContext,
  DragOverlay,
  PointerSensor,
  useDraggable,
  useDroppable,
  useSensor,
  useSensors,
  type DragEndEvent,
  type DragStartEvent,
} from "@dnd-kit/core";
import {
  ArrowDown,
  ArrowUp,
  Bot,
  CalendarClock,
  ChevronRight,
  Ellipsis,
  Folder,
  FolderKanban,
  FolderPlus,
  GitFork,
  Layers,
  ListChecks,
  Pause,
  Pencil,
  Play,
  Plus,
  Search,
  Settings,
  Trash2,
} from "lucide-react";
import { useState, type ReactNode } from "react";
import { BotPicture } from "@/components/bots/BotPicture";
import { openBotDialog } from "@/components/pages/BotsPage";
import { openProjectDialog, ProjectMenu } from "@/components/pages/ProjectMenu";
import { Button } from "@/components/ui/button";
import { Menu, MenuCheck, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { ResizeHandle } from "@/components/ui/resize-handle";
import { Tip } from "@/components/ui/tip";
import { Reveal } from "@/components/ui/reveal";
import { cn } from "@/lib/cn";
import { runTime } from "@/lib/format";
import type { Bot as BotRowType, Project, Schedule, Section, SessionRow } from "@/lib/types";
import {
  moveSection,
  newChatIn,
  newChatInFolder,
  openSpacePrimary,
  openBot,
  removeSection,
  renameRow,
  renameSection,
  resume,
  setProjectSection,
  showPage,
  toggleCollapsed,
  useApp,
} from "@/store/app";
import {
  nextLabel,
  openScheduleDialog,
  repeatsLabel,
  runNow,
  setPaused,
  stateWord,
  useSched,
  waitingRun,
} from "@/store/schedules";
import { openBotTasks } from "@/store/workbench";
import { useSessionTasks } from "@/store/sessionThreads";
import { usePanelWidth } from "@/store/panelWidth";
import { LIGHTS_PAD, useLightsBesideRail } from "./WindowButtons";
import { ChatMenu, InlineName, StatusMark, useRowMenu } from "./SessionRow";

// How many of a project's chats show before "Show more".
const FIRST = 5;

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

// The sidebar: pinned chats, the bots, then the person's sections with their projects, the projects in no section, the
// scheduled sessions with their runs, and the chats in no project. Each project lists its chats under it (but not its
// scheduled runs, which are under their schedule); every row shows only its name, with a ⋯ menu.
export function Sidebar() {
  const projects = useApp((s) => s.projects);
  const bots = useApp((s) => s.bots);
  const sections = useApp((s) => s.sections);
  const chats = useApp((s) => s.chats);
  const withArchived = useApp((s) => s.sidebarArchived);
  const [query, setQuery] = useState("");
  const lights = useLightsBesideRail();
  const width = usePanelWidth((s) => s.widths.sessions);
  const [dragging, setDragging] = useState<Project | null>(null);
  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 6 } }));
  const q = query.trim().toLowerCase();

  const schedules = useSched((s) => s.list);
  const known = new Set(projects.map((p) => p.id));
  const scheduled = new Set(schedules.map((s) => s.id));
  const isRun = (c: SessionRow) => !!c.schedule && scheduled.has(c.schedule);
  const all = chats.filter((c) => withArchived || !c.archived);
  const shown = all.filter((c) => !isRun(c) || c.pinned);
  const primaries = new Set(projects.flatMap((p) => (p.primary_session_id ? [p.primary_session_id] : [])));
  const pinned = shown.filter((c) => c.pinned && !primaries.has(c.id) && (!q || has(c.title || c.id, q)));
  // A project's chats (pinned ones are listed under Pinned instead); with a search, those that match, or all of them
  // when the project's own name matches.
  const chatsOf = (p: Project) => {
    const mine = shown.filter((c) => c.project === p.id && !c.pinned && c.id !== p.primary_session_id);
    return !q || has(p.name, q) ? mine : mine.filter((c) => has(c.title || c.id, q));
  };
  // Bots are listed under Bots, and their chats open from there.
  const live = projects.filter((p) => p.kind !== "bot" && !p.archived && (!q || has(p.name, q) || chatsOf(p).length));
  const liveBots = bots.filter((b) => !b.archived && (!q || has(b.name, q)));
  const inSection = (id: string | null) =>
    live.filter((p) => (id ? p.section === id : !p.section || !sections.some((s) => s.id === p.section)));
  const loose = shown.filter(
    (c) => !c.pinned && !(c.project && known.has(c.project)) && (!q || has(c.title || c.id, q)),
  );
  // A schedule's runs, newest first; with a search, those that match, or all of them when its name matches.
  const runsOf = (s: Schedule) => {
    const mine = all.filter((c) => c.schedule === s.id && !c.pinned);
    return !q || has(s.name, q) ? mine : mine.filter((c) => has(c.title || c.id, q));
  };
  // Routines are listed with their bot, not here.
  const liveSchedules = schedules.filter((s) => !s.bot && (!q || has(s.name, q) || runsOf(s).length));
  const nothing = !projects.length && !chats.length;

  const onDragStart = (e: DragStartEvent) => setDragging(projects.find((p) => p.id === e.active.id) || null);
  const onDragEnd = (e: DragEndEvent) => {
    setDragging(null);
    const p = projects.find((x) => x.id === e.active.id);
    const to = e.over?.id;
    if (!p || typeof to !== "string" || !to.startsWith("sec:")) return;
    void setProjectSection(p, to === "sec:" ? null : to.slice(4));
  };

  return (
    <aside
      aria-label="Chats and projects"
      className={cn(
        "appearance-pane relative flex h-full w-[272px] flex-col gap-2.5 border-r border-border bg-side pb-2",
        !width && "max-[860px]:w-[236px]",
      )}
      style={width ? { width } : undefined}
    >
      <ResizeHandle panel="sessions" edge="right" label="Resize the conversations list" />
      {/* The sidebar's piece of the window's title bar. On a Mac it starts past the traffic lights' corner. */}
      <div
        data-tauri-drag-region="deep"
        className={cn(
          "flex h-11 shrink-0 select-none items-center gap-1 border-b border-border pr-2",
          lights ? LIGHTS_PAD : "pl-[18px]",
        )}
      >
        <h2 className="m-0 flex-1 truncate text-[13.5px] font-semibold">Conversations</h2>
        <NewMenu />
        <ViewMenu />
      </div>
      <label className="mx-3.5 flex items-center gap-1.5 rounded-sm border border-border bg-bg px-2 text-text-3 focus-within:border-text">
        <Search className="size-[14px] shrink-0" />
        <input
          type="search"
          value={query}
          placeholder="Search chats"
          aria-label="Search chats and projects"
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
      <DndContext
        sensors={sensors}
        onDragStart={onDragStart}
        onDragEnd={onDragEnd}
        onDragCancel={() => setDragging(null)}
      >
        <nav aria-label="Chats" className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-2 pb-4">
          {nothing && (
            <p className="m-0 px-2.5 py-1 text-[12.5px] text-text-3">
              New conversation with the + button, or make a project for a folder you work in.
            </p>
          )}
          {q && !pinned.length && !liveBots.length && !live.length && !loose.length && !nothing && (
            <p className="m-0 px-2.5 py-1 text-[12.5px] text-text-3">Nothing matches.</p>
          )}
          {!!pinned.length && (
            <Group id="pinned" title="Pinned" forceOpen={!!q}>
              {nestForks(pinned).map(({ row, depth }) => (
                <ChatRow key={row.id} row={row} depth={depth} />
              ))}
            </Group>
          )}
          {!!liveBots.length && (
            <Group
              id="bots"
              title="Bots"
              forceOpen={!!q}
              actions={
                <Tip label="New bot">
                  <Button
                    variant="ghost"
                    size="icon"
                    aria-label="New bot"
                    className="p-[3px] [&_svg]:size-[14px]"
                    onClick={openBotDialog}
                  >
                    <Plus />
                  </Button>
                </Tip>
              }
            >
              {liveBots.map((b) => (
                <BotGroup key={b.id} b={b} />
              ))}
            </Group>
          )}
          {sections.map((s, i) => (
            <SectionBlock
              key={s.id}
              s={s}
              index={i}
              count={sections.length}
              projects={inSection(s.id)}
              chatsOf={chatsOf}
              search={!!q}
              hidden={!!q && !inSection(s.id).length}
            />
          ))}
          {(!!inSection(null).length || (!!sections.length && !!dragging)) && (
            <DropGroup id="sec:" title="Spaces" groupKey="projects" search={!!q}>
              {inSection(null).map((p) => (
                <ProjectGroup key={p.id} p={p} chats={chatsOf(p)} search={!!q} />
              ))}
              {!inSection(null).length && <Hint>Drop a project here to take it out of its section.</Hint>}
            </DropGroup>
          )}
          {!!liveSchedules.length && (
            <Group
              id="scheduled"
              title="Scheduled"
              forceOpen={!!q}
              actions={
                <Tip label="New scheduled session">
                  <Button
                    variant="ghost"
                    size="icon"
                    aria-label="New scheduled session"
                    className="p-[3px] [&_svg]:size-[14px]"
                    onClick={() => openScheduleDialog(null)}
                  >
                    <Plus />
                  </Button>
                </Tip>
              }
            >
              {liveSchedules.map((s) => (
                <ScheduleGroup key={s.id} s={s} runs={runsOf(s)} search={!!q} />
              ))}
            </Group>
          )}
          {!!loose.length && (
            <Group id="loose" title={projects.length ? "Other chats" : "Chats"} forceOpen={!!q}>
              {nestForks(loose)
                .slice(0, q ? undefined : 30)
                .map(({ row, depth }) => (
                  <ChatRow key={row.id} row={row} depth={depth} />
                ))}
            </Group>
          )}
        </nav>
        <DragOverlay dropAnimation={null}>
          {dragging && (
            <div className="flex items-center gap-2 rounded-sm border border-border-strong bg-bg px-2.5 py-1.5 text-[13px] font-medium shadow-pop">
              <Folder className="size-[14px] text-text-3" />
              {dragging.name}
            </div>
          )}
        </DragOverlay>
      </DndContext>
    </aside>
  );
}

function NewMenu() {
  return (
    <Menu>
      <Tip label="New">
        <MenuTrigger asChild>
          <Button variant="ghost" size="icon" aria-label="New chat, Space, bot or section" className="p-[5px]">
            <Plus />
          </Button>
        </MenuTrigger>
      </Tip>
      <MenuContent>
        <MenuItem onSelect={() => void newChatInFolder()}>
          <Folder />
          New chat in a folder…
        </MenuItem>
        <MenuItem onSelect={() => openProjectDialog(null)}>
          <FolderPlus />
          New Space
        </MenuItem>
        <MenuItem onSelect={openBotDialog}>
          <Bot />
          New bot
        </MenuItem>
        <MenuItem onSelect={() => useApp.setState({ sectionDialog: { project: null } })}>
          <Layers />
          New section
        </MenuItem>
      </MenuContent>
    </Menu>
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
        <MenuSep />
        <MenuItem onSelect={() => showPage({ kind: "all" })}>
          <FolderKanban />
          All Spaces
        </MenuItem>
      </MenuContent>
    </Menu>
  );
}

const Hint = ({ children }: { children: ReactNode }) => (
  <p className="m-0 py-1 pl-7 pr-2 text-[12px] text-text-3">{children}</p>
);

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

// The projects in no section; projects dropped here leave their section.
function DropGroup({
  id,
  title,
  groupKey,
  children,
  search,
}: {
  id: string;
  title: string;
  groupKey: string;
  children: ReactNode;
  search: boolean;
}) {
  const { setNodeRef, isOver } = useDroppable({ id });
  const shut = useApp((s) => !!s.collapsed[groupKey]) && !search;
  return (
    <section
      ref={setNodeRef}
      className={cn("flex flex-col rounded-sm", isOver && "bg-surface-2 outline outline-1 outline-border-strong")}
    >
      <Heading title={title} open={!shut} onToggle={() => toggleCollapsed(groupKey)} />
      <Reveal open={!shut} className="flex flex-col gap-px">
        {children}
      </Reveal>
    </section>
  );
}

function SectionBlock({
  s,
  index,
  count,
  projects,
  chatsOf,
  search,
  hidden,
}: {
  s: Section;
  index: number;
  count: number;
  projects: Project[];
  chatsOf: (p: Project) => SessionRow[];
  search: boolean;
  hidden: boolean;
}) {
  const { setNodeRef, isOver } = useDroppable({ id: `sec:${s.id}` });
  const key = `s:${s.id}`;
  const shut = useApp((st) => !!st.collapsed[key]) && !search;
  const renaming = useApp((st) => st.editing === `section:${s.id}`);
  if (hidden) return null;
  return (
    <section
      ref={setNodeRef}
      aria-label={s.name}
      className={cn("flex flex-col rounded-sm", isOver && "bg-surface-2 outline outline-1 outline-border-strong")}
    >
      {renaming ? (
        <div className="px-1.5 py-0.5">
          <InlineName
            value={s.name}
            label={`New name for ${s.name}`}
            onDone={(v) => void (v === null ? useApp.setState({ editing: null }) : renameSection(s, v))}
          />
        </div>
      ) : (
        <Heading
          title={s.name}
          open={!shut}
          onToggle={() => toggleCollapsed(key)}
          actions={
            <>
              <Tip label={`New project in ${s.name}`}>
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={`New project in ${s.name}`}
                  className="p-[3px] [&_svg]:size-[14px]"
                  onClick={() => openProjectDialog(null, s.id)}
                >
                  <Plus />
                </Button>
              </Tip>
              <Menu>
                <MenuTrigger asChild>
                  <Button
                    variant="ghost"
                    size="icon"
                    aria-label={`More for the section ${s.name}`}
                    className="p-[3px] [&_svg]:size-[14px]"
                  >
                    <Ellipsis />
                  </Button>
                </MenuTrigger>
                <MenuContent>
                  <MenuItem onSelect={() => openProjectDialog(null, s.id)}>
                    <FolderPlus />
                    New project here
                  </MenuItem>
                  <MenuItem onSelect={() => useApp.setState({ editing: `section:${s.id}` })}>
                    <Pencil />
                    Rename
                  </MenuItem>
                  <MenuItem disabled={index === 0} onSelect={() => void moveSection(s, index - 1)}>
                    <ArrowUp />
                    Move up
                  </MenuItem>
                  <MenuItem disabled={index === count - 1} onSelect={() => void moveSection(s, index + 1)}>
                    <ArrowDown />
                    Move down
                  </MenuItem>
                  <MenuSep />
                  <MenuItem danger onSelect={() => void removeSection(s)}>
                    <Trash2 />
                    Remove section
                  </MenuItem>
                </MenuContent>
              </Menu>
            </>
          }
        />
      )}
      <Reveal open={!shut} className="flex flex-col gap-px">
        {projects.map((p) => (
          <ProjectGroup key={p.id} p={p} chats={chatsOf(p)} search={search} />
        ))}
        {!projects.length && <Hint>Drag a project here, or use its ⋯ menu to move it.</Hint>}
      </Reveal>
    </section>
  );
}

// A project and the chats in it.
function ProjectGroup({ p, chats, search }: { p: Project; chats: SessionRow[]; search: boolean }) {
  const key = `p:${p.id}`;
  const shut = useApp((s) => !!s.collapsed[key]) && !search;
  const onPage = useApp((s) => (s.page?.kind === "project" && s.page.id === p.id) || (!s.page && s.projectId === p.id));
  const [more, setMore] = useState(false);
  const { setNodeRef, listeners, isDragging } = useDraggable({ id: p.id });
  const nested = nestForks(chats);
  const rows = search || more ? nested : nested.slice(0, FIRST);
  return (
    <div className="flex flex-col gap-px">
      <div
        ref={setNodeRef}
        {...listeners}
        role="button"
        tabIndex={0}
        aria-expanded={!shut}
        title={`${p.name}\nDrag onto a section to move it there`}
        onClick={() => toggleCollapsed(key)}
        onKeyDown={(e) => {
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            toggleCollapsed(key);
          }
        }}
        className={cn(
          "group/p flex cursor-pointer items-center gap-1.5 rounded-sm py-[5px] pl-1.5 pr-1 hover:bg-surface-2",
          onPage && "bg-surface-2",
          isDragging && "opacity-40",
        )}
      >
        <ChevronRight className={cn("size-3 shrink-0 text-text-3 transition-transform", !shut && "rotate-90")} />
        <Folder className={cn("size-[14px] shrink-0", p.offline ? "text-text-3" : "text-text-2")} />
        <span className={cn("min-w-0 flex-1 truncate font-medium", p.offline && "text-text-3")}>{p.name}</span>
        {p.offline && <span className="shrink-0 text-[11px] text-text-3 group-hover/p:hidden">offline</span>}
        <span
          className="flex opacity-0 focus-within:opacity-100 group-hover/p:opacity-100 has-[[data-state=open]]:opacity-100"
          onPointerDown={(e) => e.stopPropagation()}
        >
          {!p.offline && (
            <Tip label={`New chat in ${p.name}`}>
              <Button
                variant="ghost"
                size="icon"
                aria-label={`New chat in ${p.name}`}
                className="p-[3px] [&_svg]:size-[14px]"
                onClick={(e) => {
                  e.stopPropagation();
                  void newChatIn(p.id);
                }}
              >
                <Plus />
              </Button>
            </Tip>
          )}
          <ProjectMenu p={p} inSidebar />
        </span>
      </div>
      <Reveal open={!shut} className="flex flex-col gap-px">
        {!search && <SpacePrimaryRow key={p.id} p={p} visible={!shut} />}
        {rows.map(({ row, depth }) => (
          <ChatRow key={row.id} row={row} indent depth={depth} />
        ))}
        {!chats.length && !search && !p.offline && (
          <button
            type="button"
            className="py-1 pl-[46px] pr-2 text-left text-[12px] text-text-3 hover:text-text"
            onClick={() => void newChatIn(p.id)}
          >
            No chats yet. Start one
          </button>
        )}
        {!search && chats.length > FIRST && (
          <button
            type="button"
            className="py-1 pl-[46px] pr-2 text-left text-[12px] text-text-3 hover:text-text"
            onClick={() => setMore(!more)}
          >
            {more ? "Show fewer" : `Show ${chats.length - FIRST} more`}
          </button>
        )}
      </Reveal>
    </div>
  );
}

// The reserved primary is a distinct row, not a Bot or an ordinary conversation. The
// backend supplies its ID; no session is created or polled simply for displaying a Space.
function SpacePrimaryRow({ p, visible }: { p: Project; visible: boolean }) {
  const row = useApp((s) => s.chats.find((c) => c.id === p.primary_session_id));
  const selected = useApp((s) => !s.page && !!p.primary_session_id && s.sessionId === p.primary_session_id);
  const active = useApp((s) => !s.page && s.projectId === p.id);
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
  const taskStatus = (state: string, complete?: boolean) =>
    complete
      ? "Completed"
      : (
          {
            starting: "Starting",
            working: "Running",
            waiting: "Blocked",
            done: "Ready for review",
            stopped: "Stopped",
            failed: "Failed",
          } as Record<string, string>
        )[state] || state;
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
              title={task.last || task.title}
              className="flex min-w-0 items-center gap-1 rounded-sm px-1 py-1.5 text-left hover:bg-surface-2"
              onClick={() => void resume(task.id).catch(() => {})}
            >
              <span className="min-w-0 flex-1 truncate text-[11px] text-text-2">{task.title}</span>
              <span className="shrink-0 rounded-md border border-border px-1 text-[9px] text-text-3">
                {taskStatus(task.state, task.complete)}
              </span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

// A bot: its picture and name, which open its chat with its tasks on the right. A right-click opens a menu to go
// to its settings or its tasks.
function BotGroup({ b }: { b: BotRowType }) {
  const current = useApp((s) => !s.page && s.projectId === b.id);
  const menu = useRowMenu();
  return (
    <div
      onContextMenu={menu.onContextMenu}
      className={cn(
        "relative flex items-center gap-1.5 rounded-sm py-[5px] pl-1.5 pr-1 hover:bg-surface-2",
        (current || menu.open) && "bg-surface-2",
      )}
    >
      <Menu open={menu.open} onOpenChange={menu.onOpenChange}>
        <MenuTrigger asChild>
          <span aria-hidden className="pointer-events-none absolute bottom-0 right-1 size-0" />
        </MenuTrigger>
        <MenuContent>
          <MenuItem onSelect={() => showPage({ kind: "bot", id: b.id, tab: "Settings" })}>
            <Settings />
            Settings
          </MenuItem>
          <MenuItem onSelect={() => void openBotTasks(b.id)}>
            <ListChecks />
            Tasks
          </MenuItem>
        </MenuContent>
      </Menu>
      <span className="w-3 shrink-0" />
      <button
        type="button"
        title={b.purpose}
        onClick={() => void openBot(b.id)}
        className="flex min-w-0 flex-1 items-center gap-2 text-left"
      >
        <BotPicture name={b.name} picture={b.picture} size="sm" dim={b.paused} />
        <span className="min-w-0 flex-1 truncate font-medium">{b.name}</span>
        {b.chat && <BotStatus chat={b.chat} />}
      </button>
    </div>
  );
}

// The bot's chat status, as a chat row shows it: waiting on you, working, or news since you last looked.
function BotStatus({ chat }: { chat: string }) {
  const row = useApp((s) => s.chats.find((c) => c.id === chat));
  return <StatusMark row={row ?? ({ id: chat } as SessionRow)} className="-my-1" />;
}

// A schedule and its runs (each a session). Its name opens its page; the chevron shows or hides its runs.
function ScheduleGroup({ s, runs, search }: { s: Schedule; runs: SessionRow[]; search: boolean }) {
  const key = `sch:${s.id}`;
  const shut = useApp((st) => !!st.collapsed[key]) && !search;
  const onPage = useApp((st) => st.page?.kind === "schedule" && st.page.id === s.id);
  const [more, setMore] = useState(false);
  const rows = search || more ? runs : runs.slice(0, FIRST);
  const busy = s.runs.some((r) => r.status === "running");
  const asks = !!waitingRun(s);
  const tz = useSched((st) => st.timezone);
  const next = nextLabel(s);
  return (
    <div className="flex flex-col gap-px">
      <div
        className={cn(
          "group/p flex items-center gap-1.5 rounded-sm py-[5px] pl-1.5 pr-1 hover:bg-surface-2",
          onPage && "bg-surface-2",
        )}
      >
        <button
          type="button"
          aria-expanded={!shut}
          aria-label={`${shut ? "Show" : "Hide"} ${s.name}'s runs`}
          onClick={() => toggleCollapsed(key)}
          className="flex shrink-0 items-center text-text-3 hover:text-text"
        >
          <ChevronRight className={cn("size-3 transition-transform", !shut && "rotate-90")} />
        </button>
        <button
          type="button"
          title={`${s.name}\n${repeatsLabel(s)}${stateWord(s) ? ` (${stateWord(s)})` : next ? `, next ${next}` : ""}${asks ? "\nA run needs you" : ""}`}
          onClick={() => showPage({ kind: "schedule", id: s.id })}
          className="flex min-w-0 flex-1 items-center gap-1.5 text-left"
        >
          <CalendarClock className={cn("size-[14px] shrink-0", stateWord(s) ? "text-text-3" : "text-text-2")} />
          <span className={cn("min-w-0 flex-1 truncate font-medium", stateWord(s) && "text-text-2")}>{s.name}</span>
          {asks ? (
            <span className="shrink-0 rounded-full border border-text px-1.5 text-[10.5px] font-semibold leading-[15px]">
              needs you
            </span>
          ) : (
            busy && <span aria-label="Running" className="size-1.5 shrink-0 animate-pulse rounded-full bg-text" />
          )}
        </button>
        <span className="flex opacity-0 focus-within:opacity-100 group-hover/p:opacity-100 has-[[data-state=open]]:opacity-100">
          {!busy && (
            <Tip label={`Run ${s.name} now`}>
              <Button
                variant="ghost"
                size="icon"
                aria-label={`Run ${s.name} now`}
                className="p-[3px] [&_svg]:size-[14px]"
                onClick={() => void runNow(s)}
              >
                <Play />
              </Button>
            </Tip>
          )}
          <Menu>
            <MenuTrigger asChild>
              <Button
                variant="ghost"
                size="icon"
                aria-label={`More for ${s.name}`}
                className="p-[3px] [&_svg]:size-[14px]"
              >
                <Ellipsis />
              </Button>
            </MenuTrigger>
            <MenuContent>
              <MenuItem onSelect={() => showPage({ kind: "schedule", id: s.id })}>
                <CalendarClock />
                Open schedule
              </MenuItem>
              <MenuItem onSelect={() => openScheduleDialog(s)}>
                <Pencil />
                Edit
              </MenuItem>
              {!s.ended && (
                <MenuItem onSelect={() => void setPaused(s, !s.paused)}>
                  {s.paused ? <Play /> : <Pause />}
                  {s.paused ? "Resume" : "Pause"}
                </MenuItem>
              )}
            </MenuContent>
          </Menu>
        </span>
      </div>
      <Reveal open={!shut} className="flex flex-col gap-px">
        {rows.map((c) => (
          <ChatRow key={c.id} row={c} indent label={runLabel(c, s, tz)} />
        ))}
        {!runs.length && !search && (
          <Hint>
            {s.ended
              ? "Ended. No runs."
              : s.paused
                ? "Paused. No runs yet."
                : next
                  ? `First run ${next}.`
                  : "No runs yet."}
          </Hint>
        )}
        {!search && runs.length > FIRST && (
          <button
            type="button"
            className="py-1 pl-[46px] pr-2 text-left text-[12px] text-text-3 hover:text-text"
            onClick={() => setMore(!more)}
          >
            {more ? "Show fewer" : `Show ${runs.length - FIRST} more`}
          </button>
        )}
      </Reveal>
    </div>
  );
}

// A scheduled run's row under its schedule shows only when it was due, as the schedule's page shows it: the group
// already shows the schedule's name, and the date would be cut off after it.
const runLabel = (c: SessionRow, s: Schedule, tz: string) => {
  const run = s.runs.find((r) => r.session === c.id);
  if (run) return runTime(run.due, tz || undefined);
  const t = c.title || "";
  const head = `${s.name} · `;
  return t.startsWith(head) ? t.slice(head.length) : undefined;
};

// One chat: its name (or the label given) and its status mark; on hover the ⋯ menu takes the mark's place, to
// rename, pin, archive or delete it (a right-click on the row opens that menu too). A fork listed under its chat (`depth` > 0) sits further in, marked with a fork.
function ChatRow({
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
