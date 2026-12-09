// Settings > Plugins: marketplaces, and plugins made for Claude Code, Codex, OpenCode or Leeway installed from them.
// Every action goes through one backend command, `plugin_market`. Installing copies files only; a plugin's hooks run
// only after the person reads them here and presses Allow hooks.
import { useEffect, useRef, useState } from "react";
import { Facts } from "@/components/side/Workbench";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { invoke } from "@/lib/transport";
import { ask } from "@/store/app";
import { toast } from "@/store/toast";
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
  const hooks = r.hooks_waiting ? " Its hooks are off until you allow them below." : "";
  return `Installed ${r.id}. New sessions use it.${hooks}`;
}

const cardClass = "flex flex-col gap-2 rounded-md border border-border bg-bg px-3.5 py-3";

export function PluginsPane() {
  const [data, setData] = useState<Data | null>(null);
  const [browsing, setBrowsing] = useState<string | null>(null);
  const [listing, setListing] = useState<Listing[]>([]);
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
    let rows: Listing[] = [];
    if (keep) {
      try {
        rows = await pmCall<Listing[]>("browse", { name: keep });
      } catch (e) {
        toast(String(e), 8000);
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

  const add = () => {
    const s = source.trim();
    if (!s) return;
    // Browse the new marketplace straight away.
    void run(async () => {
      const m = await pmCall<MarketRow>("add_marketplace", { source: s });
      setSource("");
      browsingRef.current = m.name;
      return m;
    }, (m) => `Added ${m.name} (${m.plugins} plugins).`);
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

  const enter = (go: () => void) => (e: React.KeyboardEvent) => {
    if (e.key === "Enter") {
      e.preventDefault();
      go();
    }
  };

  return (
    <div className="flex flex-col gap-3">
      <Help>
        Plugins made for Claude Code, Codex, OpenCode or Leeway, from their marketplaces. Their skills, commands (typed as /plugin:command), agents, MCP servers and
        instructions go to new sessions. Installing only copies files; a plugin's hooks run nothing until you allow them.
      </Help>

      <h4 className="m-0 mt-1 text-[13px] font-semibold">Marketplaces</h4>
      <div className="flex gap-1.5">
        <input
          className="field min-w-0 flex-1"
          value={source}
          disabled={busy}
          onChange={(e) => setSource(e.target.value)}
          onKeyDown={enter(add)}
          placeholder="owner/repo, a git address, a folder or a marketplace.json address"
          spellCheck={false}
          autoComplete="off"
        />
        <Button disabled={busy} onClick={add}>
          Add
        </Button>
      </div>
      <div className="flex flex-col gap-2.5">
        {!data ? (
          <p className="m-0 text-[12.5px] text-text-3">Loading…</p>
        ) : !data.marketplaces.length ? (
          <p className="m-0 text-[12.5px] text-text-3">No marketplace yet. Add one by its GitHub owner/repo, git address, folder or marketplace.json address.</p>
        ) : (
          data.marketplaces.map((m) => (
            <div key={m.name} className={cardClass}>
              <div className="flex items-center gap-2.5">
                <div className="flex min-w-0 flex-1 flex-wrap items-baseline gap-2">
                  <strong className="text-[14px]">{m.name}</strong>
                  <span className="text-[12px] text-text-3">
                    {m.plugins} plugins · {m.installed} installed · {m.source}
                  </span>
                </div>
                <div className="flex gap-1.5">
                  <Button size="sm" disabled={busy} onClick={() => void run(async () => undefined, undefined, browsing === m.name ? null : m.name)}>
                    {browsing === m.name ? "Hide" : "Browse"}
                  </Button>
                  <Button size="sm" disabled={busy} onClick={() => void run(() => pmCall("update_marketplace", { name: m.name }), `Updated ${m.name}.`)}>
                    Update
                  </Button>
                  <Button
                    variant="danger"
                    size="sm"
                    disabled={busy}
                    onClick={async () => {
                      const ok = await ask(`Remove ${m.name}?`, "Plugins installed from it stay installed, but can't be updated until it is added again.", "Remove");
                      if (ok) void run(() => pmCall("remove_marketplace", { name: m.name }), `Removed ${m.name}.`);
                    }}
                  >
                    Remove
                  </Button>
                </div>
              </div>
              {m.description && <p className="m-0 text-[13px] text-text-2">{m.description}</p>}
              {m.error && <p className="m-0 text-[12.5px] text-text">{m.error}</p>}
            </div>
          ))
        )}
      </div>

      {browsing && (
        <div className="flex flex-col">
          <h4 className="m-0 mb-1.5 text-[13px] font-semibold">In {browsing}</h4>
          {listing.map((l) => (
            <div key={`${l.marketplace}/${l.name}`} className="flex items-center gap-2.5 border-t border-border py-1.5">
              <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                <div className="flex flex-wrap items-baseline gap-2">
                  <strong className="text-[13.5px]">{l.name}</strong>
                  {l.version && <span className="text-[12px] text-text-3">v{l.version}</span>}
                  {l.installed_version && <Tag>{l.enabled ? "Installed" : "Installed, off"}</Tag>}
                </div>
                {l.description && <span className="text-[12.5px] text-text-3">{l.description}</span>}
                {l.why_not && <span className="text-[12.5px] text-text-3">Can't be installed: {l.why_not}</span>}
              </div>
              {l.installable && !l.installed_version && (
                <Button
                  variant="primary"
                  size="sm"
                  disabled={busy}
                  onClick={() => void run(() => pmCall<Report>("install", { spec: `${l.name}@${l.marketplace}` }), installedText)}
                >
                  Install
                </Button>
              )}
            </div>
          ))}
        </div>
      )}

      <h4 className="m-0 mt-1 text-[13px] font-semibold">Installed</h4>
      <div className="flex flex-col gap-2.5">
        {data && !data.installed.length && <p className="m-0 text-[12.5px] text-text-3">No plugins installed from a marketplace.</p>}
        {data?.installed.map((r) => {
          const s = r.summary || {};
          return (
            <div key={r.id} className={cn(cardClass, r.enabled && "border-border-strong")}>
              <div className="flex items-center gap-2.5">
                <div className="flex min-w-0 flex-1 flex-wrap items-baseline gap-2">
                  <strong className="text-[14px]">{r.id}</strong>
                  {r.version && <span className="text-[12px] text-text-3">v{r.version}</span>}
                  <Tag>{s.format_label || r.format}</Tag>
                  {!r.enabled && <Tag>Off</Tag>}
                </div>
                <div className="flex gap-1.5">
                  <Button size="sm" disabled={busy} onClick={() => void run(() => pmCall("set_enabled", { id: r.id, enabled: !r.enabled }))}>
                    {r.enabled ? "Turn off" : "Turn on"}
                  </Button>
                  <Button
                    size="sm"
                    disabled={busy}
                    onClick={() => void run(() => pmCall<Report>("update", { id: r.id }), (x) => (x.changed ? `Updated ${x.id}.` : `${x.id} is up to date.`))}
                  >
                    Update
                  </Button>
                  <Button
                    variant="danger"
                    size="sm"
                    disabled={busy}
                    onClick={async () => {
                      const ok = await ask(`Uninstall ${r.id}?`, "Its files and the data it kept are deleted. New sessions go without it.", "Uninstall");
                      if (ok) void run(() => pmCall("uninstall", { id: r.id }), `Uninstalled ${r.id}.`);
                    }}
                  >
                    Uninstall
                  </Button>
                </div>
              </div>
              {s.description && <p className="m-0 text-[13px] text-text-2">{s.description}</p>}
              {r.error && <p className="m-0 text-[12.5px] text-text">{r.error}</p>}
              <Facts
                rows={[
                  ["Skills", (s.skills || []).join(", ")],
                  ["Commands", (s.commands || []).map((c) => `/${c}`).join(", ")],
                  ["Agents", (s.agents || []).join(", ")],
                  ["Tools", (s.tools || []).join(", ")],
                  ["MCP servers", (s.mcp_servers || []).join(", ")],
                  ["Instructions", (s.instructions || []).length ? `${s.instructions!.length} file(s)` : ""],
                  ["Not used", (s.notes || []).map((n) => n.detail).join("; ")],
                ]}
              />
              {r.has_hooks && (
                <div className="mt-1 flex flex-col items-start gap-1.5">
                  <p className="m-0 text-[12.5px] text-text-3">
                    {r.hooks_allowed
                      ? "Its hooks run these commands on your computer:"
                      : "Its hooks would run these commands on your computer. They are off until you allow them:"}
                  </p>
                  <pre className="m-0 w-full whitespace-pre-wrap rounded-sm border border-border bg-surface px-2.5 py-2 font-code text-[12px]">
                    {(s.hooks || []).join("\n")}
                  </pre>
                  {r.hooks_allowed ? (
                    <Button size="sm" disabled={busy} onClick={() => void run(() => pmCall("allow_hooks", { id: r.id, allowed: false }), "Its hooks are off.")}>
                      Stop hooks
                    </Button>
                  ) : (
                    <Button
                      size="sm"
                      disabled={busy}
                      onClick={() => void run(() => pmCall("allow_hooks", { id: r.id, allowed: true }), "Allowed. New sessions run its hooks.")}
                    >
                      Allow hooks
                    </Button>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>
      <div className="flex gap-1.5">
        <input
          className="field min-w-0 flex-1"
          value={direct}
          disabled={busy}
          onChange={(e) => setDirect(e.target.value)}
          onKeyDown={enter(installDirect)}
          placeholder="Or install without a marketplace: a folder, owner/repo, a git address or npm:package"
          spellCheck={false}
          autoComplete="off"
        />
        <Button disabled={busy} onClick={installDirect}>
          Install
        </Button>
      </div>
      {data?.error && <p className="m-0 whitespace-pre-wrap text-[12.5px] text-text">{data.error}</p>}
    </div>
  );
}
