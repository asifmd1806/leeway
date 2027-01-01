import { ChevronRight, X } from "lucide-react";
import { useEffect, useId, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { openProjectSettings, useProjectSettings } from "@/components/dialogs/ProjectSettingsDialog";
import { ContextCard, ProjectPlugins, ProjectSkills } from "@/components/pages/ProjectExtras";
import { SearchBox } from "@/components/pages/common";
import { ArtifactView, kindIcon, timeText } from "@/components/side/Artifacts";
import { BlockBody, canvasPage, type CanvasPage } from "@/components/side/Canvas";
import { FileDialog, type OpenFile } from "@/components/side/FileDialog";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { folderLabel, plural, tokens } from "@/lib/format";
import { Markdown } from "@/lib/markdown";
import { mediaUrl } from "@/lib/transport";
import type { Project, ProjectArtifact } from "@/lib/types";
import { useApp } from "@/store/app";
import { KIND_NAME, projectArtifacts, sizeText } from "@/store/artifacts";
import { projectMemoryFile, useProjectMemory } from "@/store/projectMemory";
import { projectPage } from "@/store/projectPage";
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
export function SpaceWorkspaceDock({ project }: { project: Project }) {
  const session = useApp((s) => s.sessionId);
  const activity = useApp((s) => s.activityOpen);
  if (project.kind === "bot" || activity) return null;
  return <WorkspaceTools key={JSON.stringify([project.id, session])} project={project} />;
}

function WorkspaceTools({ project }: { project: Project }) {
  const [open, setOpen] = useState<Tool | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLElement>(null);
  const triggers = useRef<Partial<Record<Tool, HTMLButtonElement | null>>>({});
  const titleId = useId();
  const panelId = useId();
  const projectSettings = useProjectSettings((s) => s.id);
  const current = allTools.find((tool) => tool.id === open);

  // Existing project settings opens its own modal; leave no resource popup behind it.
  useEffect(() => {
    if (projectSettings) setOpen(null);
  }, [projectSettings]);
  useEffect(() => {
    if (open) panel.current?.focus();
  }, [open]);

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
    <div ref={root} className="space-workspace-tools" onKeyDown={keyDown}>
      <div className="space-workspace-dock" role="group" aria-label="Space tools">
        <Tip label="Space tools" side="left" delay={250}>
          <button
            type="button"
            className="space-workspace-dock-button space-workspace-dock-label"
            ref={(el) => { triggers.current.workspace = el; }}
            aria-label={hub.label}
            aria-expanded={open === hub.id}
            aria-controls={open === hub.id ? panelId : undefined}
            onClick={() => setOpen((previous) => previous === hub.id ? null : hub.id)}
          >
            <SpaceToolIcon name="workspace" />
            <span>Space<br />tools</span>
          </button>
        </Tip>
        <div className="space-workspace-dock-divider" />
        {tools.map(({ id, label }) => (
          <Tip key={id} label={label} side="left" delay={250}>
            <button
              type="button"
              className="space-workspace-dock-button"
              ref={(el) => { triggers.current[id] = el; }}
              aria-label={label}
              aria-expanded={open === id}
              aria-controls={open === id ? panelId : undefined}
              onClick={() => setOpen((previous) => previous === id ? null : id)}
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
              <div title={project.name} className="truncate text-[10px] uppercase tracking-[0.07em] text-text-3">{project.name}</div>
              <h2 id={titleId} className="m-0 text-[20px] font-[650] leading-tight tracking-[-.03em] text-text">{current.label}</h2>
            </div>
            <Button variant="outline" size="act" className="w-8 shrink-0" aria-label={`Close ${current.label}`} onClick={close}>
              <X />
            </Button>
          </header>
          <div className="space-workspace-panel-content">
            {project.offline && <Note>This Space's machine is offline. Connect it to view its resources.</Note>}
            {current.id === "workspace" ? (
              <SpaceToolHub project={project} open={setOpen} />
            ) : current.id === "settings" ? (
              <SpaceSettingsPanel project={project} />
            ) : project.offline ? null : current.id === "memory" ? (
              <SpaceMemoryPanel project={project} />
            ) : current.id === "canvas" || current.id === "artifacts" ? (
              <SpaceArtifactsPanel project={project} canvas={current.id === "canvas"} />
            ) : (
              <SpaceSkillsPanel project={project} />
            )}
          </div>
          <footer className="shrink-0 pt-3 text-[11px] text-text-3">
            Esc closes · No change to the conversation
          </footer>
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
function SpaceToolHub({ project, open }: { project: Project; open: (tool: ResourceTool) => void }) {
  return (
    <>
      <Note>Shared work · {project.workdir.kind === "local" ? "This computer" : project.workdir.host || "Remote machine"} · {project.offline ? "Offline" : "Online"}</Note>
      <div className="space-workspace-hub">
        {tools.map(({ id, label }) => (
          <button key={id} type="button" className="space-workspace-hub-card" onClick={() => open(id)}>
            <span className="flex items-center justify-between">
              <span className="space-workspace-hub-icon"><SpaceToolIcon name={id} /></span>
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

type Preview = { path: string; text: string | null; error: string };

function SpaceMemoryPanel({ project }: { project: Project }) {
  const { data, error, reload } = useProjectMemory(project.id);
  const [chosen, setChosen] = useState<string | null>(null);
  const [preview, setPreview] = useState<Preview | null>(null);
  const [file, setFile] = useState<OpenFile | null>(null);
  const [naming, setNaming] = useState<string | null>(null);
  const [editBusy, setEditBusy] = useState(false);
  const [editError, setEditError] = useState("");
  const editRequest = useRef(0);
  const files = data?.files || [];
  const selected = data?.enabled && !error ? files.find((f) => f.path === chosen) || files[0] : undefined;
  const path = selected?.path;
  const current = preview?.path === path ? preview : null;
  useEffect(() => {
    let live = true;
    setPreview(null);
    setEditError("");
    setEditBusy(false);
    if (path) {
      projectPage<string>(project.id, "memory_read", { path }).then(
        (text) => live && setPreview({ path, text, error: "" }),
        (err) => live && setPreview({ path, text: null, error: String(err) }),
      );
    }
    return () => {
      live = false;
      editRequest.current++;
    };
  }, [project.id, path, data]);
  const edit = async () => {
    if (!path || editBusy) return;
    const request = ++editRequest.current;
    setEditBusy(true);
    setEditError("");
    try {
      // Read the current file, not the (possibly truncated or out-of-date) preview, before entering edit mode.
      const text = await projectPage<string>(project.id, "memory_read", { path });
      if (editRequest.current === request) {
        setFile({
          ...projectMemoryFile(project.id, path),
          text,
          read: undefined,
          editNow: true,
        });
      }
    } catch (err) {
      if (editRequest.current === request) setEditError(String(err));
    } finally {
      if (editRequest.current === request) setEditBusy(false);
    }
  };
  if (error) {
    return <div className="flex flex-col items-start gap-2"><Note>{error}</Note><Button size="sm" onClick={() => void reload()}>Retry</Button></div>;
  }
  if (!data) return <Note>Loading…</Note>;
  if (!data.enabled) return <Note>Memory is off for this Space.</Note>;
  return (
    <>
      <div className="flex flex-wrap items-center gap-2">
        <span className="flex-1 text-[11px] text-text-3">{plural(files.length, "shared entry", "shared entries")} · Scope: this Space</span>
        <Button size="sm" onClick={() => setNaming("")}>New memory file</Button>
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
            setFile(projectMemoryFile(project.id, path, true));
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
          <Button size="sm" type="submit" disabled={!naming.trim()}>Create</Button>
          <Button size="sm" variant="ghost" onClick={() => setNaming(null)}>Cancel</Button>
        </form>
      )}
      {files.length ? (
        <ul className="space-memory-list" aria-label="Shared memory entries">
          {files.map((entry) => (
            <li key={entry.path}>
              <button
                type="button"
                className="space-memory-row"
                aria-current={entry.path === path ? "true" : undefined}
                onClick={() => {
                  if (entry.path !== path) {
                    editRequest.current++;
                    setChosen(entry.path);
                  }
                }}
              >
                <SpaceToolIcon name="memory" />
                <span className="flex min-w-0 flex-1 flex-col gap-1">
                  <span className="truncate text-[12px]" title={entry.path}>{entry.path}</span>
                  <span className="text-[10px] text-text-3">{tokens(entry.tokens)} tokens</span>
                </span>
                <ChevronRight className="size-3 shrink-0 text-text-3" aria-hidden />
              </button>
            </li>
          ))}
        </ul>
      ) : <Note>No memory files yet.</Note>}
      {selected && (
        <div className="space-memory-preview">
          <h3 className="m-0 text-[15px] font-semibold [overflow-wrap:anywhere]">{selected.path}</h3>
          <div className="space-memory-preview-body">
            {!current ? <Note>Loading entry…</Note> : current.error ? <Note>{current.error}</Note> :
              current.text ? <Markdown text={current.text.slice(0, 4000)} className="text-[12px] leading-[1.7]" /> : <Note>Empty file.</Note>}
            {(current?.text?.length || 0) > 4000 && <Note>Preview shortened. Open memory to read the whole file.</Note>}
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Button size="sm" variant="primary" onClick={() => setFile(projectMemoryFile(project.id, selected.path))}>Open memory</Button>
            <Button size="sm" disabled={editBusy || current?.text == null} onClick={() => void edit()}>{editBusy ? "Opening…" : "Edit entry"}</Button>
          </div>
          {editError && <Note>{editError}</Note>}
        </div>
      )}
      <FileDialog file={file} onClose={() => { setFile(null); void reload(); }} />
    </>
  );
}

const artifactKey = (a: ProjectArtifact) => JSON.stringify([a.made_by.session, a.id]);

function SpaceArtifactsPanel({ project, canvas }: { project: Project; canvas: boolean }) {
  const [list, setList] = useState<ProjectArtifact[] | null>(null);
  const [error, setError] = useState("");
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<string | null>(null);
  const [viewer, setViewer] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    projectArtifacts(project.id).then(
      (rows) => live && setList(rows),
      (err) => live && setError(String(err)),
    );
    return () => { live = false; };
  }, [project.id]);
  if (error) return <Note>{error}</Note>;
  if (!list) return <Note>Loading…</Note>;
  const all = list
    .filter((a) => (canvas ? a.kind === "canvas" : a.kind !== "canvas"))
    .sort((a, b) => (b.updated || b.created) - (a.updated || a.created));
  const q = query.trim().toLowerCase();
  const visible = all.filter((a) => !q || a.title.toLowerCase().includes(q) || a.chat.toLowerCase().includes(q));
  const picked = visible.find((a) => artifactKey(a) === selected) || visible[0];
  const open = all.find((a) => artifactKey(a) === viewer);
  if (open) {
    return (
      <div className="flex min-w-0 flex-col gap-2">
        <Button size="sm" className="self-start" onClick={() => setViewer(null)}>← All {canvas ? "canvases" : "artifacts"}</Button>
        <div className="space-workspace-artifact-view rounded-md border border-border bg-bg">
          <ArtifactView key={artifactKey(open)} a={open} ask={false} />
        </div>
      </div>
    );
  }
  return (
    <>
      <Note>{plural(all.length, canvas ? "shared document" : "artifact", canvas ? "shared documents" : "artifacts")} · Space-scoped</Note>
      {all.length ? (
        <SearchBox value={query} onChange={setQuery} label={canvas ? "Search canvases" : "Search artifacts"} />
      ) : null}
      {visible.length ? (
        canvas ? (
          <ul aria-label="Canvases" className="space-memory-list">
            {visible.map((a) => (
              <li key={artifactKey(a)}>
                <button type="button" className="space-canvas-row space-memory-row"
                  aria-current={a === picked ? "true" : undefined}
                  onClick={() => setSelected(artifactKey(a))}
                >
                  <span className="space-canvas-thumbnail"><SpaceToolIcon name="canvas" /></span>
                  <span className="flex min-w-0 flex-1 flex-col gap-1">
                    <span className="truncate text-[12px] font-medium" title={a.title}>{a.title}</span>
                    <span className="truncate text-[10px] text-text-3">{a.gone ? "File missing" : timeText(a.updated || a.created)}</span>
                  </span>
                  <ChevronRight className="size-3 shrink-0 text-text-3" aria-hidden />
                </button>
              </li>
            ))}
          </ul>
        ) : (
          <ul aria-label="Artifacts" className="m-0 grid list-none grid-cols-2 gap-2 p-0">
            {visible.map((a) => <li key={artifactKey(a)}><SpaceArtifactCard a={a} selected={a === picked} onSelect={() => setSelected(artifactKey(a))} /></li>)}
          </ul>
        )
      ) : (
        <Note>{all.length ? "Nothing matches." : canvas ? "Canvases saved by the Space's chats and threads appear here." : "Files kept by the Space's chats and threads appear here."}</Note>
      )}
      {picked && (
        <div className="space-memory-preview">
          <h3 className="m-0 text-[15px] font-semibold [overflow-wrap:anywhere]">{picked.title}</h3>
          {canvas && !picked.gone ? (
            <SpaceCanvasPreview key={artifactKey(picked)} a={picked} />
          ) : (
            <Note>{picked.gone ? "File missing" : `${picked.chat} · ${KIND_NAME[picked.kind]} · ${timeText(picked.updated || picked.created)}`}</Note>
          )}
          <Button variant="primary" size="sm" className="self-start" onClick={() => setViewer(artifactKey(picked))}>{canvas ? "Open canvas" : "Open artifact"}</Button>
          {canvas && <Note>Canvas previews are read-only; the chat that made a canvas can update it.</Note>}
        </div>
      )}
    </>
  );
}

function SpaceCanvasPreview({ a }: { a: ProjectArtifact }) {
  const [data, setData] = useState<CanvasPage | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    canvasPage(a.made_by.session, a.id).then(
      (page) => live && setData(page),
      (err) => live && setError(String(err)),
    );
    return () => { live = false; };
  }, [a.made_by.session, a.id, a.hash]);
  const blocks = data?.blocks.filter((b) => ["markdown", "callout", "facts", "checklist"].includes(b.type)).slice(0, 2) || [];
  return (
    <div className="space-memory-preview-body space-canvas-preview">
      {error ? <Note>{error}</Note> : !data ? <Note>Loading canvas…</Note> : blocks.length ? (
        blocks.map((b) => <div key={b.id}>{b.title && <p className="mb-1 mt-0 text-[12px] font-semibold">{b.title}</p>}<BlockBody b={{ ...b, text: b.text?.slice(0, 2000), items: b.items?.slice(0, 8) }} /></div>)
      ) : <Note>Open the canvas to view its contents.</Note>}
    </div>
  );
}

function SpaceArtifactCard({ a, selected, onSelect }: { a: ProjectArtifact; selected: boolean; onSelect: () => void }) {
  const [broken, setBroken] = useState(false);
  return (
    <button type="button" className="space-artifact-card" aria-current={selected ? "true" : undefined} onClick={onSelect}>
      <span className="space-artifact-thumb">
        {a.kind === "image" && !a.gone && !broken ? (
          <img src={mediaUrl(a.made_by.session, a.id)} alt="" loading="lazy" onError={() => setBroken(true)} />
        ) : kindIcon(a.kind)}
      </span>
      <span className="flex min-w-0 flex-col gap-1 px-2 py-2">
        <span className={cn("truncate text-[12px] font-semibold", a.gone && "line-through")} title={a.title}>{a.title}</span>
        <span className="truncate text-[10px] text-text-3">{a.gone ? "File missing" : `${KIND_NAME[a.kind]} · ${sizeText(a.size)}`}</span>
        <span className="truncate text-[10px] text-text-3" title={a.chat}>{a.chat} · {timeText(a.updated || a.created)}</span>
      </span>
    </button>
  );
}

function SpaceSkillsPanel({ project }: { project: Project }) {
  // Current backend's local inventory endpoints reject SSH projects. Do not present this machine's
  // resource list as if the Space used it. Remote inventory needs its own host-aware API.
  if (project.workdir.kind !== "local")
    return <Note>Skills & plugins inventory is not available for this remote machine in the current version.</Note>;
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <Note>Resources used by this Space's chats. Existing shared installation and permissions remain unchanged.</Note>
      <h3 className="m-0 text-[15px] font-semibold">Skills</h3>
      <ProjectSkills p={project} />
      <h3 className="m-0 text-[15px] font-semibold">Plugins</h3>
      <ProjectPlugins p={project} />
    </div>
  );
}

function SpaceSettingsPanel({ project }: { project: Project }) {
  const local = project.workdir.kind === "local";
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <dl className="space-workspace-settings">
        <dt>Machine</dt><dd>{local ? "This computer" : project.workdir.host || "Remote machine"} · {project.offline ? "Offline" : "Online"}</dd>
        <dt>Folder</dt><dd className="font-code text-[12px]">{folderLabel(project.workdir)}</dd>
        <dt>Workbench</dt><dd>{project.workbench || "None selected"}</dd>
        <dt>Model override</dt><dd>{project.model || "Machine default"}</dd>
      </dl>
      <Note>Changing the execution machine or folder is not part of the floating tools.</Note>
      {!project.offline && local ? (
        <>
          <ContextCard p={project} />
          <div className="flex flex-wrap gap-2">
            <Button size="sm" onClick={() => openProjectSettings(project.id, "plugins")}>Manage plugins</Button>
            <Button size="sm" onClick={() => openProjectSettings(project.id, "mcp")}>MCP servers</Button>
          </div>
        </>
      ) : !local && <Note>Remote model and resource editing is not available here; no fallback to this computer.</Note>}
    </div>
  );
}
