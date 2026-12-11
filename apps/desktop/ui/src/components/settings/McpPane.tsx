// Settings > MCP servers: the servers new sessions connect to, from `mcp_servers` in config.json and from installed
// plugins. Remote servers that take a sign-in get Sign in / Sign out here; the sign-in is saved at once.
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { invoke, WEB } from "@/lib/transport";
import type { McpInfo } from "@/lib/types";
import { MCP_RETRIES, refreshInfo, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { Help } from "./parts";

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

function status(m: McpInfo) {
  const c = m.connection;
  if (c?.state === "reconnecting") return `Reconnecting, try ${c.attempt} of ${MCP_RETRIES}…`;
  if (c?.state === "disconnected") return "Disconnected";
  if (m.signing_in) return "Finish signing in in your browser…";
  if (!m.signs_in) return "Connects without a sign-in";
  if (m.signs_in && !m.signed_in) return "Needs a sign-in";
  if (c?.state === "connected") return "Connected";
  return m.signs_in ? "Signed in" : "Connects without a sign-in";
}

function dot(m: McpInfo) {
  const state = m.connection?.state;
  if (state === "disconnected") return "bg-text-3";
  if (state === "reconnecting") return "animate-pulse bg-text-3";
  return !m.signs_in || m.signed_in ? "bg-text" : "border border-text-3";
}

export function McpPane() {
  const info = useApp((s) => s.info);
  if (!info) return null;
  const servers = [...(info.mcp || [])].sort((a, b) => a.name.localeCompare(b.name));
  return (
    <div className="flex flex-col gap-4">
      <Help>
        Tools from these servers go to new sessions. Add a server under <code className="font-code text-[12px]">mcp_servers</code> in{" "}
        <code className="font-code text-[12px]">{info.home}/config.json</code>, or install a plugin that brings one.
      </Help>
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
      <Help>Whether tools ask before they run is under Session.</Help>
    </div>
  );
}
