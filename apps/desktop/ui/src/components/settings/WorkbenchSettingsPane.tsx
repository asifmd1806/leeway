import { useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/misc";
import { invoke, WEB } from "@/lib/transport";
import type { McpInfo } from "@/lib/types";
import { useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { PaneHead } from "./parts";
import { StudioVoices, type StudioBlock } from "./StudioVoices";

// One MCP server a workbench ships, and whether an API key is kept for it.
interface ServerRow extends McpInfo {
  title: string;
  url?: string | null;
  api_key?: boolean;
  api_key_url?: string;
}

// A setting of the workbench's own: one of a few words.
interface ChoiceRow {
  key: string;
  label: string;
  options: string[];
  value: string;
}

interface WorkbenchSettings {
  name: string;
  title: string;
  mcp: ServerRow[];
  choices?: ChoiceRow[];
  // Studio's speech to text, text to speech and models on this computer.
  studio?: StudioBlock;
}

const call = (action: string, args: Record<string, unknown>) => invoke<WorkbenchSettings>("workbench_settings", { action, args });

// The server's own page on getting a key: the desktop app opens it in the browser, the web app in a new tab.
async function openKeyPage(wb: string, m: ServerRow) {
  if (!m.api_key_url) return;
  if (WEB) {
    window.open(m.api_key_url, "_blank", "noopener,noreferrer");
    return;
  }
  try {
    const r = await invoke<{ url: string; opened: boolean }>("workbench_settings", { action: "key_page", args: { workbench: wb, name: m.name } });
    if (!r.opened) toast(`Open ${r.url} in your browser.`, 8000);
  } catch (e) {
    toast(String(e), 8000);
  }
}

function Server({ wb, m, busy, run }: { wb: string; m: ServerRow; busy: boolean; run: (action: string, args: Record<string, unknown>, done?: string) => Promise<boolean> }) {
  const [key, setKey] = useState("");
  const id = `wb-${wb}-${m.name}-key`;
  const save = () => {
    if (key.trim()) void run("key", { name: m.name, key }, `Saved the API key for ${m.title}.`).then((ok) => ok && setKey(""));
  };
  return (
    <section className="flex flex-col">
      <PaneHead>{m.title}</PaneHead>
      <div className="flex min-h-[48px] items-center gap-3 border-b border-border py-2">
        <label htmlFor={id} className="w-[140px] shrink-0 font-semibold">
          API key
        </label>
        <div className="flex min-w-0 flex-1 items-center justify-end gap-2">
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
                    save();
                  }
                }}
              />
              <Button size="sm" variant="primary" disabled={busy || !key.trim()} onClick={save}>
                Save
              </Button>
            </>
          )}
        </div>
      </div>
      {m.api_key_url && (
        <button type="button" className="self-end pt-2 text-[12.5px] text-text-2 underline decoration-text-3 underline-offset-[3px] hover:text-text hover:decoration-text" onClick={() => void openKeyPage(wb, m)}>
          How to get {/^[aeiou]/i.test(m.title) ? "an" : "a"} {m.title} API key
        </button>
      )}
    </section>
  );
}

function Pick({ c, busy, run }: { c: ChoiceRow; busy: boolean; run: (action: string, args: Record<string, unknown>) => Promise<boolean> }) {
  return (
    <div className="flex min-h-[48px] items-center gap-3 border-b border-border py-2">
      <span className="w-[140px] shrink-0 font-semibold">{c.label}</span>
      <div className="flex min-w-0 flex-1 items-center justify-end">
        <Segmented<string>
          label={c.label}
          value={c.value}
          onChange={(v) => {
            if (!busy && v !== c.value) void run("choose", { key: c.key, value: v });
          }}
          options={c.options.map((o) => ({ value: o, label: o }))}
        />
      </div>
    </div>
  );
}

// An installed workbench's own section of Settings: its own settings, then an API key for each MCP server it ships,
// kept once for every project, with a link to the server's page on getting one. It takes effect at once, without
// Save.
export function WorkbenchSettingsPane({ name }: { name: string }) {
  const info = useApp((s) => s.info);
  const [data, setData] = useState<WorkbenchSettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(() => {
    call("list", { workbench: name })
      .then(setData)
      .catch(() => {});
  }, [name]);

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
  const choices = data.choices ?? [];
  if (!data.mcp.length && !choices.length && !data.studio) return <p className="m-0 text-[12.5px] text-text-3">Nothing to set.</p>;
  return (
    <div className="flex flex-col gap-2">
      {choices.length > 0 && (
        <section className="flex flex-col">
          {choices.map((c) => (
            <Pick key={c.key} c={c} busy={busy} run={run} />
          ))}
        </section>
      )}
      {data.studio && <StudioVoices data={data.studio} busy={busy} run={run} refresh={refresh} />}
      {data.mcp.map((m) => (
        <Server key={m.name} wb={name} m={m} busy={busy} run={run} />
      ))}
    </div>
  );
}
