import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { invoke } from "@/lib/transport";
import type { Catalog, CatalogRow, Opened } from "@/lib/types";
import { ask, byId, showOpened, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { SHOW_KEY, useWb } from "@/store/workbench";
import { PreviewSetting } from "./PanelSettings";
import { refreshWorkbenchSections } from "./sections";

async function loadCatalog(): Promise<Catalog> {
  try {
    return await invoke<Catalog>("list_workbenches");
  } catch (e) {
    return { dir: "", workbenches: [], errors: [String(e)] };
  }
}

// A project picks it, and the project's new sessions get it. When the open session is empty (nothing sent yet) and
// its project picks this workbench, it is started again so the workbench shows straight away.
async function afterInstall(info: { name: string; title: string }, update: boolean) {
  const o = useWb.getState().opened;
  const s = useApp.getState();
  const mine = !!o?.project && byId(o.project)?.workbench === info.name;
  if (o && mine && s.worker && !s.sessionId && !s.busy) {
    localStorage.setItem(SHOW_KEY, info.name);
    try {
      const again = await invoke<Opened>("new_session", { workdir: o.workdir, project: o.project || null });
      showOpened(again);
      toast(`${update ? "Updated" : "Installed"} ${info.title}. It is on the right of this session.`);
      return;
    } catch {
      // keep the open session
    }
  }
  toast(`${update ? "Updated" : "Installed"} ${info.title}. Pick it for a project, under Edit project, and the project's new sessions get it.`, 6000);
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
    `New sessions in projects that pick it go without its tools, skills and panels. ${r.bundled ? "It ships with Leeway, so it can be installed again here." : "Its folder is deleted."}`,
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

function Row({ r, busy, run }: { r: CatalogRow; busy: boolean; run: (fn: () => Promise<void>) => void }) {
  const label = r.title || r.name;
  const about = r.summary || r.description;
  return (
    <div className="flex min-h-[44px] items-center gap-3 border-b border-border px-3.5 py-2 last:border-b-0">
      <strong className="shrink-0 text-[13.5px]">{label}</strong>
      {r.version && <span className="shrink-0 text-[12px] text-text-3">v{r.version}</span>}
      <span className="min-w-0 flex-1 truncate text-[12.5px] text-text-2" title={about}>
        {about}
      </span>
      {r.installed && <Tag>{r.update ? "Update available" : "Installed"}</Tag>}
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
      void refreshWorkbenchSections();
      setBusy(false);
    });
  };
  const errors = catalog?.errors || [];
  return (
    <div className="flex flex-col gap-3">
      {!catalog ? (
        <p className="m-0 text-[12.5px] text-text-3">Loading…</p>
      ) : !catalog.workbenches.length ? (
        <p className="m-0 text-[12.5px] text-text-3">No workbenches.</p>
      ) : (
        <div className="flex flex-col overflow-hidden rounded-md border border-border bg-bg">
          {catalog.workbenches.map((r) => (
            <Row key={r.name} r={r} busy={busy} run={run} />
          ))}
        </div>
      )}
      {!!errors.length && <p className="m-0 whitespace-pre-wrap rounded-sm border border-border-strong px-2.5 py-2 text-[12.5px]">{errors.join("\n")}</p>}
      <PreviewSetting />
    </div>
  );
}
