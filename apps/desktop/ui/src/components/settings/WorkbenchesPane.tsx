import { Folder } from "lucide-react";
import { useEffect, useState } from "react";
import { Facts } from "@/components/side/Workbench";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { invoke } from "@/lib/transport";
import type { Catalog, CatalogRow, Opened } from "@/lib/types";
import { ask, call, showOpened, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { SHOW_KEY, useWb } from "@/store/workbench";
import { Help } from "./parts";

async function loadCatalog(): Promise<Catalog> {
  try {
    return await invoke<Catalog>("list_workbenches");
  } catch (e) {
    return { dir: "", workbenches: [], errors: [String(e)] };
  }
}

// New sessions get it; an empty session (nothing sent yet) is started again so it shows straight away.
async function afterInstall(info: { name: string; title: string }, update: boolean) {
  localStorage.setItem(SHOW_KEY, info.name);
  const o = useWb.getState().opened;
  const s = useApp.getState();
  if (o && s.worker && !s.sessionId && !s.busy) {
    try {
      const again = await invoke<Opened>("new_session", { workdir: o.workdir, project: o.project || null });
      showOpened(again);
      toast(`${update ? "Updated" : "Installed"} ${info.title}. It is on the right of this session.`);
      return;
    } catch {
      // keep the open session
    }
  }
  toast(`${update ? "Updated" : "Installed"} ${info.title}. New sessions show it on the right.`, 6000);
}

async function install(args: { name?: string; path?: string; replace?: boolean }, label: string, update = false): Promise<void> {
  try {
    const info = await invoke<{ name: string; title: string }>("install_workbench", args);
    await afterInstall(info, update);
  } catch (e) {
    const msg = String(e);
    if (!args.replace && /already installed/.test(msg) && (await ask(`Replace ${label}?`, `${msg}. Install this copy over it?`, "Replace"))) {
      return install({ ...args, replace: true }, label, true);
    }
    toast(msg, 8000);
  }
}

async function uninstall(r: CatalogRow) {
  const label = r.title || r.name;
  const ok = await ask(
    `Uninstall ${label}?`,
    `New sessions go without its tools, skills and panels. ${r.bundled ? "It ships with Leeway, so it can be installed again here." : "Its folder is deleted."}`,
    "Uninstall",
  );
  if (!ok) return;
  try {
    await invoke("uninstall_workbench", { name: r.name });
    toast(`Uninstalled ${label}.`);
  } catch (e) {
    toast(String(e), 8000);
  }
}

function Card({ r, busy, run }: { r: CatalogRow; busy: boolean; run: (fn: () => Promise<void>) => void }) {
  const label = r.title || r.name;
  return (
    <div className={cn("flex flex-col gap-2 rounded-md border border-border bg-bg px-3.5 py-3", r.installed && "border-border-strong")}>
      <div className="flex items-center gap-2.5">
        <div className="flex min-w-0 flex-1 flex-wrap items-baseline gap-2">
          <strong className="text-[14px]">{label}</strong>
          {r.version && <span className="text-[12px] text-text-3">v{r.version}</span>}
          {r.installed && <Tag>{r.update ? "Update available" : "Installed"}</Tag>}
        </div>
        <div className="flex gap-1.5">
          {!r.installed && (
            <Button variant="primary" size="sm" disabled={busy} onClick={() => run(() => install({ name: r.name }, label))}>
              Install
            </Button>
          )}
          {r.installed && r.update && r.bundled && (
            <Button size="sm" disabled={busy} onClick={() => run(() => install({ name: r.name, replace: true }, label, true))}>
              Update
            </Button>
          )}
          {r.installed && (
            <Button variant="danger" size="sm" disabled={busy} onClick={() => run(() => uninstall(r))}>
              Uninstall
            </Button>
          )}
        </div>
      </div>
      {(r.summary || r.description) && <p className="m-0 text-[13px] text-text-2">{r.summary || r.description}</p>}
      <Facts
        mono
        rows={[
          ["Tools", (r.tools || []).join(", ")],
          ["Skills", (r.skills || []).join(", ")],
          ["Panels", (r.panels || []).map((p) => p.title).join(", ")],
          ["MCP servers", (r.mcp_servers || []).join(", ")],
          ["Needs", (r.requires || []).map((q) => `${q.program}${q.found ? "" : " (not found)"}`).join(", ")],
          ["Reaches", (r.network || []).join(", ")],
        ]}
      />
    </div>
  );
}

export function WorkbenchesPane() {
  const [catalog, setCatalog] = useState<Catalog | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    void loadCatalog().then(setCatalog);
  }, []);
  const run = (fn: () => Promise<void>) => {
    setBusy(true);
    void fn().finally(async () => {
      setCatalog(await loadCatalog());
      setBusy(false);
    });
  };
  const fromFolder = () =>
    run(async () => {
      const dir = await call<string | null>("pick_folder", { title: "A workbench folder (with a plugin.json)" }).catch(() => null);
      if (dir) await install({ path: dir }, dir);
    });
  const errors = catalog?.errors || [];
  return (
    <div className="flex flex-col gap-3">
      <Help>
        A workbench brings tools, skills, instructions and side panels for one kind of work. New sessions use every installed workbench, unless their project picks
        fewer; open sessions keep the ones they started with. Installing and removing happen straight away.
      </Help>
      <div className="flex flex-col gap-2.5">
        {!catalog ? (
          <p className="m-0 text-[12.5px] text-text-3">Loading…</p>
        ) : !catalog.workbenches.length ? (
          <p className="m-0 text-[12.5px] text-text-3">No workbenches.</p>
        ) : (
          catalog.workbenches.map((r) => <Card key={r.name} r={r} busy={busy} run={run} />)
        )}
      </div>
      {!!errors.length && <p className="m-0 whitespace-pre-wrap rounded-sm border border-border-strong px-2.5 py-2 text-[12.5px]">{errors.join("\n")}</p>}
      <div className="flex items-center gap-3">
        <Button variant="ghost" disabled={busy} onClick={fromFolder}>
          <Folder />
          Install from a folder…
        </Button>
        {catalog?.dir && <span className="min-w-0 truncate text-[12.5px] text-text-3">Installed in {catalog.dir}</span>}
      </div>
    </div>
  );
}
