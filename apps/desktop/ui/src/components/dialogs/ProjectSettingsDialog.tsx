// A project's settings: the MCP servers its sessions connect to and the plugins its sessions load, beside the ones
// every session gets. Changes are saved at once and reach the project's next session, and a resumed one.
import { Box, Check, ChevronLeft, ChevronRight, FileText, Link2, MoreHorizontal, Plus, Puzzle } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { create } from "zustand";
import { FileDialog, type OpenFile } from "@/components/side/FileDialog";
import { workspaceMemoryFile } from "@/store/projectMemory";
import { workspacePage, type ProjectContext } from "@/store/projectPage";
import { SpaceResourceSettings } from "./SpaceResources";
import { PluginBrowser, type BuiltIn } from "@/components/plugins/PluginBrowser";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Menu, MenuContent, MenuItem, MenuTrigger } from "@/components/ui/menu";
import { Segmented, Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { invoke, WEB } from "@/lib/transport";
import type { McpInfo, SpaceRow, WorkspaceScope } from "@/lib/types";
import { ask, MCP_RETRIES, refreshProjects, updateWorkspace, useApp } from "@/store/app";
import { toast } from "@/store/toast";

type Tab = "mcp" | "plugins" | "space" | "models" | "context";

export const useProjectSettings = create<{ id: string | null; owner: "space" | "project"; tab: Tab }>(() => ({
  id: null,
  owner: "project",
  tab: "mcp",
}));

export const openProjectSettings = (id: string, tab: Tab = "mcp") =>
  useProjectSettings.setState({ id, owner: "project", tab });
export const openSpaceSettings = (id: string, tab: Tab = "space") =>
  useProjectSettings.setState({ id, owner: "space", tab });

const close = () => useProjectSettings.setState({ id: null });

export function ProjectSettingsDialog() {
  const { id, tab, owner } = useProjectSettings();
  const space = useApp((s) => (owner === "space" && id ? s.spaces.find((p) => p.id === id) : undefined));
  const legacy = useApp((s) => (owner === "project" && id ? s.projects.find((p) => p.id === id) : undefined));
  const project = space ?? legacy;
  if (!id || !project) return null;
  if (space) return <SpaceSettings key={id} project={space} tab={tab} />;
  const scope: WorkspaceScope = { project: id };
  const current = tab === "plugins" ? "plugins" : "mcp";
  return (
    <Dialog
      open
      onClose={close}
      title={`${project.name} settings`}
      className="h-[min(86vh,760px)] w-[min(820px,calc(100vw-32px))]"
    >
      <div className="flex flex-col gap-4">
        <Segmented<Tab>
          label="Project settings"
          value={current}
          onChange={(t) => useProjectSettings.setState({ tab: t })}
          options={[
            { value: "mcp", label: "MCP servers" },
            { value: "plugins", label: "Plugins" },
          ]}
        />
        {current === "mcp" ? <McpServers key={id} scope={scope} /> : <ProjectPlugins scope={scope} />}
      </div>
    </Dialog>
  );
}

const spaceSections = [
  { id: "models", title: "Models", Icon: Box },
  { id: "context", title: "Context", Icon: FileText },
  { id: "mcp", title: "MCP", Icon: Link2 },
  { id: "plugins", title: "Skills & plugins", Icon: Puzzle },
] as const;
function SpaceSettings({ project, tab }: { project: SpaceRow; tab: Tab }) {
  const section = spaceSections.find((s) => s.id === tab);
  const unavailable = project.offline || project.workdir.kind !== "local";
  return (
    <Dialog
      open
      onClose={close}
      title={
        section ? (
          <span className="flex items-center gap-2">
            <Button
              variant="ghost"
              size="act"
              className="-ml-1"
              aria-label="Back to Space settings"
              onClick={() => useProjectSettings.setState({ tab: "space" })}
            >
              <ChevronLeft />
            </Button>
            {section.title}
          </span>
        ) : (
          `${project.name} settings`
        )
      }
      describe={section?.title ?? `${project.name} settings`}
      className={section ? "w-[min(620px,calc(100vw-32px))]" : "w-[min(560px,calc(100vw-32px))]"}
    >
      {!section ? (
        <nav aria-label="Space settings" className="flex flex-col divide-y divide-border">
          {spaceSections.map(({ id, title, Icon }) => (
            <button
              key={id}
              type="button"
              className="flex items-center gap-4 px-2 py-4 text-left font-semibold hover:bg-surface-2 rounded-sm"
              onClick={() => useProjectSettings.setState({ tab: id })}
            >
              <Icon className="size-5 text-text-2" />
              <span className="flex-1">{title}</span>
              <ChevronRight className="size-4 text-text-3" />
            </button>
          ))}
        </nav>
      ) : unavailable ? (
        <p role="status" className="m-0 text-[13px] text-text-2">
          {project.offline
            ? "Connect the Space's machine to use these settings."
            : "Remote settings aren't available here. No local resources will be substituted."}
        </p>
      ) : section.id === "mcp" ? (
        <McpServers key={project.id} scope={{ space: project.id }} />
      ) : section.id === "plugins" ? (
        <SpaceResourceSettings key={project.id} project={project} />
      ) : (
        <SpaceContext key={`${project.id}:${section.id}`} project={project} models={section.id === "models"} />
      )}
    </Dialog>
  );
}

function SpaceContext({ project, models }: { project: SpaceRow; models: boolean }) {
  const scope = { space: project.id };
  const [data, setData] = useState<ProjectContext | null>(null);
  const [error, setError] = useState("");
  const [revision, setRevision] = useState(0);
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [file, setFile] = useState<OpenFile | null>(null);
  useEffect(() => {
    let live = true;
    workspacePage<ProjectContext>({ space: project.id }, "context").then(
      (d) => {
        if (live) {
          setData(d);
          setError("");
        }
      },
      (e) => {
        if (live) setError(String(e));
      },
    );
    return () => {
      live = false;
    };
  }, [project.id, project.model, revision]);
  const pick = async (value: string) => {
    if (busy || value === data?.project_model) return;
    setBusy(true);
    setError("");
    try {
      await updateWorkspace(scope, { model: value });
      setData(await workspacePage<ProjectContext>(scope, "context"));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  if (!data)
    return (
      <div role="status" className="flex flex-col items-start gap-2 text-[13px] text-text-2">
        {error || "Loading…"}
        {error && (
          <Button size="sm" onClick={() => setRevision((n) => n + 1)}>
            Retry
          </Button>
        )}
      </div>
    );
  const selected = data.project_model || data.model;
  const groups = new Map<string, typeof data.models>();
  for (const m of data.models) {
    if (
      !m.value ||
      m.unlisted ||
      ![m.name, m.model, m.provider, m.value].join(" ").toLowerCase().includes(query.toLowerCase().trim())
    )
      continue;
    groups.set(m.provider, [...(groups.get(m.provider) || []), m]);
  }
  const agents = data.agents_md;
  const mem = data.memory_md;
  const openAgents = () =>
    setFile({
      name: "AGENTS.md",
      path: agents.path,
      facts: agents.path,
      text: agents.text ?? "",
      editNow: !agents.exists,
      write: async (text) => {
        setData(await workspacePage<ProjectContext>(scope, "save_instructions", { path: agents.path, text }));
      },
    });
  return (
    <div className="flex flex-col gap-3">
      {error && (
        <p role="alert" className="m-0 text-[13px] text-text-2">
          {error}
        </p>
      )}
      {models ? (
        <>
          <label className="flex flex-col gap-2 font-semibold text-[13px]">
            Model for new chats
            <input
              className="field font-normal"
              aria-label="Search models"
              placeholder="Search models"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
          </label>
          {!data.models.some((m) => m.value === selected && !m.unlisted) && selected && (
            <p role="status" className="m-0 text-[12px] text-text-3">
              {selected} is not currently offered by this machine. Choose an available model.
            </p>
          )}
          {[...groups].map(([provider, choices]) => (
            <section key={provider} className="flex flex-col gap-1">
              <h3 className="m-0 text-[12px] font-medium text-text-3">{provider}</h3>
              {choices.map((m) => (
                <button
                  key={m.value}
                  type="button"
                  aria-pressed={m.value === selected}
                  disabled={busy}
                  onClick={() => void pick(m.value)}
                  className={cn(
                    "flex items-center gap-3 rounded-md border px-3 py-2 text-left hover:bg-surface-2",
                    m.value === selected ? "border-border-strong bg-surface-2" : "border-transparent",
                  )}
                >
                  <span className="flex min-w-0 flex-1 flex-col">
                    <span className="font-medium">{m.name || m.model}</span>
                    <span className="text-[12px] text-text-3">{m.model}</span>
                  </span>
                  {m.value === selected && <Check className="size-4" />}
                </button>
              ))}
            </section>
          ))}
          {!groups.size && <p className="m-0 text-[13px] text-text-3">No available models match.</p>}
        </>
      ) : (
        <div className="flex flex-col divide-y divide-border">
          <ContextEntry name="AGENTS.md" label="Instructions" exists={agents.exists} onOpen={openAgents} />
          <ContextEntry
            name="MEMORY.md"
            label="Memory"
            exists={!!mem?.exists}
            onOpen={
              mem
                ? () =>
                    setFile({ ...workspaceMemoryFile(scope, "MEMORY.md", !mem.exists, mem.path), name: "MEMORY.md" })
                : undefined
            }
          />
        </div>
      )}
      <FileDialog
        file={file}
        onClose={() => {
          setFile(null);
          setRevision((n) => n + 1);
        }}
      />
    </div>
  );
}
function ContextEntry({
  name,
  label,
  exists,
  onOpen,
}: {
  name: string;
  label: string;
  exists: boolean;
  onOpen?: () => void;
}) {
  return (
    <div className="flex items-center gap-3 px-2 py-3">
      <FileText className="size-5 text-text-2 shrink-0" />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="font-medium">{name}</span>
        <span className="text-[12px] text-text-3">{label}</span>
      </span>
      {onOpen ? (
        <Button variant="ghost" size="sm" aria-label={`${exists ? "Open" : "Create"} ${name}`} onClick={onOpen}>
          {exists ? "Open" : "Create"}
        </Button>
      ) : (
        <span className="text-[12px] text-text-3">Memory off</span>
      )}
    </div>
  );
}

// Leeway's own plugins are on or off for every project (Settings > Plugins), so here they're shown only.
function ProjectPlugins({ scope }: { scope: WorkspaceScope }) {
  const info = useApp((s) => s.info);
  const builtIns = useMemo<BuiltIn[]>(() => {
    const on = info?.settings.plugins || [];
    return (info?.plugins || []).map((p) => ({ name: p.name, description: p.description, on: on.includes(p.name) }));
  }, [info]);
  return (
    <PluginBrowser
      key={scope.space ? `space:${scope.space}` : `project:${scope.project}`}
      scope={scope}
      builtIns={builtIns}
    />
  );
}

// ---- MCP servers ----------------------------------------------------------------------------------------------------

type Row = McpInfo & { from: string; enabled: boolean; entry?: { command?: string; args?: string[]; url?: string } };

const mcp = (scope: WorkspaceScope, action: string, args: Record<string, unknown>) =>
  invoke<Row[]>(scope.space !== undefined ? "space_mcp" : "project_mcp", { action, args: { ...args, ...scope } });

/** The first part of an error, short enough for one line ("could not start npx: …" → "could not start npx"). */
function shortReason(e?: string | null) {
  const line = (e || "").split("\n")[0].trim();
  const cut = line.indexOf(": ");
  const head = cut >= 8 ? line.slice(0, cut) : line;
  return head.length > 60 ? `${head.slice(0, 59)}…` : head;
}

function status(m: Row) {
  const c = m.connection;
  if (!m.enabled) return "Off";
  if (m.signing_in) return "Finish signing in in your browser…";
  if (c?.state === "reconnecting") return `Reconnecting, try ${c.attempt} of ${MCP_RETRIES}…`;
  if (c?.state === "disconnected") return c.error ? `Disconnected: ${shortReason(c.error)}` : "Disconnected";
  if (m.signs_in && !m.signed_in) return "Needs a sign-in";
  if (c?.state === "connected") return "Connected";
  return m.signs_in ? "Signed in, not running" : "Not running";
}

function dot(m: Row) {
  const state = m.connection?.state;
  if (state === "connected") return "bg-text";
  if (state === "reconnecting") return "animate-pulse bg-text-3";
  if (state === "disconnected") return "border border-text";
  if (m.signs_in && !m.signed_in) return "border border-text-3";
  return "bg-border-strong";
}

// Where a server comes from, for the ones the project doesn't own.
function origin(from: string) {
  if (from === "config") return "Machine configuration";
  const [kind, name] = from.split(":");
  if (kind === "plugin") return `Plugin ${name}`;
  if (kind === "workbench") return `Workbench ${name}`;
  return from;
}

// "npx -y @scope/server --flag 'a b'" → ["npx", "-y", "@scope/server", "--flag", "a b"].
function words(line: string) {
  return (line.match(/"[^"]*"|'[^']*'|\S+/g) || []).map((w) => w.replace(/^(["'])(.*)\1$/, "$2"));
}

export function McpServers({ scope }: { scope: WorkspaceScope }) {
  const info = useApp((s) => s.info);
  const [rows, setRows] = useState<Row[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [adding, setAdding] = useState(false);

  useEffect(() => {
    let live = true;
    mcp(scope, "list", {})
      .then((r) => {
        if (!live) return;
        setRows(r);
        setError(null);
      })
      .catch((e) => {
        if (live) setError(String(e));
      });
    return () => {
      live = false;
    };
    // A connection's health or a sign-in changes `info`: read the rows again.
  }, [scope.project, scope.space, info]);

  const run = async (action: string, args: Record<string, unknown>, done?: string) => {
    setBusy(true);
    try {
      const r = await mcp(scope, action, args);
      if (Array.isArray(r)) setRows(r);
      if (done) toast(done);
      if (action === "add" || action === "remove") void refreshProjects();
      return true;
    } catch (e) {
      toast(String(e), 8000);
      return false;
    } finally {
      setBusy(false);
    }
  };

  const signIn = async (name: string) => {
    setBusy(true);
    try {
      const url = await invoke<string | null>(scope.space !== undefined ? "space_mcp" : "project_mcp", {
        action: "login",
        args: { ...scope, name },
      });
      if (url) setRows((rs) => (rs || []).map((m) => (m.name === name ? { ...m, signing_in: true } : m)));
      if (url && WEB) toast("If no browser tab opened, check the terminal where leeway serve runs.", 8000);
    } catch (e) {
      toast(String(e), 8000);
    } finally {
      setBusy(false);
    }
  };

  const remove = async (name: string) => {
    if (await ask(`Remove ${name}?`, "The project's new sessions won't connect to it.", "Remove"))
      void run("remove", { name }, `Removed ${name}.`);
  };

  const list = [...(rows || [])].sort(
    (a, b) =>
      Number(b.from === "project" || b.from === "space") - Number(a.from === "project" || a.from === "space") ||
      a.name.localeCompare(b.name),
  );

  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center">
        <span className="text-[12px] text-text-3">
          {scope.space === undefined && rows ? `${list.length} ${list.length === 1 ? "server" : "servers"}` : ""}
        </span>
        <span className="flex-1" />
        <Button variant="primary" disabled={busy} onClick={() => setAdding(true)}>
          <Plus />
          Add server
        </Button>
      </div>
      <div className="flex flex-col overflow-hidden rounded-md border border-border">
        {!rows ? (
          <p className="m-0 px-4 py-6 text-center text-[12.5px] text-text-3">{error || "Loading…"}</p>
        ) : !list.length ? (
          <p className="m-0 px-4 py-6 text-center text-[12.5px] text-text-3">No MCP servers.</p>
        ) : (
          list.map((m) => (
            <div
              key={m.name}
              className="flex items-center gap-3 border-b border-border bg-bg px-4 py-3 last:border-b-0"
            >
              <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                <span className="flex min-w-0 items-center gap-2">
                  <strong className="truncate text-[13.5px]">{m.name}</strong>
                  {m.from !== "project" && m.from !== "space" && <Tag>{origin(m.from)}</Tag>}
                  {m.signs_in && <Tag>Sign-in</Tag>}
                </span>
                {m.entry && (
                  <code className="truncate font-code text-[11.5px] text-text-3">
                    {m.entry.url || [m.entry.command, ...(m.entry.args || [])].join(" ")}
                  </code>
                )}
                <span
                  className="flex items-center gap-1.5 text-[12.5px] text-text-2"
                  title={m.connection?.error || undefined}
                >
                  <span className={cn("size-1.5 shrink-0 rounded-full", dot(m))} />
                  <span className="truncate">{status(m)}</span>
                </span>
              </span>
              {m.connection?.state === "disconnected" && (
                <Button
                  size="sm"
                  disabled={busy}
                  onClick={() => void run("retry", { name: m.name }, `Reconnected to ${m.name}.`)}
                >
                  Retry
                </Button>
              )}
              {m.signs_in && (
                <Button
                  size="sm"
                  variant={m.signed_in ? "outline" : "primary"}
                  disabled={busy || !!m.signing_in}
                  onClick={() =>
                    void (m.signed_in ? run("logout", { name: m.name }, `Signed out of ${m.name}.`) : signIn(m.name))
                  }
                >
                  {m.signed_in ? "Sign out" : "Sign in"}
                </Button>
              )}
              {(m.from === "project" || m.from === "space") && (
                <Menu>
                  <MenuTrigger asChild>
                    <Button size="icon" variant="ghost" aria-label={`More for ${m.name}`} disabled={busy}>
                      <MoreHorizontal />
                    </Button>
                  </MenuTrigger>
                  <MenuContent>
                    <MenuItem danger onSelect={() => void remove(m.name)}>
                      Remove
                    </MenuItem>
                  </MenuContent>
                </Menu>
              )}
            </div>
          ))
        )}
      </div>
      <AddServer
        open={adding}
        busy={busy}
        onClose={() => setAdding(false)}
        add={(name, entry) => run("add", { name, entry }, `Added ${name}.`)}
      />
    </div>
  );
}

type Kind = "command" | "url";

function AddServer({
  open,
  busy,
  onClose,
  add,
}: {
  open: boolean;
  busy: boolean;
  onClose: () => void;
  add: (name: string, entry: Record<string, unknown>) => Promise<boolean>;
}) {
  const [name, setName] = useState("");
  const [kind, setKind] = useState<Kind>("command");
  const [value, setValue] = useState("");
  const ready = !!name.trim() && !!value.trim();
  const save = async () => {
    if (!ready) return;
    const w = words(value.trim());
    const entry = kind === "url" ? { url: value.trim() } : { command: w[0], args: w.slice(1) };
    if (await add(name.trim(), entry)) {
      setName("");
      setValue("");
      onClose();
    }
  };
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="Add MCP server"
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={busy || !ready} onClick={() => void save()}>
            Add
          </Button>
        </>
      }
    >
      <form
        className="flex flex-col gap-3"
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        <label className="flex flex-col gap-1.5">
          <span className="text-[12px] font-semibold text-text-2">Name</span>
          <input
            className="field"
            value={name}
            autoFocus
            spellCheck={false}
            autoComplete="off"
            onChange={(e) => setName(e.target.value)}
            placeholder="github"
          />
        </label>
        <Segmented<Kind>
          label="How it runs"
          value={kind}
          onChange={setKind}
          options={[
            { value: "command", label: "Command" },
            { value: "url", label: "URL" },
          ]}
        />
        <input
          className="field font-code"
          value={value}
          spellCheck={false}
          autoComplete="off"
          aria-label={kind === "url" ? "URL" : "Command"}
          onChange={(e) => setValue(e.target.value)}
          placeholder={kind === "url" ? "https://example.com/mcp" : "npx -y @modelcontextprotocol/server-github"}
        />
        <button type="submit" hidden />
      </form>
    </Dialog>
  );
}
