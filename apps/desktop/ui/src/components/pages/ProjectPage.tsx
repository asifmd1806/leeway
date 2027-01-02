import { Archive, ArchiveRestore, FolderOpen, Pencil, Pin, Plus, Search, Trash2, X } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { ChatMenu, InlineName, StatusMark, useRowMenu } from "@/components/shell/SessionRow";
import { Button } from "@/components/ui/button";
import { Caption, CopyButton, Segmented, Tag } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { Tip } from "@/components/ui/tip";
import { CAN_OPEN_FOLDERS, invoke } from "@/lib/transport";
import { toast } from "@/store/toast";
import { cn } from "@/lib/cn";
import { ago, folderLabel, plural } from "@/lib/format";
import type { Catalog, Project, SpaceRow, WorkspaceRow, WorkspaceScope, SessionRow } from "@/lib/types";
import {
  archiveChats,
  deleteChats,
  newChatIn,
  newChatInSpace,
  openSpacePrimary,
  renameRow,
  resume,
  showPage,
  useApp,
  useChatStatus,
} from "@/store/app";
import { BackButton } from "./common";
import { ProjectAgents } from "./ProjectAgents";
import { ProjectArtifacts } from "./ProjectArtifacts";
import { SpaceResourceSettings } from "@/components/dialogs/SpaceResources";
import { ContextCard, MediaCard, ProjectMemoryTab, ProjectPlugins, ProjectSkills } from "./ProjectExtras";
import { openProjectDialog, openSpaceDialog, ProjectMenu, SpaceMenu } from "./ProjectMenu";
import { McpServers } from "@/components/dialogs/ProjectSettingsDialog";
import { NetworkRow } from "./ProjectNetwork";
import { ProjectUsage, usd } from "./ProjectUsage";
import { refreshSchedules, useSched } from "@/store/schedules";

type Which = "active" | "archived" | "all";
type Show = "chats" | "artifacts" | "agents" | "skills" | "mcp" | "plugins" | "memory" | "usage";
// Which chats by how they started: all, the ones someone started, scheduled runs, or one schedule's runs ("s:" and its id).
type From = "any" | "started" | "scheduled" | `s:${string}`;
const has = (text: string | null | undefined, q: string) => (text || "").toLowerCase().includes(q);

// One project: its chats as a list (search, select, archive, delete) or the files they kept (Artifacts), and its
// folders in a details panel beside them.
export function ProjectPage({ p }: { p: Project }) {
  return (
    <WorkspacePage
      p={p}
      scope={{ project: p.id }}
      menu={<ProjectMenu p={p} outlined />}
      edit={() => openProjectDialog(p)}
    />
  );
}
export function SpacePage({ p }: { p: SpaceRow }) {
  return (
    <WorkspacePage
      p={p}
      scope={{ space: p.id }}
      primaryId={p.primary_session_id}
      menu={<SpaceMenu p={p} outlined />}
      edit={() => openSpaceDialog(p)}
    />
  );
}

function WorkspacePage({
  p,
  scope,
  primaryId,
  menu,
  edit,
}: {
  p: WorkspaceRow;
  scope: WorkspaceScope;
  primaryId?: string | null;
  menu: ReactNode;
  edit: () => void;
}) {
  const isSpace = scope.space !== undefined;
  const [show, setShow] = useState<Show>("chats");
  const chats = useApp((s) => s.chats);
  const [query, setQuery] = useState("");
  const [which, setWhich] = useState<Which>("active");
  const [from, setFrom] = useState<From>("any");
  const [picked, setPicked] = useState<Set<string>>(new Set());
  // A new project or a new filter starts with nothing picked.
  useEffect(() => setPicked(new Set()), [p.id, which, from]);
  useEffect(() => setFrom("any"), [p.id]);
  const schedules = useSched((s) => s.list);
  useEffect(() => void refreshSchedules(), []);

  const q = query.trim().toLowerCase();
  const mine = chats.filter(
    (c) => (isSpace ? c.space === p.id && !c.schedule : c.project === p.id) && c.id !== primaryId,
  );
  const archivedCount = mine.filter((c) => c.archived).length;
  const rows = mine
    .filter((c) => (which === "all" ? true : which === "archived" ? c.archived : !c.archived))
    .filter((c) =>
      from === "any"
        ? true
        : from === "started"
          ? !c.schedule
          : from === "scheduled"
            ? !!c.schedule
            : c.schedule === from.slice(2),
    )
    .filter((c) => !q || has(c.title || c.id, q));
  // The schedules whose runs are among this project's chats, for the filter.
  const ran = [...new Set(mine.map((c) => c.schedule).filter((id): id is string => !!id))].map((id) => ({
    value: `s:${id}` as From,
    label: schedules.find((s) => s.id === id)?.name ?? "Removed schedule",
  }));
  const spent = rows.reduce((a, r) => a + (r.cost ?? 0), 0);
  // Only rows still on screen count as picked (a search may hide some).
  const chosen = rows.filter((r) => picked.has(r.id));
  const allPicked = !!rows.length && chosen.length === rows.length;
  const pick = (id: string, on: boolean) =>
    setPicked((s) => {
      const n = new Set(s);
      if (on) n.add(id);
      else n.delete(id);
      return n;
    });
  const clear = () => setPicked(new Set());
  const ids = chosen.map((r) => r.id);

  return (
    <div className="flex-1 overflow-y-auto px-8 pb-10 pt-7 max-[700px]:px-4" aria-live="polite">
      <div className="mx-auto flex max-w-[1080px] flex-col gap-[18px]">
        <BackButton onClick={() => showPage(isSpace ? { kind: "all" } : null)}>
          {isSpace ? "All Spaces" : "Back to conversations"}
        </BackButton>
        <header className="flex flex-wrap items-center gap-2">
          <div className="flex min-w-0 flex-col gap-1">
            <h1 className="m-0 flex flex-wrap items-center gap-2 text-page-title [overflow-wrap:anywhere]">
              {p.name}
              {p.pinned && <Pin aria-label="Pinned" className="size-4 text-text-3" />}
              {p.archived && <Tag>archived</Tag>}
            </h1>
            {p.description && (
              <p className="m-0 whitespace-pre-line text-[13px] text-text-2 [overflow-wrap:anywhere]">
                {p.description}
              </p>
            )}
            <p className="m-0 text-[12.5px] text-text-3">
              {p.offline ? (
                `${p.workdir.host} offline`
              ) : (
                <>
                  {plural(p.chats, "chat", "chats")}
                  {archivedCount ? `, ${archivedCount} archived` : ""} · active {ago(p.last_active)}
                </>
              )}
            </p>
          </div>
          <span className="flex-1" />
          {primaryId && (
            <Button variant="outline" disabled={p.offline} onClick={() => void openSpacePrimary(p.id).catch(() => {})}>
              Primary conversation
            </Button>
          )}
          <Button
            variant="primary"
            disabled={p.offline}
            onClick={() => void (isSpace ? newChatInSpace(p.id) : newChatIn(p.id))}
          >
            <Plus />
            New chat
          </Button>
          {menu}
        </header>

        <Segmented<Show>
          label="Show"
          value={show}
          onChange={setShow}
          options={[
            { value: "chats", label: "Chats" },
            { value: "artifacts", label: "Artifacts" },
            { value: "agents", label: "Agents" },
            { value: "skills", label: "Skills" },
            { value: "mcp", label: "MCP servers" },
            { value: "plugins", label: "Plugins" },
            { value: "memory", label: "Memory" },
            { value: "usage", label: "Usage" },
          ]}
        />

        <div className="grid grid-cols-[minmax(0,1fr)_280px] items-start gap-6 max-[900px]:grid-cols-1">
          {show === "artifacts" ? (
            <ProjectArtifacts p={p} scope={scope} />
          ) : show !== "chats" && p.offline ? (
            <p className="m-0 text-[13px] text-text-3">{`Shows when ${p.workdir.kind === "ssh" ? p.workdir.host : "its computer"} connects.`}</p>
          ) : show === "agents" ? (
            <ProjectAgents p={p} scope={scope} />
          ) : show === "skills" ? (
            isSpace ? <SpaceResourceSettings project={p as SpaceRow} only="skills" /> : <ProjectSkills p={p} scope={scope} />
          ) : show === "mcp" ? (
            <section aria-label="MCP servers" className="flex min-w-0 flex-col gap-2.5">
              <McpServers scope={scope} />
            </section>
          ) : show === "plugins" ? (
            isSpace ? <SpaceResourceSettings project={p as SpaceRow} only="plugins" /> : <ProjectPlugins p={p} scope={scope} />
          ) : show === "memory" ? (
            <ProjectMemoryTab p={p} scope={scope} />
          ) : show === "usage" ? (
            <ProjectUsage project={p.id} who={isSpace ? "space" : "project"} />
          ) : (
            <section aria-label="Chats" className="flex min-w-0 flex-col gap-2.5">
              <div className="flex flex-wrap items-center gap-2">
                <label className="flex min-w-[200px] flex-1 items-center gap-[7px] rounded-sm border border-border-strong bg-bg px-[9px] text-text-3 focus-within:border-text">
                  <Search className="size-4 shrink-0" />
                  <input
                    type="search"
                    value={query}
                    placeholder={`Search ${p.name}'s chats`}
                    aria-label="Search this project's chats"
                    spellCheck={false}
                    onChange={(e) => setQuery(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Escape" && query) {
                        e.preventDefault();
                        setQuery("");
                      }
                    }}
                    className="flex-1 border-0 bg-transparent py-[7px] text-text outline-none"
                  />
                </label>
                {!!ran.length && (
                  <Select<From>
                    label="Started by"
                    value={from}
                    onChange={setFrom}
                    options={[
                      { value: "any", label: "All chats" },
                      { value: "started", label: "Started by you" },
                      { value: "scheduled", label: "Scheduled" },
                      ...ran,
                    ]}
                  />
                )}
                <Segmented<Which>
                  label="Which chats"
                  value={which}
                  onChange={setWhich}
                  options={[
                    { value: "active", label: "Active" },
                    {
                      value: "archived",
                      label: `Archived${archivedCount ? ` (${archivedCount})` : ""}`,
                    },
                    { value: "all", label: "All" },
                  ]}
                />
              </div>

              <div className="overflow-hidden rounded-md border border-border">
                <div
                  className={cn(
                    "flex min-h-[42px] items-center gap-2.5 border-b border-border bg-side px-3.5 py-1.5",
                    chosen.length && "bg-surface-2",
                  )}
                >
                  <input
                    type="checkbox"
                    className="m-0"
                    aria-label={allPicked ? "Unselect every chat" : "Select every chat shown"}
                    disabled={!rows.length}
                    checked={allPicked}
                    ref={(el) => {
                      if (el) el.indeterminate = !!chosen.length && !allPicked;
                    }}
                    onChange={(e) => setPicked(e.target.checked ? new Set(rows.map((r) => r.id)) : new Set())}
                  />
                  {chosen.length ? (
                    <>
                      <span className="text-[12.5px] font-semibold">{chosen.length} selected</span>
                      <span className="flex-1" />
                      {chosen.some((r) => !r.archived) && (
                        <Bulk
                          onClick={() =>
                            void archiveChats(
                              chosen.filter((r) => !r.archived).map((r) => r.id),
                              true,
                            ).then(clear)
                          }
                        >
                          <Archive />
                          Archive
                        </Bulk>
                      )}
                      {chosen.some((r) => r.archived) && (
                        <Bulk
                          onClick={() =>
                            void archiveChats(
                              chosen.filter((r) => r.archived).map((r) => r.id),
                              false,
                            ).then(clear)
                          }
                        >
                          <ArchiveRestore />
                          Bring back
                        </Bulk>
                      )}
                      <Bulk danger onClick={() => void deleteChats(ids).then((gone) => gone.length && clear())}>
                        <Trash2 />
                        Delete
                      </Bulk>
                      <Button
                        variant="ghost"
                        size="icon"
                        aria-label="Clear the selection"
                        className="p-1"
                        onClick={clear}
                      >
                        <X />
                      </Button>
                    </>
                  ) : (
                    <span className="text-[12.5px] text-text-3">
                      {q
                        ? `${plural(rows.length, "chat matches", "chats match")}`
                        : from === "any" || from === "started"
                          ? plural(rows.length, "chat", "chats")
                          : plural(rows.length, "scheduled run", "scheduled runs")}
                      {spent > 0 && ` · ${usd(spent)}`}
                    </span>
                  )}
                </div>
                <ul className="[&>li+li]:border-t [&>li+li]:border-border">
                  {!rows.length && (
                    <li className="px-3.5 py-6 text-center text-text-3">
                      {p.offline && p.workdir.kind === "ssh"
                        ? `Chats show when ${p.workdir.host} connects.`
                        : q
                          ? "No chats match."
                          : which === "archived"
                            ? "No archived chats."
                            : which === "active" && archivedCount
                              ? "Every chat here is archived."
                              : "No chats yet. Start one with New chat."}
                    </li>
                  )}
                  {rows.map((r) => (
                    <ChatLine
                      key={r.id}
                      r={r}
                      picked={picked.has(r.id)}
                      selecting={!!chosen.length}
                      onPick={(on) => pick(r.id, on)}
                    />
                  ))}
                </ul>
              </div>
            </section>
          )}

          <div className="flex min-w-0 flex-col gap-4 max-[900px]:order-first">
            <Details p={p} scope={scope} edit={edit} />
            {p.workdir.kind !== "ssh" && <ContextCard p={p} scope={scope} />}
            {p.workdir.kind !== "ssh" && <MediaCard p={p} scope={scope} />}
          </div>
        </div>
      </div>
    </div>
  );
}

function Bulk({ children, onClick, danger }: { children: ReactNode; onClick: () => void; danger?: boolean }) {
  return (
    <Button variant={danger ? "danger" : "outline"} size="sm" onClick={onClick} className="[&_svg]:size-[14px]">
      {children}
    </Button>
  );
}

function ChatLine({
  r,
  picked,
  selecting,
  onPick,
}: {
  r: SessionRow;
  picked: boolean;
  selecting: boolean;
  onPick: (on: boolean) => void;
}) {
  const open = useApp((s) => s.sessionId === r.id);
  const renaming = useApp((s) => s.editing === `chat:${r.id}`);
  const title = r.title || r.id;
  const cost = r.cost == null ? "" : ` · $${r.cost.toFixed(2)}`;
  const status = useChatStatus(r);
  // A turn that stopped without ending (its process went away) leaves "running" in the session's details.
  const state = r.archived
    ? "archived"
    : status === "running"
      ? "running"
      : r.status === "running"
        ? "stopped"
        : r.status;
  const menu = useRowMenu();
  return (
    <li
      role="link"
      tabIndex={0}
      title={r.id}
      onClick={() => (selecting ? onPick(!picked) : void resume(r.id))}
      onContextMenu={menu.onContextMenu}
      onKeyDown={(e) => {
        if (e.key === "Enter" && e.target === e.currentTarget) void resume(r.id);
      }}
      className={cn(
        "group flex cursor-pointer items-center gap-3 py-2.5 pl-3.5 pr-2 hover:bg-side",
        (picked || open) && "bg-side",
      )}
    >
      <input
        type="checkbox"
        className={cn(
          "m-0 opacity-0 focus-visible:opacity-100 group-hover:opacity-100",
          (picked || selecting) && "opacity-100",
        )}
        aria-label={`Select ${title}`}
        checked={picked}
        onClick={(e) => e.stopPropagation()}
        onChange={(e) => onPick(e.target.checked)}
      />
      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
        {renaming ? (
          <InlineName
            value={title}
            label={`New name for ${title}`}
            onDone={(v) => void (v === null ? useApp.setState({ editing: null }) : renameRow(r, v))}
          />
        ) : (
          <span className={cn("flex min-w-0 items-center gap-1.5 font-medium", r.archived && "text-text-3")}>
            {r.pinned && <Pin aria-label="Pinned" className="size-[11px] shrink-0 text-text-2" />}
            <span className="truncate">{title}</span>
            {open && <Tag className="shrink-0">open</Tag>}
          </span>
        )}
        <span className="text-[11.5px] text-text-3">
          {ago(r.updated)}
          {cost} · {state}
        </span>
      </div>
      {/* The chat's status mark; on hover (or keyboard focus) the actions take its place: archive or bring back, delete
          (after asking), and the rest in the ⋯ menu. */}
      <span className="relative flex items-center">
        <StatusMark
          row={r}
          className="absolute right-1 group-hover:opacity-0 group-has-[[data-actions]:focus-within]:opacity-0 group-has-[[data-state=open]]:opacity-0"
        />
        <span
          data-actions
          onClick={(e) => e.stopPropagation()}
          className="flex items-center gap-0.5 opacity-0 focus-within:opacity-100 group-hover:opacity-100 has-[[data-state=open]]:opacity-100"
        >
          <Tip label={r.archived ? "Bring back" : "Archive"}>
            <Button
              variant="ghost"
              size="icon"
              aria-label={r.archived ? `Bring back ${title}` : `Archive ${title}`}
              className="p-[5px] [&_svg]:size-[15px]"
              onClick={() => void archiveChats([r.id], !r.archived)}
            >
              {r.archived ? <ArchiveRestore /> : <Archive />}
            </Button>
          </Tip>
          <Tip label="Delete">
            <Button
              variant="ghost"
              size="icon"
              aria-label={`Delete ${title}`}
              className="p-[5px] [&_svg]:size-[15px]"
              onClick={() => void deleteChats([r.id])}
            >
              <Trash2 />
            </Button>
          </Tip>
          <ChatMenu row={r} open={menu.open} onOpenChange={menu.onOpenChange} />
        </span>
      </span>
    </li>
  );
}

// The details panel: where the project's sessions start, where its code lives, and the rest of its settings.
function Details({ p, scope, edit }: { p: WorkspaceRow; scope: WorkspaceScope; edit: () => void }) {
  const wd = folderLabel(p.workdir);
  return (
    <aside
      aria-label="Project details"
      className="flex flex-col gap-4 rounded-md border border-border bg-side px-4 py-3.5"
    >
      <div className="flex items-center">
        <Caption>Details</Caption>
        <span className="flex-1" />
        <Button variant="ghost" size="sm" onClick={edit}>
          <Pencil className="size-[13px]" />
          Edit
        </Button>
      </div>
      <Detail label="Working folder">
        <FolderLine scope={scope} path={wd} />
      </Detail>
      <Detail label={`Source folders${p.sources.length ? ` (${p.sources.length})` : ""}`}>
        {p.sources.length ? (
          <ul className="m-0 flex list-none flex-col gap-1 p-0">
            {p.sources.map((f, i) => (
              <li key={i}>
                <FolderLine scope={scope} path={folderLabel(f)} />
              </li>
            ))}
          </ul>
        ) : (
          <span className="text-[13px] text-text-3">None</span>
        )}
      </Detail>
      <Detail label="Workbench">
        <span className="text-[13px]">
          {p.workbench ? <BenchTitle name={p.workbench} /> : <span className="text-text-3">None</span>}
        </span>
      </Detail>
      <Detail label="Network">
        <NetworkRow p={p} scope={scope} />
      </Detail>
    </aside>
  );
}

// A workbench by its title, as Settings lists it ("Dev"), or by its name while that loads or once it is uninstalled.
function BenchTitle({ name }: { name: string }) {
  const [title, setTitle] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    invoke<Catalog>("list_workbenches")
      .then(
        (c) =>
          live &&
          setTitle(c.workbenches.find((r) => r.name === name && r.installed)?.title || `${name} (not installed)`),
      )
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [name]);
  return <>{title || name}</>;
}

function Detail({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <span className="text-[12px] font-semibold text-text-2">{label}</span>
      {children}
    </div>
  );
}

function FolderLine({ scope, path }: { scope: WorkspaceScope; path: string }) {
  return (
    <div className="group flex min-w-0 items-start gap-1">
      <code className="min-w-0 flex-1 font-code text-[12px] [overflow-wrap:anywhere]">{path}</code>
      <span className="flex shrink-0 opacity-60 group-hover:opacity-100">
        <CopyButton value={path} />
        {CAN_OPEN_FOLDERS && (
          <Tip label="Open the folder">
            <Button
              variant="ghost"
              size="act"
              aria-label="Open the folder"
              onClick={() =>
                invoke(scope.space !== undefined ? "open_space_folder" : "open_project_folder", {
                  id: scope.space ?? scope.project,
                  path,
                }).catch((e) => toast(String(e), 6000))
              }
            >
              <FolderOpen />
            </Button>
          </Tip>
        )}
      </span>
    </div>
  );
}
