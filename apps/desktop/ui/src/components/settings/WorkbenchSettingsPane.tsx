import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/cn";
import { invoke, WEB } from "@/lib/transport";
import type { McpInfo } from "@/lib/types";
import { useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { PaneHead } from "./parts";

// One MCP server a workbench ships, with how it is reached: a sign-in in the browser, or an API key the user gives.
interface ServerRow extends McpInfo {
  title: string;
  url?: string | null;
  api_key?: boolean;
}

interface WorkbenchSettings {
  name: string;
  title: string;
  mcp: ServerRow[];
}

const call = (action: string, args: Record<string, unknown>) => invoke<WorkbenchSettings>("workbench_settings", { action, args });

function Line({ label, htmlFor, children }: { label: string; htmlFor?: string; children: React.ReactNode }) {
  return (
    <div className="flex min-h-[48px] items-center gap-3 border-b border-border py-2 last:border-b-0">
      <label htmlFor={htmlFor} className="w-[140px] shrink-0 font-semibold">
        {label}
      </label>
      <div className="flex min-w-0 flex-1 items-center justify-end gap-2">{children}</div>
    </div>
  );
}

function account(m: ServerRow) {
  if (m.signing_in) return "Waiting for the browser…";
  if (m.api_key) return "API key";
  return m.signed_in ? "Connected" : "Not connected";
}

function Server({ wb, m, busy, run }: { wb: string; m: ServerRow; busy: boolean; run: (action: string, args: Record<string, unknown>, done?: string) => Promise<boolean> }) {
  const [key, setKey] = useState("");
  const id = `wb-${wb}-${m.name}-key`;
  const connect = async () => {
    try {
      const url = await invoke<string | null>("workbench_settings", { action: "login", args: { workbench: wb, name: m.name } });
      if (url && WEB) toast("If no browser tab opened, check the terminal where leeway serve runs.", 8000);
    } catch (e) {
      toast(String(e), 8000);
    }
    await run("list", {});
  };
  return (
    <section className="flex flex-col">
      <PaneHead>{m.title}</PaneHead>
      <div className="flex flex-col">
        <Line label="Account">
          <span className="flex items-center gap-1.5 text-[12.5px] text-text-2">
            <span className={cn("size-1.5 shrink-0 rounded-full", m.signed_in ? "bg-text" : "border border-text-3")} />
            {account(m)}
          </span>
          {m.signed_in ? (
            <Button size="sm" disabled={busy} onClick={() => void run("logout", { name: m.name }, `Disconnected ${m.title}.`)}>
              Disconnect
            </Button>
          ) : (
            <Button size="sm" variant="primary" disabled={busy || !!m.signing_in} onClick={() => void connect()}>
              Connect
            </Button>
          )}
        </Line>
        <Line label="API key" htmlFor={id}>
          {m.api_key ? (
            <>
              <span className="font-code text-[12.5px] text-text-3">••••••••••••</span>
              <Button size="sm" disabled={busy} onClick={() => void run("key", { name: m.name, key: "" }, `Removed the API key for ${m.title}.`)}>
                Remove
              </Button>
            </>
          ) : (
            <>
              <input
                id={id}
                type="password"
                autoComplete="off"
                spellCheck={false}
                className="field w-[280px] max-w-full py-[5px] text-[12.5px] text-text"
                value={key}
                onChange={(e) => setKey(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    if (key.trim()) void run("key", { name: m.name, key }, `Saved the API key for ${m.title}.`).then((ok) => ok && setKey(""));
                  }
                }}
              />
              <Button
                size="sm"
                disabled={busy || !key.trim()}
                onClick={() => void run("key", { name: m.name, key }, `Saved the API key for ${m.title}.`).then((ok) => ok && setKey(""))}
              >
                Save
              </Button>
            </>
          )}
        </Line>
      </div>
    </section>
  );
}

// An installed workbench's own section of Settings: for each MCP server it ships, Connect (a sign-in in the
// browser) or an API key, whichever the user likes. Both are kept once for every project. They take effect at once,
// without Save. A sign-in that finishes in the browser changes `info`, which reloads the section.
export function WorkbenchSettingsPane({ name }: { name: string }) {
  const info = useApp((s) => s.info);
  const [data, setData] = useState<WorkbenchSettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let live = true;
    call("list", { workbench: name })
      .then((d) => live && (setData(d), setError(null)))
      .catch((e) => live && setError(String(e)));
    return () => {
      live = false;
    };
  }, [name, info]);

  const run = async (action: string, args: Record<string, unknown>, done?: string) => {
    setBusy(true);
    try {
      setData(await call(action, { workbench: name, ...args }));
      if (done) toast(done);
      return true;
    } catch (e) {
      toast(String(e), 8000);
      return false;
    } finally {
      setBusy(false);
    }
  };

  if (!data) return <p className="m-0 text-[12.5px] text-text-3">{error || "Loading…"}</p>;
  if (!data.mcp.length) return <p className="m-0 text-[12.5px] text-text-3">Nothing to set.</p>;
  return (
    <div className="flex flex-col gap-2">
      {data.mcp.map((m) => (
        <Server key={m.name} wb={name} m={m} busy={busy} run={run} />
      ))}
    </div>
  );
}
