// The plugins view, in Settings > Plugins (plugins every session gets) and in a project's settings (plugins only that
// project's sessions get). One list of every plugin the added marketplaces offer, with search (by name, description,
// and the skills, commands and agents it holds), a marketplace filter and All / Installed; Add marketplace and Add
// plugin on the right. Clicking a plugin opens what it holds (skills,
// commands, agents, MCP servers, hooks) with its actions. A plugin's hooks run from the install on; Stop hooks
// turns them off.
import { MoreHorizontal, Plus, Search } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Menu, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Segmented, Tag } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/cn";
import { plural } from "@/lib/format";
import type { WorkspaceRow, WorkspaceScope } from "@/lib/types";
import { ask, refreshProjects, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import {
  idOf,
  pmCall,
  type InstalledRow,
  type Listing,
  type MarketData,
  type MarketRow,
  type Report,
  type Summary,
} from "./market";

// A plugin built into Leeway, switched on or off in Settings > Plugins (no `toggle`: shown only, in a project).
export type BuiltIn = { name: string; description: string; on: boolean; busy?: boolean; toggle?: () => void };

type Item = {
  key: string;
  name: string;
  marketplace: string | null;
  description: string;
  version?: string | null;
  // Its skills, commands and agents, which a search matches too.
  contents: string[];
  listing?: Listing;
  installed?: InstalledRow;
  builtIn?: BuiltIn;
};

type Which = "all" | "installed";

const ALL = "";

export function PluginBrowser({ scope, builtIns = [] }: { scope?: WorkspaceScope; builtIns?: BuiltIn[] }) {
  const projectId = scope?.project ?? scope?.space;
  const project = useApp((s) =>
    scope?.space !== undefined
      ? s.spaces.find((p) => p.id === scope.space)
      : scope?.project
        ? s.projects.find((p) => p.id === scope.project)
        : undefined,
  );
  const [data, setData] = useState<MarketData | null>(null);
  const [query, setQuery] = useState("");
  const [market, setMarket] = useState<string>(ALL);
  const [which, setWhich] = useState<Which>("all");
  // The first load opens on Installed when something is installed, so what's here shows first.
  const first = useRef(true);
  const [busy, setBusy] = useState(false);
  const [open, setOpen] = useState<string | null>(null);
  const [adding, setAdding] = useState<"marketplace" | "plugin" | null>(null);

  const refresh = async () => {
    try {
      const d = await pmCall<MarketData>("list");
      setData(d);
      if (first.current) {
        first.current = false;
        const mine = projectId
          ? d.installed.some((r) => (project?.plugins || []).includes(r.id))
          : d.installed.some((r) => !r.project_only) || builtIns.some((b) => b.on);
        if (mine) setWhich("installed");
      }
    } catch (e) {
      setData({ marketplaces: [], installed: [], available: [], error: String(e) });
    }
    if (projectId) await refreshProjects();
  };
  useEffect(() => {
    void refresh();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Run an action with the buttons off, then show the result and reload.
  const run = async <T,>(fn: () => Promise<T>, done?: string | ((r: T) => string)) => {
    setBusy(true);
    try {
      const r = await fn();
      if (done) toast(typeof done === "function" ? done(r) : done, 7000);
      return r;
    } catch (e) {
      toast(String(e), 9000);
      return undefined;
    } finally {
      await refresh();
      setBusy(false);
    }
  };

  const items = useMemo(() => {
    const installed = new Map((data?.installed || []).map((r) => [r.id, r]));
    const out: Item[] = [];
    const seen = new Set<string>();
    for (const l of data?.available || []) {
      const id = idOf(l.name, l.marketplace);
      seen.add(id);
      const r = installed.get(id);
      out.push({
        key: id,
        name: l.name,
        marketplace: l.marketplace,
        description: r?.summary?.description || l.description,
        version: r?.version || l.version,
        contents: r?.summary ? contents(r.summary) : l.contents || [],
        listing: l,
        installed: r,
      });
    }
    // Installed from a folder or address, or from a marketplace since removed.
    for (const r of data?.installed || []) {
      if (seen.has(r.id)) continue;
      out.push({
        key: r.id,
        name: r.name,
        marketplace: r.marketplace,
        description: r.summary?.description || "",
        version: r.version,
        contents: contents(r.summary || {}),
        installed: r,
      });
    }
    for (const b of builtIns)
      out.push({
        key: `builtin:${b.name}`,
        name: b.name,
        marketplace: null,
        description: b.description,
        contents: [],
        builtIn: b,
      });
    return out.sort((a, b) => a.name.localeCompare(b.name));
  }, [data, builtIns]);

  const ours = new Set(project?.plugins || []);
  const isInstalled = (it: Item) =>
    it.builtIn ? it.builtIn.on : projectId ? ours.has(it.key) : !!it.installed && !it.installed.project_only;

  const q = query.trim().toLowerCase();
  const shown = items.filter(
    (it) =>
      (which === "all" || isInstalled(it)) &&
      (market === ALL || (it.marketplace || "leeway") === market) &&
      (!q || [it.name, it.description, ...it.contents].some((x) => x.toLowerCase().includes(q))),
  );
  const markets = data?.marketplaces || [];
  const marketOptions = [
    { value: ALL, label: "All marketplaces" },
    ...markets.map((m) => ({ value: m.name, label: m.name })),
    ...(items.some((i) => i.marketplace === "local") && !markets.some((m) => m.name === "local")
      ? [{ value: "local", label: "local" }]
      : []),
    ...(builtIns.length ? [{ value: "leeway", label: "Leeway" }] : []),
  ];
  const current = open ? items.find((i) => i.key === open) || null : null;

  const install = (spec: string) =>
    run(
      () => pmCall<Report>("install", scope ? { spec, ...scope } : { spec }),
      (r) => `Installed ${r.id}${projectId && project ? ` for ${project.name}` : ""}.`,
    );

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <label className="flex min-w-[200px] flex-1 items-center gap-[7px] rounded-sm border border-border-strong bg-bg px-[9px] text-text-3 focus-within:border-text">
          <Search className="size-4 shrink-0" />
          <input
            type="search"
            value={query}
            placeholder="Search plugins"
            aria-label="Search plugins"
            spellCheck={false}
            onChange={(e) => setQuery(e.target.value)}
            className="flex-1 border-0 bg-transparent py-[7px] text-text outline-none"
          />
        </label>
        <Button disabled={busy} onClick={() => setAdding("marketplace")}>
          <Plus />
          Add marketplace
        </Button>
        <Button variant="primary" disabled={busy} onClick={() => setAdding("plugin")}>
          <Plus />
          Add plugin
        </Button>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <Segmented<Which>
          label="Which plugins"
          value={which}
          onChange={setWhich}
          options={[
            { value: "all", label: "All" },
            { value: "installed", label: "Installed" },
          ]}
        />
        <Select<string>
          value={market}
          onChange={setMarket}
          options={marketOptions}
          label="Marketplace"
          size="sm"
          className="min-w-[180px]"
        />
        <span className="flex-1" />
        {data && <span className="text-[12px] text-text-3">{plural(shown.length, "plugin", "plugins")}</span>}
      </div>

      <div className="flex flex-col overflow-hidden rounded-md border border-border">
        {!data ? (
          <p className="m-0 px-4 py-6 text-center text-[12.5px] text-text-3">Loading…</p>
        ) : !shown.length ? (
          <p className="m-0 px-4 py-6 text-center text-[12.5px] text-text-3">
            {q || market !== ALL
              ? which === "installed"
                ? "No installed plugin matches."
                : "No plugin matches."
              : which === "installed"
                ? "Nothing installed."
                : "No plugins. Add a marketplace."}
          </p>
        ) : (
          shown.map((it) => (
            <Row key={it.key} it={it} onOpen={() => setOpen(it.key)}>
              <Action it={it} projectId={projectId} ours={ours.has(it.key)} busy={busy} install={install} run={run} />
            </Row>
          ))
        )}
      </div>
      {markets
        .filter((m) => m.error)
        .map((m) => (
          <p key={m.name} className="m-0 whitespace-pre-wrap text-[12.5px] text-text-2">
            {m.name} can't be read: {m.error}
          </p>
        ))}
      {data?.error && <p className="m-0 whitespace-pre-wrap text-[12.5px] text-text-2">{data.error}</p>}

      {current && (
        <Details
          it={current}
          scope={scope}
          projectId={projectId}
          project={project}
          ours={ours.has(current.key)}
          busy={busy}
          install={install}
          run={run}
          onClose={() => setOpen(null)}
        />
      )}
      <AddMarketplace
        open={adding === "marketplace"}
        markets={markets}
        busy={busy}
        run={run}
        onAdded={() => setWhich("all")}
        onClose={() => setAdding(null)}
      />
      <AddPlugin open={adding === "plugin"} busy={busy} install={install} onClose={() => setAdding(null)} />
    </div>
  );
}

type Run = <T>(fn: () => Promise<T>, done?: string | ((r: T) => string)) => Promise<T | undefined>;

function Row({ it, onOpen, children }: { it: Item; onOpen: () => void; children: ReactNode }) {
  return (
    <div
      role="button"
      tabIndex={0}
      onClick={onOpen}
      onKeyDown={(e) => {
        if (e.key === "Enter" && e.target === e.currentTarget) onOpen();
      }}
      className="flex cursor-pointer items-center gap-3 border-b border-border bg-bg px-4 py-2.5 last:border-b-0 hover:bg-side"
    >
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="flex min-w-0 items-baseline gap-2">
          <strong className="truncate text-[13.5px]">{it.name}</strong>
          <span className="min-w-0 truncate text-[11.5px] text-text-3">{meta(it).join(" · ")}</span>
        </span>
        {it.description && <span className="truncate text-[12.5px] text-text-2">{it.description}</span>}
      </span>
      <span className="flex shrink-0 items-center gap-2" onClick={(e) => e.stopPropagation()}>
        {children}
      </span>
    </div>
  );
}

// The names a plugin's summary gives its skills, commands and agents.
const contents = (s: Summary) => [...(s.skills || []), ...(s.commands || []), ...(s.agents || [])];

// The small line beside a plugin's name: where it's from and, once installed, its version and what it holds.
function meta(it: Item): string[] {
  const out = [it.marketplace || "Leeway"];
  const r = it.installed;
  if (!r) return out;
  if (r.version) out.push(`v${r.version}`);
  const s = r.summary || {};
  const parts = [
    s.skills?.length ? plural(s.skills.length, "skill", "skills") : "",
    s.commands?.length ? plural(s.commands.length, "command", "commands") : "",
    s.agents?.length ? plural(s.agents.length, "agent", "agents") : "",
    s.mcp_servers?.length ? plural(s.mcp_servers.length, "MCP server", "MCP servers") : "",
  ].filter(Boolean);
  if (parts.length) out.push(parts.join(", "));
  return out;
}

// What a row offers on its right: a switch for a plugin on everywhere, Install for one that isn't installed here.
function Action({
  it,
  projectId,
  ours,
  busy,
  install,
  run,
}: {
  it: Item;
  projectId?: string;
  ours: boolean;
  busy: boolean;
  install: (spec: string) => void;
  run: Run;
}) {
  if (it.builtIn) return <BuiltInState b={it.builtIn} />;
  const r = it.installed;
  if (projectId) {
    if (ours) return <Tag>Installed</Tag>;
    if (r && !r.project_only && r.enabled) return <Tag>All projects</Tag>;
  } else if (r && !r.project_only) {
    return (
      <Switch
        on={r.enabled}
        disabled={busy}
        label={`${r.id} on`}
        onChange={() =>
          void run(
            () => pmCall("set_enabled", { id: r.id, enabled: !r.enabled }),
            `${r.id} is ${r.enabled ? "off" : "on"} for new sessions.`,
          )
        }
      />
    );
  }
  if (it.listing && !it.listing.installable) return <span className="text-[12px] text-text-3">Can't install</span>;
  return (
    <Button size="sm" disabled={busy} onClick={() => void install(it.key)}>
      Install
    </Button>
  );
}

function Details({
  it,
  scope,
  projectId,
  project,
  ours,
  busy,
  install,
  run,
  onClose,
}: {
  it: Item;
  projectId?: string;
  scope?: WorkspaceScope;
  project?: WorkspaceRow;
  ours: boolean;
  busy: boolean;
  install: (spec: string) => void;
  run: Run;
  onClose: () => void;
}) {
  const r = it.installed;
  const [preview, setPreview] = useState<{ summary?: Summary; error?: string } | null>(null);
  const key = it.key;
  const wanted = useRef(key);
  wanted.current = key;
  useEffect(() => {
    setPreview(null);
    if (it.builtIn || r?.summary || !it.listing) return;
    pmCall<Summary>("preview", { name: it.name, marketplace: it.marketplace })
      .then((summary) => wanted.current === key && setPreview({ summary }))
      .catch((e) => wanted.current === key && setPreview({ error: String(e) }));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, !!r?.summary]);
  const s: Summary = r?.summary || preview?.summary || {};
  const loading = !it.builtIn && !r?.summary && !!it.listing && !preview;
  const global = !!r && !r.project_only;

  const uninstall = async () => {
    if (!r) return;
    const ok = await ask(`Uninstall ${r.id}?`, "Its files and the data it kept are deleted.", "Uninstall");
    if (ok) {
      await run(() => pmCall("uninstall", { id: r.id }), `Uninstalled ${r.id}.`);
      onClose();
    }
  };
  const removeHere = () =>
    r &&
    scope &&
    void run(
      () => pmCall(scope.space !== undefined ? "remove_from_space" : "remove_from_project", { id: r.id, ...scope }),
      `Removed ${r.id} from ${project?.name || "the project"}.`,
    );

  const actions: ReactNode = it.builtIn ? (
    <BuiltInState b={it.builtIn} />
  ) : projectId ? (
    ours ? (
      <Button disabled={busy} onClick={removeHere}>
        Remove
      </Button>
    ) : global && r.enabled ? (
      <Tag>All projects</Tag>
    ) : it.listing && !it.listing.installable ? null : (
      <Button variant="primary" disabled={busy} onClick={() => void install(it.key)}>
        Install
      </Button>
    )
  ) : global ? (
    <Switch
      on={r.enabled}
      disabled={busy}
      label={`${r.id} on`}
      onChange={() => void run(() => pmCall("set_enabled", { id: r.id, enabled: !r.enabled }))}
    />
  ) : it.listing && !it.listing.installable ? null : (
    <Button variant="primary" disabled={busy} onClick={() => void install(it.key)}>
      Install
    </Button>
  );

  return (
    <Dialog open onClose={onClose} title={it.name} className="w-[min(640px,calc(100vw-32px))]">
      <div className="flex flex-col gap-4">
        <div className="flex items-start gap-3">
          <div className="flex min-w-0 flex-1 flex-col gap-1">
            <span className="flex flex-wrap items-center gap-2 text-[12px] text-text-3">
              <span>{it.marketplace || "Leeway"}</span>
              {(r?.version || it.version) && <span>v{r?.version || it.version}</span>}
            </span>
            {(s.description || it.description) && (
              <p className="m-0 text-[13px] text-text-2">{s.description || it.description}</p>
            )}
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            {actions}
            {r && (
              <Menu>
                <MenuTrigger asChild>
                  <Button size="icon" variant="ghost" aria-label={`More for ${r.id}`} disabled={busy}>
                    <MoreHorizontal />
                  </Button>
                </MenuTrigger>
                <MenuContent>
                  <MenuItem
                    onSelect={() =>
                      void run(
                        () => pmCall<Report>("update", { id: r.id }),
                        (x) => (x.changed ? `Updated ${x.id}.` : `${x.id} is up to date.`),
                      )
                    }
                  >
                    Update
                  </MenuItem>
                  <MenuSep />
                  <MenuItem danger onSelect={() => void uninstall()}>
                    Uninstall
                  </MenuItem>
                </MenuContent>
              </Menu>
            )}
          </div>
        </div>
        {it.listing?.why_not && <p className="m-0 text-[12.5px] text-text-2">Can't install: {it.listing.why_not}</p>}
        {r?.error && <p className="m-0 text-[12.5px] text-text">{r.error}</p>}
        {loading ? (
          <p className="m-0 text-[12.5px] text-text-3">Loading…</p>
        ) : preview?.error ? (
          <p className="m-0 text-[12.5px] text-text-3">{preview.error}</p>
        ) : (
          <div className="flex flex-col gap-3">
            <Part title="Skills" items={s.skills} />
            <Part title="Commands" items={(s.commands || []).map((c) => `/${c}`)} />
            <Part title="Agents" items={s.agents} />
            <Part title="Tools" items={s.tools} />
            <Part title="MCP servers" items={s.mcp_servers} />
            <Part title="Instructions" items={s.instructions} />
            <Part title="Not used" items={(s.notes || []).map((n) => n.detail)} />
          </div>
        )}
        {!!s.hooks?.length && (
          <div className="flex flex-col items-start gap-1.5">
            <span className="text-[12px] font-semibold text-text-2">Hooks</span>
            <pre className="m-0 w-full whitespace-pre-wrap rounded-sm border border-border bg-side px-2.5 py-2 font-code text-[12px]">
              {s.hooks.join("\n")}
            </pre>
            {r?.has_hooks && (
              <Button
                size="sm"
                variant={r.hooks_allowed ? "outline" : "primary"}
                disabled={busy}
                onClick={() =>
                  void run(
                    () => pmCall("allow_hooks", { id: r.id, allowed: !r.hooks_allowed }),
                    r.hooks_allowed ? "Its hooks are off." : "Allowed. New sessions run its hooks.",
                  )
                }
              >
                {r.hooks_allowed ? "Stop hooks" : "Allow hooks"}
              </Button>
            )}
          </div>
        )}
      </div>
    </Dialog>
  );
}

function BuiltInState({ b }: { b: BuiltIn }) {
  if (b.toggle) return <Switch on={b.on} disabled={b.busy} onChange={b.toggle} label={`${b.name} on`} />;
  return b.on ? <Tag>All projects</Tag> : <span className="text-[12px] text-text-3">Off</span>;
}

function Part({ title, items }: { title: string; items?: string[] }) {
  if (!items?.length) return null;
  return (
    <div className="flex flex-col gap-1.5">
      <span className="text-[12px] font-semibold text-text-2">
        {title} <span className="font-normal text-text-3">{items.length}</span>
      </span>
      <div className="flex flex-wrap gap-1.5">
        {items.map((x) => (
          <span key={x} className="rounded-sm border border-border bg-side px-2 py-0.5 font-code text-[12px]">
            {x}
          </span>
        ))}
      </div>
    </div>
  );
}

function Field({
  value,
  onChange,
  onEnter,
  placeholder,
  label,
}: {
  value: string;
  onChange: (v: string) => void;
  onEnter: () => void;
  placeholder: string;
  label: string;
}) {
  return (
    <input
      className="field w-full min-w-0 flex-1"
      value={value}
      autoFocus
      onChange={(e) => onChange(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          onEnter();
        }
      }}
      placeholder={placeholder}
      aria-label={label}
      spellCheck={false}
      autoComplete="off"
    />
  );
}

function AddMarketplace({
  open,
  markets,
  busy,
  run,
  onAdded,
  onClose,
}: {
  open: boolean;
  markets: MarketRow[];
  busy: boolean;
  run: Run;
  onAdded: () => void;
  onClose: () => void;
}) {
  const [source, setSource] = useState("");
  const add = async () => {
    const src = source.trim();
    if (!src) return;
    const m = await run(
      () => pmCall<MarketRow>("add_marketplace", { source: src }),
      (x) => `Added ${x.name} (${plural(x.plugins, "plugin", "plugins")}).`,
    );
    if (m) {
      setSource("");
      onAdded();
    }
  };
  return (
    <Dialog open={open} onClose={onClose} title="Marketplaces">
      <div className="flex flex-col gap-4">
        <div className="flex gap-1.5">
          <Field
            value={source}
            onChange={setSource}
            onEnter={() => void add()}
            placeholder="owner/repo, git address, folder or marketplace.json address"
            label="Marketplace"
          />
          <Button variant="primary" disabled={busy || !source.trim()} onClick={() => void add()}>
            Add
          </Button>
        </div>
        {!!markets.length && (
          <div className="flex flex-col overflow-hidden rounded-md border border-border">
            {markets.map((m) => (
              <div
                key={m.name}
                className="flex items-center gap-3 border-b border-border px-3.5 py-2.5 last:border-b-0"
              >
                <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span className="flex items-baseline gap-2">
                    <strong className="truncate text-[13px]">{m.name}</strong>
                    <span className="shrink-0 text-[11.5px] text-text-3">{plural(m.plugins, "plugin", "plugins")}</span>
                  </span>
                  <code className={cn("truncate font-code text-[11.5px] text-text-3")}>{m.source}</code>
                  {m.error && <span className="text-[12px] text-text">{m.error}</span>}
                  {m.skipped?.map((why) => (
                    <span key={why} className="text-[12px] text-text-2">
                      Left out: {why}
                    </span>
                  ))}
                </span>
                <Menu>
                  <MenuTrigger asChild>
                    <Button size="icon" variant="ghost" aria-label={`More for ${m.name}`} disabled={busy}>
                      <MoreHorizontal />
                    </Button>
                  </MenuTrigger>
                  <MenuContent>
                    <MenuItem
                      onSelect={() =>
                        void run(() => pmCall("update_marketplace", { name: m.name }), `Updated ${m.name}.`)
                      }
                    >
                      Update
                    </MenuItem>
                    <MenuSep />
                    <MenuItem
                      danger
                      onSelect={async () => {
                        const ok = await ask(
                          `Remove ${m.name}?`,
                          "Plugins installed from it stay installed.",
                          "Remove",
                        );
                        if (ok) void run(() => pmCall("remove_marketplace", { name: m.name }), `Removed ${m.name}.`);
                      }}
                    >
                      Remove
                    </MenuItem>
                  </MenuContent>
                </Menu>
              </div>
            ))}
          </div>
        )}
      </div>
    </Dialog>
  );
}

function AddPlugin({
  open,
  busy,
  install,
  onClose,
}: {
  open: boolean;
  busy: boolean;
  install: (spec: string) => Promise<unknown>;
  onClose: () => void;
}) {
  const [spec, setSpec] = useState("");
  const go = async () => {
    const s = spec.trim();
    if (!s) return;
    const r = await install(s);
    if (r) {
      setSpec("");
      onClose();
    }
  };
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="Add plugin"
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={busy || !spec.trim()} onClick={() => void go()}>
            Install
          </Button>
        </>
      }
    >
      <Field
        value={spec}
        onChange={setSpec}
        onEnter={() => void go()}
        placeholder="Folder, owner/repo, git address or npm:package"
        label="Plugin"
      />
    </Dialog>
  );
}
