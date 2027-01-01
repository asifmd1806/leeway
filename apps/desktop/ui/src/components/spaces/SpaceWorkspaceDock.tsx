import { ChevronRight, X } from "lucide-react";
import { useEffect, useId, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { openSpaceSettings, useProjectSettings } from "@/components/dialogs/ProjectSettingsDialog";
import { ProjectPlugins, ProjectSkills } from "@/components/pages/ProjectExtras";
import { SearchBox } from "@/components/pages/common";
import { ArtifactView, kindIcon, timeText } from "@/components/side/Artifacts";
import { FileDialog, type OpenFile } from "@/components/side/FileDialog";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { plural, tokens } from "@/lib/format";
import { mediaUrl } from "@/lib/transport";
import type { SpaceRow, ProjectArtifact } from "@/lib/types";
import { useApp } from "@/store/app";
import { KIND_NAME, workspaceArtifacts, sizeText, useArt } from "@/store/artifacts";
import { workspaceMemoryFile, useWorkspaceMemory } from "@/store/projectMemory";
import { SpaceToolIcon, type SpaceToolIconName } from "./SpaceToolIcon";
import "./space-workspace-dock.css";

const tools = [
  { id: "canvas", label: "Canvas" },
  { id: "artifacts", label: "Artifacts" },
  { id: "memory", label: "Memory" },
  { id: "skills", label: "Skills & plugins" },
  { id: "settings", label: "Space settings" },
] as const satisfies readonly { id: SpaceToolIconName; label: string }[];
const hub = { id: "workspace", label: "Space tools" } as const;
type ResourceTool = (typeof tools)[number]["id"];
type Tool = ResourceTool | typeof hub.id;
const allTools = [hub, ...tools];
const Note = ({ children }: { children: ReactNode }) => (
  <p className="m-0 text-[12px] leading-relaxed text-text-3">{children}</p>
);

// A floating utility dock in a human-owned project's chat. It does not start a session, change its workdir,
// select resources, grant permission or replace the transcript. Switching chats/projects discards the panel's
// selection and cancels obsolete requests; independent bots never mount it.
export function SpaceWorkspaceDock({ project }: { project: SpaceRow }) {
  const session = useApp((s) => s.sessionId);
  const worker = useApp((s) => s.worker);
  const activity = useApp((s) => s.activityOpen);
  // A new chat gets its durable ID on the first message, without changing its worker. A reconnect can
  // replace a worker while keeping the durable chat. Neither is navigation to another conversation.
  const [identity, setIdentity] = useState({ worker, session, revision: 0 });
  let revision = identity.revision;
  if (worker !== identity.worker || session !== identity.session) {
    const sameSavedChat = !!session && session === identity.session;
    const newlySaved = worker === identity.worker && !identity.session && !!session;
    if (!sameSavedChat && !newlySaved) revision += 1;
    setIdentity({ worker, session, revision });
  }
  // Activity hides the dock, not its portalled editor: the window shortcut can run while a file is being edited.
  const unavailable = project.workdir.kind !== "local" || !!project.offline;
  return (
    <WorkspaceTools
      key={JSON.stringify([project.id, revision])}
      project={unavailable ? { ...project, offline: true } : project}
      hidden={activity}
    />
  );
}

function WorkspaceTools({ project, hidden }: { project: SpaceRow; hidden: boolean }) {
  const [open, setOpen] = useState<Tool | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLElement>(null);
  const triggers = useRef<Partial<Record<Tool, HTMLButtonElement | null>>>({});
  const titleId = useId();
  const panelId = useId();
  const projectSettings = useProjectSettings((s) => (s.owner === "space" ? s.id : null));
  const current = allTools.find((tool) => tool.id === open);
  const launchedSettings = useRef(false);

  // Existing project settings opens its own modal; leave no resource popup behind it.
  useEffect(() => {
    if (projectSettings) setOpen(null);
    else if (launchedSettings.current) {
      launchedSettings.current = false;
      requestAnimationFrame(() => triggers.current.settings?.focus());
    }
  }, [projectSettings]);
  useEffect(() => {
    if (open) panel.current?.focus();
  }, [open]);

  const openTool = (tool: Tool) => {
    if (tool === "settings") {
      launchedSettings.current = true;
      setOpen(null);
      openSpaceSettings(project.id);
      return;
    }
    setOpen((previous) => (previous === tool ? null : tool));
  };
  const close = () => {
    if (open) triggers.current[open]?.focus();
    setOpen(null);
  };
  const keyDown = (e: KeyboardEvent) => {
    // Portalled FileDialog events can bubble in React. Do not dismiss a memory editor with pending changes.
    if (
      !open ||
      e.defaultPrevented ||
      e.nativeEvent.isComposing ||
      !root.current?.contains(e.target as Node) ||
      e.key !== "Escape"
    )
      return;
    e.preventDefault();
    e.stopPropagation();
    close();
  };

  return (
    <div
      ref={root}
      className="space-workspace-tools"
      style={hidden ? { display: "none" } : undefined}
      onKeyDown={keyDown}
    >
      <div className="space-workspace-dock" role="group" aria-label="Space tools">
        <Tip label="Space tools" side="left" delay={250}>
          <button
            type="button"
            className="space-workspace-dock-button space-workspace-dock-label"
            ref={(el) => {
              triggers.current.workspace = el;
            }}
            aria-label={hub.label}
            aria-expanded={open === hub.id}
            aria-controls={open === hub.id ? panelId : undefined}
            onClick={() => openTool(hub.id)}
          >
            <SpaceToolIcon name="workspace" />
            <span>
              Space
              <br />
              tools
            </span>
          </button>
        </Tip>
        <div className="space-workspace-dock-divider" />
        {tools.map(({ id, label }) => (
          <Tip key={id} label={label} side="left" delay={250}>
            <button
              type="button"
              className="space-workspace-dock-button"
              ref={(el) => {
                triggers.current[id] = el;
              }}
              aria-label={label}
              aria-expanded={id === "settings" ? projectSettings === project.id : open === id}
              aria-controls={open === id ? panelId : undefined}
              aria-haspopup={id === "settings" ? "dialog" : undefined}
              onClick={() => openTool(id)}
            >
              <SpaceToolIcon name={id} />
            </button>
          </Tip>
        ))}
      </div>
      {current && (
        <section
          key={current.id}
          ref={panel}
          role="dialog"
          aria-modal={false}
          tabIndex={-1}
          id={panelId}
          aria-labelledby={titleId}
          className="space-workspace-panel"
        >
          <header className="flex shrink-0 items-center gap-2.5">
            <span className="space-workspace-heading-icon">
              <SpaceToolIcon name={current.id} />
            </span>
            <div className="min-w-0 flex-1">
              <div title={project.name} className="truncate text-[10px] uppercase tracking-[0.07em] text-text-3">
                {project.name}
              </div>
              <h2 id={titleId} className="m-0 text-[20px] font-[650] leading-tight tracking-[-.03em] text-text">
                {current.label}
              </h2>
            </div>
            <Button
              variant="outline"
              size="act"
              className="w-8 shrink-0"
              aria-label={`Close ${current.label}`}
              onClick={close}
            >
              <X />
            </Button>
          </header>
          <div className="space-workspace-panel-content">
            {project.offline && <Note>This Space's machine is offline. Connect it to view its resources.</Note>}
            {current.id === "workspace" ? (
              <SpaceToolHub project={project} open={openTool} />
            ) : current.id === "memory" ? (
              <SpaceMemoryPanel project={project} />
            ) : current.id === "settings" || project.offline ? null : current.id === "canvas" ||
              current.id === "artifacts" ? (
              <SpaceArtifactsPanel project={project} canvas={current.id === "canvas"} />
            ) : (
              <SpaceSkillsPanel project={project} />
            )}
          </div>
          <footer className="shrink-0 pt-3 text-[11px] text-text-3">Esc closes · No change to the conversation</footer>
        </section>
      )}
    </div>
  );
}

const hubDescriptions: Record<ResourceTool, string> = {
  canvas: "Shared documents",
  artifacts: "Files kept by Space chats",
  memory: "Space-scoped entries",
  skills: "Resource inventory",
  settings: "Execution & defaults",
};

// The labeled hub is an alternate way of reaching exactly the same five dock views, not another navigation
// rail. It performs no eager resource calls and presents no synthetic counts or approvals.
function SpaceToolHub({ project, open }: { project: SpaceRow; open: (tool: ResourceTool) => void }) {
  return (
    <>
      <Note>
        Shared work · {project.workdir.kind === "local" ? "This computer" : project.workdir.host || "Remote machine"} ·{" "}
        {project.offline ? "Offline" : "Online"}
      </Note>
      <div className="space-workspace-hub">
        {tools.map(({ id, label }) => (
          <button key={id} type="button" className="space-workspace-hub-card" onClick={() => open(id)}>
            <span className="flex items-center justify-between">
              <span className="space-workspace-hub-icon">
                <SpaceToolIcon name={id} />
              </span>
              <ChevronRight className="size-3 text-text-3" aria-hidden />
            </span>
            <span className="text-[12px] font-semibold">{label}</span>
            <span className="text-[10px] text-text-3">{hubDescriptions[id]}</span>
          </button>
        ))}
      </div>
    </>
  );
}

function SpaceMemoryPanel({ project }: { project: SpaceRow }) {
  const { data, error, reload } = useWorkspaceMemory({ space: project.id }, !project.offline);
  const [file, setFile] = useState<OpenFile | null>(null);
  const [naming, setNaming] = useState<string | null>(null);
  const opener = useRef<HTMLButtonElement | null>(null);
  const files = data?.files || [];
  const openFile = (path: string, editNow = false, facts?: string) => {
    const next = workspaceMemoryFile({ space: project.id }, path, editNow, facts);
    const write = next.write;
    // A live host-status change must neither discard the editor nor silently save onto another machine.
    setFile({
      ...next,
      write: async (text) => {
        if (useApp.getState().spaces.find((p) => p.id === project.id)?.offline)
          throw new Error("This Space's machine is offline. Reconnect before saving your changes.");
        await write?.(text);
      },
    });
  };
  return (
    <>
      {project.offline ? null : error ? (
        <div className="flex flex-col items-start gap-2">
          <Note>{error}</Note>
          <Button size="sm" onClick={() => void reload()}>
            Retry
          </Button>
        </div>
      ) : !data ? (
        <Note>Loading…</Note>
      ) : !data.enabled ? (
        <Note>Memory is off for this Space.</Note>
      ) : (
        <>
          <div className="flex flex-wrap items-center gap-2">
            <span className="flex-1 text-[11px] text-text-3">
              {plural(files.length, "shared entry", "shared entries")} · Scope: this Space
            </span>
            <Button
              size="sm"
              onClick={(e) => {
                opener.current = e.currentTarget;
                setNaming("");
              }}
            >
              New memory file
            </Button>
          </div>
          {naming !== null && (
            <form
              className="flex flex-wrap gap-2"
              onSubmit={(e) => {
                e.preventDefault();
                const name = naming.trim().replace(/^\/+/, "");
                if (!name) return;
                const path = /\.[a-z0-9]+$/i.test(name) ? name : `${name}.md`;
                setNaming(null);
                // Opening an existing entry follows its real read path, never an empty new draft.
                openFile(path, !files.some((f) => f.path === path));
              }}
            >
              <input
                autoFocus
                className="min-w-0 flex-1 rounded-sm border border-border-strong bg-bg px-2 py-1 text-text"
                aria-label="New memory file name"
                placeholder="topics/decisions.md"
                value={naming}
                onChange={(e) => setNaming(e.target.value)}
              />
              <Button size="sm" type="submit" disabled={!naming.trim()}>
                Create
              </Button>
              <Button size="sm" variant="ghost" onClick={() => setNaming(null)}>
                Cancel
              </Button>
            </form>
          )}
          {files.length ? (
            <ul className="space-memory-list" aria-label="Shared memory entries">
              {files.map((entry) => (
                <li key={entry.path}>
                  <button
                    type="button"
                    className="space-memory-row"
                    onClick={(e) => {
                      opener.current = e.currentTarget;
                      openFile(entry.path, false, `Memory · ${tokens(entry.tokens)} tokens`);
                    }}
                  >
                    <SpaceToolIcon name="memory" />
                    <span className="flex min-w-0 flex-1 flex-col gap-1">
                      <span className="truncate text-[12px]" title={entry.path}>
                        {entry.path}
                      </span>
                      <span className="text-[10px] text-text-3">{tokens(entry.tokens)} tokens</span>
                    </span>
                    <ChevronRight className="size-3 shrink-0 text-text-3" aria-hidden />
                  </button>
                </li>
              ))}
            </ul>
          ) : (
            <Note>No memory files yet.</Note>
          )}
        </>
      )}
      <FileDialog
        file={file}
        onClose={() => {
          setFile(null);
          if (!project.offline) void reload();
          requestAnimationFrame(() => opener.current?.focus());
        }}
      />
    </>
  );
}

const artifactKey = (a: ProjectArtifact) => JSON.stringify([a.made_by.session, a.id]);

function SpaceArtifactsPanel({ project, canvas }: { project: SpaceRow; canvas: boolean }) {
  const [list, setList] = useState<ProjectArtifact[] | null>(null);
  const [error, setError] = useState("");
  const [query, setQuery] = useState("");
  const [viewer, setViewer] = useState<string | null>(null);
  const opener = useRef<HTMLButtonElement | null>(null);
  const launch = (a: ProjectArtifact, trigger: HTMLButtonElement) => {
    opener.current = trigger;
    setViewer(artifactKey(a));
  };
  const closePreview = () => {
    setViewer(null);
    requestAnimationFrame(() => opener.current?.focus());
  };
  useEffect(() => {
    let live = true;
    let request = 0;
    const refresh = () => {
      const mine = ++request;
      const current = () => live && mine === request;
      void workspaceArtifacts({ space: project.id }).then(
        (rows) => {
          if (!current()) return;
          setList(rows);
          setError("");
          setViewer((key) => (key && rows.some((a) => artifactKey(a) === key) ? key : null));
        },
        (err) => current() && setError(String(err)),
      );
    };
    // The existing artifact store receives new/changed artifacts and refreshed other-chat lists.
    const unsubscribe = useArt.subscribe((next, previous) => {
      if (useApp.getState().spaceId !== project.id) return;
      if (next.list !== previous.list || next.others !== previous.others || next.missing !== previous.missing)
        refresh();
    });
    refresh();
    return () => {
      live = false;
      unsubscribe();
    };
  }, [project.id]);
  if (error && !list) return <Note>{error}</Note>;
  if (!list) return <Note>Loading…</Note>;
  const all = list
    .filter((a) => (canvas ? a.kind === "canvas" : a.kind !== "canvas"))
    .sort((a, b) => (b.updated || b.created) - (a.updated || a.created));
  const q = query.trim().toLowerCase();
  const visible = all.filter((a) => !q || a.title.toLowerCase().includes(q) || a.chat.toLowerCase().includes(q));
  const open = all.find((a) => artifactKey(a) === viewer);
  return (
    <>
      {error && <Note>Could not refresh resources: {error}</Note>}
      <Note>
        {plural(all.length, canvas ? "shared document" : "artifact", canvas ? "shared documents" : "artifacts")} ·
        Space-scoped
      </Note>
      {all.length ? (
        <SearchBox value={query} onChange={setQuery} label={canvas ? "Search canvases" : "Search artifacts"} />
      ) : null}
      {visible.length ? (
        canvas ? (
          <ul aria-label="Canvases" className="space-memory-list">
            {visible.map((a) => (
              <li key={artifactKey(a)}>
                <button
                  type="button"
                  className="space-canvas-row space-memory-row"
                  onClick={(e) => launch(a, e.currentTarget)}
                >
                  <span className="space-canvas-thumbnail">
                    <SpaceToolIcon name="canvas" />
                  </span>
                  <span className="flex min-w-0 flex-1 flex-col gap-1">
                    <span className="truncate text-[12px] font-medium" title={a.title}>
                      {a.title}
                    </span>
                    <span className="truncate text-[10px] text-text-3">
                      {a.gone ? "File missing" : timeText(a.updated || a.created)}
                    </span>
                  </span>
                  <ChevronRight className="size-3 shrink-0 text-text-3" aria-hidden />
                </button>
              </li>
            ))}
          </ul>
        ) : (
          <ul aria-label="Artifacts" className="m-0 grid list-none grid-cols-2 gap-2 p-0">
            {visible.map((a) => (
              <li key={artifactKey(a)}>
                <SpaceArtifactCard a={a} onOpen={(trigger) => launch(a, trigger)} />
              </li>
            ))}
          </ul>
        )
      ) : (
        <Note>
          {all.length
            ? "Nothing matches."
            : canvas
              ? "Canvases saved by the Space's chats and threads appear here."
              : "Files kept by the Space's chats and threads appear here."}
        </Note>
      )}
      {canvas && <Note>Canvas previews are read-only; the chat that made a canvas can update it.</Note>}
      {open && (
        <Dialog
          open
          title={open.title}
          describe={`${canvas ? "Canvas" : "Artifact"} preview from ${project.name}`}
          onClose={closePreview}
          className="w-[min(900px,calc(100vw-32px))]"
        >
          <div className="space-workspace-artifact-view rounded-md border border-border bg-bg">
            <ArtifactView key={JSON.stringify([artifactKey(open), open.hash])} a={open} ask={false} />
          </div>
        </Dialog>
      )}
    </>
  );
}

function SpaceArtifactCard({ a, onOpen }: { a: ProjectArtifact; onOpen: (trigger: HTMLButtonElement) => void }) {
  const [broken, setBroken] = useState(false);
  return (
    <button type="button" className="space-artifact-card" onClick={(e) => onOpen(e.currentTarget)}>
      <span className="space-artifact-thumb">
        {a.kind === "image" && !a.gone && !broken ? (
          <img src={mediaUrl(a.made_by.session, a.id)} alt="" loading="lazy" onError={() => setBroken(true)} />
        ) : (
          kindIcon(a.kind)
        )}
      </span>
      <span className="flex min-w-0 flex-col gap-1 px-2 py-2">
        <span className={cn("truncate text-[12px] font-semibold", a.gone && "line-through")} title={a.title}>
          {a.title}
        </span>
        <span className="truncate text-[10px] text-text-3">
          {a.gone ? "File missing" : `${KIND_NAME[a.kind]} · ${sizeText(a.size)}`}
        </span>
        <span className="truncate text-[10px] text-text-3" title={a.chat}>
          {a.chat} · {timeText(a.updated || a.created)}
        </span>
      </span>
    </button>
  );
}

function SpaceSkillsPanel({ project }: { project: SpaceRow }) {
  // Current backend's local inventory endpoints reject SSH projects. Do not present this machine's
  // resource list as if the Space used it. Remote inventory needs its own host-aware API.
  if (project.workdir.kind !== "local")
    return <Note>Skills & plugins inventory is not available for this remote machine in the current version.</Note>;
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <Note>Resources used by this Space's chats. This view does not change permissions.</Note>
      <h3 className="m-0 text-[15px] font-semibold">Skills</h3>
      <ProjectSkills p={project} scope={{ space: project.id }} />
      <h3 className="m-0 text-[15px] font-semibold">Plugins</h3>
      <ProjectPlugins p={project} scope={{ space: project.id }} />
    </div>
  );
}
