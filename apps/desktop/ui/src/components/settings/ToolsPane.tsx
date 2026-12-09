import { useFormContext } from "react-hook-form";
import { Button } from "@/components/ui/button";
import { invoke, WEB } from "@/lib/transport";
import type { McpInfo } from "@/lib/types";
import { refreshInfo, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import type { Form } from "./form";
import { Help } from "./parts";

async function mcpSignIn(server: string) {
  try {
    const url = await invoke<string | null>("mcp_login", { server });
    const info = useApp.getState().info;
    if (info && url) useApp.setState({ info: { ...info, mcp: (info.mcp || []).map((m) => (m.name === server ? { ...m, signing_in: true } : m)) } });
    if (url && WEB) toast("If no browser tab opened, check the terminal where leeway serve runs.", 8000);
  } catch (e) {
    toast(String(e), 8000);
  }
}

async function mcpSignOut(server: string) {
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

const Legend = ({ children }: { children: string }) => (
  <legend className="mb-1 px-0 text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">{children}</legend>
);

export function ToolsPane() {
  const info = useApp((s) => s.info);
  const { register } = useFormContext<Form>();
  if (!info) return null;
  // MCP servers that take a sign-in (remote servers without credentials of their own), each with Sign in or Sign out.
  const servers = (info.mcp || []).filter((m) => m.signs_in);
  return (
    <div className="flex flex-col gap-4">
      <Help>Whether tools ask before they run is under Session.</Help>
      <fieldset className="m-0 flex flex-col gap-1 border-0 p-0">
        <Legend>Plugins</Legend>
        {info.plugins.map((p) => (
          <label key={p.name} className="flex cursor-pointer items-baseline gap-2.5 rounded-sm px-1 py-1.5 hover:bg-surface">
            <input type="checkbox" value={p.name} {...register("plugins")} className="translate-y-[2px]" />
            <span className="flex min-w-0 flex-col">
              <strong className="text-[13px]">{p.name}</strong>
              <span className="text-[12.5px] text-text-2">{p.description}</span>
            </span>
          </label>
        ))}
      </fieldset>
      {!!servers.length && (
        <fieldset className="m-0 flex flex-col gap-1.5 border-0 p-0">
          <Legend>MCP servers</Legend>
          {servers.map((m) => (
            <div key={m.name} className="flex items-center gap-2.5 rounded-md border border-border px-3 py-2">
              <strong className="text-[13px]">{m.name}</strong>
              <span className="flex-1 text-[12.5px] text-text-2">
                {m.signing_in ? "waiting for you to finish signing in, in the browser…" : m.signed_in ? "signed in" : "not signed in"}
              </span>
              <Button
                variant={m.signed_in ? "danger" : "primary"}
                size="sm"
                disabled={!!m.signing_in}
                onClick={() => void (m.signed_in ? mcpSignOut(m.name) : mcpSignIn(m.name))}
              >
                {m.signed_in ? "Sign out" : "Sign in"}
              </Button>
            </div>
          ))}
        </fieldset>
      )}
    </div>
  );
}
