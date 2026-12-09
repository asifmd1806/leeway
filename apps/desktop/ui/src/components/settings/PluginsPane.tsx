// Settings > Plugins: plugins installed from marketplaces (Claude Code, Codex, Cursor, OpenCode or Leeway plugins),
// the marketplaces themselves, and the plugins built into Leeway. Marketplace actions go through one backend command,
// `plugin_market`, and take effect at once. Installing copies files only; a plugin's hooks run only after the person
// reads them here and presses Allow hooks. The built-in plugins are form fields, saved with Save.
import { ChevronDown, ChevronRight, MoreHorizontal, Search } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useFormContext } from "react-hook-form";
import { Facts } from "@/components/side/Workbench";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Tag } from "@/components/ui/misc";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/cn";
import { plural } from "@/lib/format";
import { invoke } from "@/lib/transport";
import { ask, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import type { Form } from "./form";
import { Help } from "./parts";

type MarketRow = { name: string; source: string; description: string; plugins: number; installed: number; error?: string | null };
type Listing = {
  name: string;
  marketplace: string;
  description: string;
  version?: string | null;
  installable: boolean;
  why_not?: string | null;
  installed_version?: string | null;
  enabled?: boolean | null;
};
type Summary = {
  description?: string;
  format_label?: string;
  skills?: string[];
  commands?: string[];
  agents?: string[];
  tools?: string[];
  mcp_servers?: string[];
  hooks?: string[];
  instructions?: string[];
  notes?: { detail: string }[];
};
type InstalledRow = {
  id: string;
  version?: string | null;
  format: string;
  enabled: boolean;
  has_hooks: boolean;
  hooks_allowed: boolean;
  summary?: Summary | null;
  error?: string | null;
};
type Data = { marketplaces: MarketRow[]; installed: InstalledRow[]; error?: string };
type Report = { id: string; hooks_waiting?: boolean; changed?: boolean };

const pmCall = <T,>(action: string, args: Record<string, unknown> = {}) => invoke<T>("plugin_market", { action, args });

function installedText(r: Report) {
  const hooks = r.hooks_waiting ? " Its hooks stay off until you allow them." : "";
  return `Installed ${r.id}. New sessions use it.${hooks}`;
}

const enter = (go: () => void) => (e: React.KeyboardEvent) => {
  if (e.key === "Enter") {
    e.preventDefault();
    go();
  }
};

function Group({ title, count, action, children }: { title: string; count?: number; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-2">
      <div className="flex items-center gap-2">
        <h3 className="m-0 flex items-baseline gap-2 text-[13px] font-semibold">
          {title}
          {count != null && <span className="font-normal text-text-3">{count}</span>}
        </h3>
        <span className="flex-1" />
        {action}
      </div>
      {children}
    </section>
  );
}

const List = ({ children }: { children: ReactNode }) => <div className="flex flex-col overflow-hidden rounded-md border border-border">{children}</div>;
const Nothing = ({ children }: { children: ReactNode }) => (
  <p className="m-0 rounded-md border border-dashed border-border-strong px-4 py-4 text-center text-[12.5px] text-text-3">{children}</p>
);

function More({ label, children, disabled }: { label: string; children: ReactNode; disabled?: boolean }) {
  return (
    <Menu>
      <MenuTrigger asChild>
        <Button size="icon" variant="ghost" aria-label={label} title="More" disabled={disabled}>
          <MoreHorizontal />
        </Button>
      </MenuTrigger>
      <MenuContent>{children}</MenuContent>
    </Menu>
  );
}

export function PluginsPane() {
  const [data, setData] = useState<Data | null>(null);
  const [browsing, setBrowsing] = useState<string | null>(null);
  const [listing, setListing] = useState<Listing[] | null>(null);
  const [filter, setFilter] = useState("");
  const [open, setOpen] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [source, setSource] = useState("");
  const [direct, setDirect] = useState("");
  const browsingRef = useRef(browsing);
  browsingRef.current = browsing;

  const refresh = async (show: string | null = browsingRef.current) => {
    let d: Data;
    try {
      d = await pmCall<Data>("list");
    } catch (e) {
      d = { marketplaces: [], installed: [], error: String(e) };
    }
    const keep = show && d.marketplaces.some((m) => m.name === show) ? show : null;
    let rows: Listing[] | null = null;
    if (keep) {
      try {
        rows = await pmCall<Listing[]>("browse", { name: keep });
      } catch (e) {
        toast(String(e), 8000);
        rows = [];
      }
    }
    setData(d);
    setBrowsing(keep);
    setListing(rows);
  };

  useEffect(() => {
    void refresh(null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Run an action with the pane's buttons off, then show the result and reload.
  const run = async <T,>(fn: () => Promise<T>, done?: string | ((r: T) => string), show?: string | null) => {
    setBusy(true);
    try {
      const r = await fn();
      if (done) toast(typeof done === "function" ? done(r) : done, 7000);
    } catch (e) {
      toast(String(e), 9000);
    } finally {
      await refresh(show === undefined ? browsingRef.current : show);
      setBusy(false);
    }
  };

  const browse = (name: string) => {
    setFilter("");
    void run(async () => undefined, undefined, browsing === name ? null : name);
  };

  const add = () => {
    const s = source.trim();
    if (!s) return;
    void run(
      async () => {
        const m = await pmCall<MarketRow>("add_marketplace", { source: s });
        setSource("");
        browsingRef.current = m.name; // browse it straight away
        return m;
      },
      (m) => `Added ${m.name} (${plural(m.plugins, "plugin", "plugins")}).`,
    );
  };

  const installDirect = () => {
    const spec = direct.trim();
    if (!spec) return;
    void run(async () => {
      const r = await pmCall<Report>("install", { spec });
      setDirect("");
      return r;
    }, installedText);
  };

  const shown = useMemo(() => {
    const q = filter.trim().toLowerCase();
    return (listing || []).filter((l) => !q || l.name.toLowerCase().includes(q) || l.description.toLowerCase().includes(q));
  }, [listing, filter]);

  return (
    <div className="flex flex-col gap-7">
      <Help>
        Plugins made for Claude Code, Codex, Cursor, OpenCode or Leeway. Their skills, commands (typed as /plugin:command), agents, MCP servers and instructions
        go to new sessions. Installing only copies files; a plugin's hooks run nothing until you allow them.
      </Help>

      <Group title="Installed" count={data?.installed.length}>
        {!data ? (
          <Nothing>Loading…</Nothing>
        ) : !data.installed.length ? (
          <Nothing>Nothing installed from a marketplace yet. Browse one below, or install from a folder or address.</Nothing>
        ) : (
          <List>
            {data.installed.map((r) => (
              <InstalledItem
                key={r.id}
                r={r}
                busy={busy}
                open={open === r.id}
                onToggle={() => setOpen(open === r.id ? null : r.id)}
                onEnable={() => void run(() => pmCall("set_enabled", { id: r.id, enabled: !r.enabled }), `${r.id} is ${r.enabled ? "off" : "on"} for new sessions.`)}
                onUpdate={() => void run(() => pmCall<Report>("update", { id: r.id }), (x) => (x.changed ? `Updated ${x.id}.` : `${x.id} is up to date.`))}
                onUninstall={async () => {
                  const ok = await ask(`Uninstall ${r.id}?`, "Its files and the data it kept are deleted. New sessions go without it.", "Uninstall");
                  if (ok) void run(() => pmCall("uninstall", { id: r.id }), `Uninstalled ${r.id}.`);
                }}
                onHooks={(allowed) => void run(() => pmCall("allow_hooks", { id: r.id, allowed }), allowed ? "Allowed. New sessions run its hooks." : "Its hooks are off.")}
              />
            ))}
          </List>
        )}
        <div className="flex gap-1.5">
          <input
            className="field min-w-0 flex-1"
            value={direct}
            disabled={busy}
            onChange={(e) => setDirect(e.target.value)}
            onKeyDown={enter(installDirect)}
            placeholder="Install from a folder, owner/repo, a git address or npm:package"
            aria-label="Install a plugin from a folder or address"
            spellCheck={false}
            autoComplete="off"
          />
          <Button disabled={busy || !direct.trim()} onClick={installDirect}>
            Install
          </Button>
        </div>
      </Group>

      <Group title="Marketplaces" count={data?.marketplaces.length}>
        {data && !data.marketplaces.length && <Nothing>No marketplace yet. Add one by its GitHub owner/repo, git address, folder or marketplace.json address.</Nothing>}
        {!!data?.marketplaces.length && (
          <List>
            {data.marketplaces.map((m) => (
              <div key={m.name} className="border-b border-border bg-bg last:border-b-0">
                <div className="flex items-center gap-3 px-4 py-3">
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="flex min-w-0 items-baseline gap-2">
                      <strong className="truncate text-[13.5px]">{m.name}</strong>
                      <span className="shrink-0 text-[12px] text-text-3">
                        {plural(m.plugins, "plugin", "plugins")}
                        {m.installed ? `, ${m.installed} installed` : ""}
                      </span>
                    </span>
                    {m.description && <span className="truncate text-[12.5px] text-text-2">{m.description}</span>}
                    <code className="truncate font-code text-[11.5px] text-text-3">{m.source}</code>
                    {m.error && <span className="text-[12.5px] text-text">{m.error}</span>}
                  </span>
                  <Button size="sm" variant={browsing === m.name ? "ghost" : "outline"} disabled={busy} onClick={() => browse(m.name)}>
                    {browsing === m.name ? "Hide" : "Browse"}
                  </Button>
                  <More label={`More for ${m.name}`} disabled={busy}>
                    <MenuItem onSelect={() => void run(() => pmCall("update_marketplace", { name: m.name }), `Updated ${m.name}.`)}>Update the list</MenuItem>
                    <MenuSep />
                    <MenuItem
                      danger
                      onSelect={async () => {
                        const ok = await ask(`Remove ${m.name}?`, "Plugins installed from it stay installed, but can't be updated until it is added again.", "Remove");
                        if (ok) void run(() => pmCall("remove_marketplace", { name: m.name }), `Removed ${m.name}.`);
                      }}
                    >
                      Remove
                    </MenuItem>
                  </More>
                </div>
                {browsing === m.name && (
                  <div className="flex flex-col border-t border-border bg-side">
                    {(listing?.length || 0) > 6 && (
                      <label className="flex items-center gap-2 border-b border-border px-4 py-2">
                        <Search className="size-3.5 text-text-3" />
                        <input
                          className="min-w-0 flex-1 bg-transparent text-[12.5px] outline-none"
                          placeholder={`Filter ${m.name}`}
                          value={filter}
                          onChange={(e) => setFilter(e.target.value)}
                          spellCheck={false}
                        />
                      </label>
                    )}
                    {!listing ? (
                      <p className="m-0 px-4 py-3 text-[12.5px] text-text-3">Loading…</p>
                    ) : !shown.length ? (
                      <p className="m-0 px-4 py-3 text-[12.5px] text-text-3">{filter ? "No plugin matches." : "This marketplace lists no plugins."}</p>
                    ) : (
                      shown.map((l) => (
                        <div key={`${l.marketplace}/${l.name}`} className="flex items-center gap-3 border-b border-border px-4 py-2.5 last:border-b-0">
                          <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                            <span className="flex flex-wrap items-baseline gap-2">
                              <strong className="text-[13px]">{l.name}</strong>
                              {l.version && <span className="text-[11.5px] text-text-3">v{l.version}</span>}
                            </span>
                            {l.description && <span className="text-[12.5px] text-text-2">{l.description}</span>}
                            {l.why_not && <span className="text-[12px] text-text-3">Can't be installed: {l.why_not}</span>}
                          </span>
                          {l.installed_version ? (
                            <Tag>{l.enabled ? "Installed" : "Installed, off"}</Tag>
                          ) : (
                            l.installable && (
                              <Button
                                size="sm"
                                variant="primary"
                                disabled={busy}
                                onClick={() => void run(() => pmCall<Report>("install", { spec: `${l.name}@${l.marketplace}` }), installedText)}
                              >
                                Install
                              </Button>
                            )
                          )}
                        </div>
                      ))
                    )}
                  </div>
                )}
              </div>
            ))}
          </List>
        )}
        <div className="flex gap-1.5">
          <input
            className="field min-w-0 flex-1"
            value={source}
            disabled={busy}
            onChange={(e) => setSource(e.target.value)}
            onKeyDown={enter(add)}
            placeholder="Add a marketplace: owner/repo, a git address, a folder or a marketplace.json address"
            aria-label="Add a marketplace"
            spellCheck={false}
            autoComplete="off"
          />
          <Button disabled={busy || !source.trim()} onClick={add}>
            Add
          </Button>
        </div>
      </Group>

      <BuiltIn />
      {data?.error && <p className="m-0 whitespace-pre-wrap text-[12.5px] text-text">{data.error}</p>}
    </div>
  );
}

function InstalledItem({
  r,
  busy,
  open,
  onToggle,
  onEnable,
  onUpdate,
  onUninstall,
  onHooks,
}: {
  r: InstalledRow;
  busy: boolean;
  open: boolean;
  onToggle: () => void;
  onEnable: () => void;
  onUpdate: () => void;
  onUninstall: () => void;
  onHooks: (allowed: boolean) => void;
}) {
  const s = r.summary || {};
  const waiting = r.has_hooks && !r.hooks_allowed;
  const parts = [
    s.skills?.length && plural(s.skills.length, "skill", "skills"),
    s.commands?.length && plural(s.commands.length, "command", "commands"),
    s.agents?.length && plural(s.agents.length, "agent", "agents"),
    s.mcp_servers?.length && plural(s.mcp_servers.length, "MCP server", "MCP servers"),
  ].filter(Boolean);
  return (
    <div className="border-b border-border bg-bg last:border-b-0">
      <div className="flex items-center gap-3 px-4 py-3">
        <button type="button" aria-expanded={open} onClick={onToggle} className="flex min-w-0 flex-1 items-start gap-2 text-left">
          {open ? <ChevronDown className="mt-[3px] size-3.5 shrink-0 text-text-3" /> : <ChevronRight className="mt-[3px] size-3.5 shrink-0 text-text-3" />}
          <span className="flex min-w-0 flex-col gap-0.5">
            <span className="flex min-w-0 flex-wrap items-baseline gap-2">
              <strong className={cn("text-[13.5px]", !r.enabled && "text-text-2")}>{r.id}</strong>
              {r.version && <span className="text-[11.5px] text-text-3">v{r.version}</span>}
              <Tag>{s.format_label || r.format}</Tag>
            </span>
            <span className="truncate text-[12.5px] text-text-2">
              {waiting ? "Hooks are off until you allow them. " : ""}
              {parts.join(", ") || s.description || ""}
            </span>
          </span>
        </button>
        <Switch on={r.enabled} onChange={onEnable} label={`${r.id} on for new sessions`} disabled={busy} />
        <More label={`More for ${r.id}`} disabled={busy}>
          <MenuItem onSelect={onUpdate}>Update</MenuItem>
          <MenuSep />
          <MenuItem danger onSelect={onUninstall}>
            Uninstall
          </MenuItem>
        </More>
      </div>
      {open && (
        <div className="flex flex-col gap-2.5 border-t border-border bg-side px-4 py-3 pl-[38px]">
          {s.description && <p className="m-0 text-[12.5px] text-text-2">{s.description}</p>}
          {r.error && <p className="m-0 text-[12.5px] text-text">{r.error}</p>}
          <Facts
            rows={[
              ["Skills", (s.skills || []).join(", ")],
              ["Commands", (s.commands || []).map((c) => `/${c}`).join(", ")],
              ["Agents", (s.agents || []).join(", ")],
              ["Tools", (s.tools || []).join(", ")],
              ["MCP servers", (s.mcp_servers || []).join(", ")],
              ["Instructions", (s.instructions || []).length ? plural(s.instructions!.length, "file", "files") : ""],
              ["Not used", (s.notes || []).map((n) => n.detail).join("; ")],
            ]}
          />
          {r.has_hooks && (
            <div className="flex flex-col items-start gap-1.5">
              <p className="m-0 text-[12.5px] text-text-2">
                {r.hooks_allowed ? "Its hooks run these commands on your computer:" : "Its hooks would run these commands on your computer. They are off until you allow them:"}
              </p>
              <pre className="m-0 w-full whitespace-pre-wrap rounded-sm border border-border bg-bg px-2.5 py-2 font-code text-[12px]">{(s.hooks || []).join("\n")}</pre>
              <Button size="sm" variant={r.hooks_allowed ? "outline" : "primary"} disabled={busy} onClick={() => onHooks(!r.hooks_allowed)}>
                {r.hooks_allowed ? "Stop hooks" : "Allow hooks"}
              </Button>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

// Leeway's own plugins, on or off for new sessions. Part of the settings form.
function BuiltIn() {
  const info = useApp((s) => s.info);
  const { watch, setValue } = useFormContext<Form>();
  const on = watch("plugins");
  if (!info?.plugins.length) return null;
  const toggle = (name: string) =>
    setValue("plugins", on.includes(name) ? on.filter((p) => p !== name) : [...on, name], { shouldDirty: true });
  return (
    <Group title="Built into Leeway" count={info.plugins.length}>
      <List>
        {info.plugins.map((p) => (
          <div key={p.name} className="flex items-center gap-3 border-b border-border bg-bg px-4 py-3 last:border-b-0">
            <span className="flex min-w-0 flex-1 flex-col gap-0.5">
              <strong className="text-[13.5px]">{p.name}</strong>
              <span className="text-[12.5px] text-text-2">{p.description}</span>
            </span>
            <Switch on={on.includes(p.name)} onChange={() => toggle(p.name)} label={`${p.name} on for new sessions`} />
          </div>
        ))}
      </List>
      <Help>These change with Save.</Help>
    </Group>
  );
}
