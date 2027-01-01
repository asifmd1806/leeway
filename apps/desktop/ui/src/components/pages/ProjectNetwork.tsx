import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/select";
import { invoke } from "@/lib/transport";
import type { WorkspaceRow, WorkspaceScope, ProjectNetwork, SandboxNetwork } from "@/lib/types";
import { updateWorkspace } from "@/store/app";
import { toast } from "@/store/toast";

// What the row's dropdown offers. "settings": the project has none of its own. With a workbench that keeps commands
// to some sites, "on" means those sites only and "allowlist" those sites and the ones listed here.
type Choice = "settings" | "off" | "allowlist" | "on";

const choiceOf = (n: SandboxNetwork | null | undefined): Choice => (!n ? "settings" : n.mode === "all" ? "on" : n.mode);

export function loadProjectNetwork(id: string) {
  return invoke<ProjectNetwork>("project_network", { id });
}

// The project page's Network row: the network its commands get when the sandbox is on.
export function NetworkRow({ p, scope }: { p: WorkspaceRow; scope: WorkspaceScope }) {
  const [info, setInfo] = useState<ProjectNetwork | null>(null);
  const [sites, setSites] = useState("");
  const [busy, setBusy] = useState(false);
  const reload = () =>
    (scope.space !== undefined
      ? invoke<ProjectNetwork>("space_network", { id: scope.space })
      : loadProjectNetwork(p.id)
    )
      .then((n) => {
        setInfo(n);
        setSites((n.project?.mode === "allowlist" ? n.project.allow : []).join("\n"));
      })
      .catch(() => undefined);
  useEffect(() => {
    if (p.workdir.kind === "ssh") return;
    void reload();
  }, [p.id, JSON.stringify(p.network ?? null)]);
  // Sessions of a project on an SSH host run there, under the host's own settings.
  if (p.workdir.kind === "ssh") return <span className="text-[13px] text-text-3">Set on the host</span>;
  if (!info) return null;

  const limited = !!info.limit;
  const choice = choiceOf(info.project);
  const save = async (network: SandboxNetwork | null) => {
    setBusy(true);
    try {
      await updateWorkspace(scope, { network });
      await reload();
    } catch (e) {
      toast(String(e), 6000);
    } finally {
      setBusy(false);
    }
  };
  const list = (text: string) =>
    text
      .split("\n")
      .map((s) => s.trim())
      .filter(Boolean);
  const pick = (c: Choice) => {
    if (c === "settings") return void save(null);
    if (c === "off") return void save({ mode: "off", allow: [] });
    if (c === "on") return void save({ mode: "all", allow: [] });
    return void save({ mode: "allowlist", allow: list(sites) });
  };
  const saved = (info.project?.mode === "allowlist" ? info.project.allow : []).join("\n");
  const inScope = info.limit?.sites?.filter((s) => !s.startsWith("!")) ?? [];
  const keptOut = info.limit?.sites?.filter((s) => s.startsWith("!")).map((s) => s.slice(1)) ?? [];
  const off = info.effective.mode === "off";

  return (
    <div className="flex min-w-0 flex-col gap-2">
      <Select<Choice>
        size="sm"
        label="Network"
        value={choice}
        disabled={busy}
        onChange={pick}
        options={[
          { value: "settings", label: `As in Settings (${modeLabel(info.app.mode)})` },
          { value: "off", label: "Off" },
          { value: "allowlist", label: limited ? "In-scope targets and these sites" : "Allowed sites" },
          { value: "on", label: limited ? "In-scope targets" : "On" },
        ]}
      />
      {choice === "allowlist" && (
        <div className="flex flex-col gap-1.5">
          <textarea
            aria-label="Sites"
            rows={4}
            spellCheck={false}
            placeholder="pypi.org"
            className="field min-h-[84px] resize-y whitespace-pre font-code text-[12px] leading-[1.55]"
            value={sites}
            onChange={(e) => setSites(e.target.value)}
          />
          {sites.trim() !== saved.trim() && (
            <Button
              size="sm"
              className="self-start"
              disabled={busy}
              onClick={() => void save({ mode: "allowlist", allow: list(sites) })}
            >
              Save sites
            </Button>
          )}
        </div>
      )}
      {limited && info.limit?.error && (
        <p className="m-0 text-[12.5px] text-[var(--change-del)]">
          The workbench's sites can't be read, so the network is off: {info.limit.error}
        </p>
      )}
      {limited && !off && !info.limit?.error && (
        <div className="flex flex-col gap-1 text-[12.5px]">
          <span className="text-text-2">In scope</span>
          {inScope.length ? <Sites list={inScope} /> : <span className="text-text-3">No in-scope targets yet</span>}
          {keptOut.length > 0 && (
            <>
              <span className="mt-1 text-text-2">Kept out</span>
              <Sites list={keptOut} />
            </>
          )}
        </div>
      )}
      {!info.sandbox && <p className="m-0 text-[12.5px] text-text-3">The sandbox is off in Settings.</p>}
    </div>
  );
}

function Sites({ list }: { list: string[] }) {
  return (
    <ul className="m-0 flex list-none flex-col gap-0.5 p-0">
      {list.map((s) => (
        <li key={s} className="truncate font-code text-[12px]" title={s}>
          {s}
        </li>
      ))}
    </ul>
  );
}

function modeLabel(m: SandboxNetwork["mode"]) {
  return m === "off" ? "off" : m === "allowlist" ? "allowed sites" : "on";
}
