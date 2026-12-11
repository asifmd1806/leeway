// Settings > MCP servers: the servers new sessions connect to, from `mcp_servers` in config.json and from installed
// plugins, with how an open session's connection to each is doing (Retry for one given up on). Remote servers that
// take a sign-in get Sign in / Sign out here; the sign-in is saved at once.
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { invoke, WEB } from "@/lib/transport";
import type { McpInfo } from "@/lib/types";
import { MCP_RETRIES, refreshInfo, useApp } from "@/store/app";
import { toast } from "@/store/toast";

async function signIn(server: string) {
  try {
    const url = await invoke<string | null>("mcp_login", { server });
    const info = useApp.getState().info;
    if (info && url) useApp.setState({ info: { ...info, mcp: (info.mcp || []).map((m) => (m.name === server ? { ...m, signing_in: true } : m)) } });
    if (url && WEB) toast("If no browser tab opened, check the terminal where leeway serve runs.", 8000);
  } catch (e) {
    toast(String(e), 8000);
  }
}

async function signOut(server: string) {
  try {
    const list = await invoke<McpInfo[]>("mcp_logout", { server });
    const info = useApp.getState().info;
    if (info) useApp.setState({ info: { ...info, mcp: list } });
    else void refreshInfo();
    toast(`Signed out of ${server}.`);
  } catch (e) {
    toast(String(e), 8000);
  }
}

async function retry(server: string) {
  try {
    const list = await invoke<McpInfo[]>("mcp_retry", { server });
    const info = useApp.getState().info;
    if (info) useApp.setState({ info: { ...info, mcp: list } });
    toast(`Reconnected to ${server}.`);
  } catch (e) {
    toast(String(e), 8000);
  }
}

/** The first part of an error, short enough for one line ("could not start npx: …" → "could not start npx"). */
function shortReason(e?: string | null) {
  const line = (e || "").split("\n")[0].trim();
  const cut = line.indexOf(": ");
  const head = cut >= 8 ? line.slice(0, cut) : line;
  return head.length > 60 ? `${head.slice(0, 59)}…` : head;
}

function status(m: McpInfo) {
  const c = m.connection;
  if (m.signing_in) return "Finish signing in in your browser…";
  if (c?.state === "reconnecting") return `Reconnecting, try ${c.attempt} of ${MCP_RETRIES}…`;
  if (c?.state === "disconnected") return c.error ? `Disconnected: ${shortReason(c.error)}` : "Disconnected";
  if (m.signs_in && !m.signed_in) return "Needs a sign-in";
  if (c?.state === "connected") return "Connected";
  return m.signs_in ? "Signed in, not running" : "Not running";
}

function dot(m: McpInfo) {
  const state = m.connection?.state;
  if (state === "connected") return "bg-text";
  if (state === "reconnecting") return "animate-pulse bg-text-3";
  if (state === "disconnected") return "border border-text";
  if (m.signs_in && !m.signed_in) return "border border-text-3";
  return "bg-border-strong";
}

export function McpPane() {
  const info = useApp((s) => s.info);
  if (!info) return null;
  const servers = [...(info.mcp || [])].sort((a, b) => a.name.localeCompare(b.name));
  return (
    <div className="flex flex-col gap-4">
      {servers.length ? (
        <div className="flex flex-col overflow-hidden rounded-md border border-border">
          {servers.map((m) => (
            <div key={m.name} className="flex items-center gap-3 border-b border-border bg-bg px-4 py-3 last:border-b-0">
              <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                <span className="flex items-center gap-2">
                  <strong className="truncate text-[13.5px]">{m.name}</strong>
                  {m.signs_in && <Tag>Sign-in</Tag>}
                </span>
                <span className="flex items-center gap-1.5 text-[12.5px] text-text-2" title={m.connection?.error || undefined}>
                  <span className={cn("size-1.5 shrink-0 rounded-full", dot(m))} />
                  <span className="truncate">{status(m)}</span>
                </span>
              </span>
              {m.connection?.state === "disconnected" && (
                <Button size="sm" onClick={() => void retry(m.name)}>
                  Retry
                </Button>
              )}
              {m.signs_in && (
                <Button size="sm" variant={m.signed_in ? "danger" : "primary"} disabled={!!m.signing_in} onClick={() => void (m.signed_in ? signOut(m.name) : signIn(m.name))}>
                  {m.signed_in ? "Sign out" : "Sign in"}
                </Button>
              )}
            </div>
          ))}
        </div>
      ) : (
        <p className="m-0 rounded-md border border-dashed border-border-strong px-4 py-5 text-center text-[12.5px] text-text-3">No MCP servers yet.</p>
      )}
    </div>
  );
}
