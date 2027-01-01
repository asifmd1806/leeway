// A project's settings: the MCP servers its sessions connect to and the plugins its sessions load, beside the ones
// every session gets. Changes are saved at once and reach the project's next session, and a resumed one.
import { MoreHorizontal, Plus } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { create } from "zustand";
import { ContextCard } from "@/components/pages/ProjectExtras";
import { PluginBrowser, type BuiltIn } from "@/components/plugins/PluginBrowser";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Menu, MenuContent, MenuItem, MenuTrigger } from "@/components/ui/menu";
import { Segmented, Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { folderLabel } from "@/lib/format";
import { invoke, WEB } from "@/lib/transport";
import type { McpInfo, SpaceRow, WorkspaceScope } from "@/lib/types";
import { ask, MCP_RETRIES, refreshProjects, useApp } from "@/store/app";
import { toast } from "@/store/toast";

type Tab = "mcp" | "plugins" | "space";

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
  const scope: WorkspaceScope = owner === "space" ? { space: id } : { project: id };
  const current = owner === "project" && tab === "space" ? "mcp" : tab;
  const spaceAvailable = !!space;
  const readOnlySpace = !!space && (space.offline || space.workdir.kind !== "local");
  return (
    <Dialog
      open
      onClose={close}
      title={`${project.name} settings`}
      className="h-[min(86vh,760px)] w-[min(820px,calc(100vw-32px))]"
    >
      <div className="flex flex-col gap-4">
        {!readOnlySpace && (
          <Segmented<Tab>
            label={space ? "Space settings" : "Project settings"}
            value={current}
            onChange={(t) => useProjectSettings.setState({ tab: t })}
            options={[
              ...(spaceAvailable ? [{ value: "space" as const, label: "Space" }] : []),
              { value: "mcp", label: "MCP servers" },
              { value: "plugins", label: "Plugins" },
            ]}
          />
        )}
        {space && (current === "space" || readOnlySpace) ? (
          <SpaceSettingsDetails project={space} />
        ) : current === "mcp" ? (
          <McpServers key={`${owner}:${id}`} scope={scope} />
        ) : (
          <ProjectPlugins scope={scope} />
        )}
      </div>
    </Dialog>
  );
}

// Machine and folder belong to the Space's existing execution boundary. No relocation, resource fallback,
// or independent model setting is invented here: ContextCard already owns the scoped model override.
function SpaceSettingsDetails({ project }: { project: SpaceRow }) {
  const local = project.workdir.kind === "local";
  return (
    <section aria-label="Space settings" className="flex min-w-0 flex-col gap-4">
      <div className="rounded-md border border-border p-4">
        <h3 className="m-0 mb-3 text-[15px] font-semibold">Execution context</h3>
        <dl className="m-0 grid grid-cols-[max-content_minmax(0,1fr)] gap-x-4 gap-y-3 text-[13px]">
          <dt className="text-text-3">Machine</dt>
          <dd className="m-0 [overflow-wrap:anywhere]">
            {local ? "This computer" : project.workdir.host || "Remote machine"} ·{" "}
            {project.offline ? "Offline" : "Online"}
          </dd>
          <dt className="text-text-3">Workspace folder</dt>
          <dd className="m-0 font-code text-[12px] [overflow-wrap:anywhere]">{folderLabel(project.workdir)}</dd>
          <dt className="text-text-3">Workbench</dt>
          <dd className="m-0 [overflow-wrap:anywhere]">{project.workbench || "None selected"}</dd>
          <dt className="text-text-3">Model override</dt>
          <dd className="m-0 [overflow-wrap:anywhere]">{project.model || "Machine default"}</dd>
        </dl>
        <p className="mb-0 mt-3 text-[12px] text-text-3">
          The execution machine, folder and workbench are read-only here.
        </p>
      </div>
      {!project.offline && local ? (
        <div className="flex min-w-0 flex-col gap-2">
          <h3 className="m-0 text-[15px] font-semibold">Model defaults</h3>
          <ContextCard p={project} scope={{ space: project.id }} />
          <p className="m-0 text-[12px] text-text-3">Changes apply to this Space's new chats.</p>
        </div>
      ) : (
        <p className="m-0 text-[13px] text-text-3">
          {project.offline
            ? "Connect the Space's machine to view its settings."
            : "Remote model and resource editing is not available here. No fallback to this computer."}
        </p>
      )}
    </section>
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
          {rows ? `${list.length} ${list.length === 1 ? "server" : "servers"}` : ""}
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
