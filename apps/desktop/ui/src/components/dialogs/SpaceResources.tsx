// Creation-time resource review. A checked folder identifies the machine for the entire draft.
// Directory skills and machine defaults are shown read-only; only eligible Space-scoped installed
// plugins are selectable. No install, global enablement, permission change or cross-host fallback.
import { useEffect, useState } from "react";
import { CheckCircle2, Folder, Puzzle, Sparkles } from "lucide-react";
import { Button } from "@/components/ui/button";
import { invoke } from "@/lib/transport";

type Skill = {
  name: string;
  description: string;
  kind: string;
  from: string;
  model_invocation: boolean;
};
export type InstalledResource = {
  id: string;
  name: string;
  marketplace: string;
  enabled: boolean;
  project_only: boolean;
  has_hooks: boolean;
  hooks_allowed: boolean;
  error: string | null;
};
type Inventory = { skills: Skill[]; plugins: InstalledResource[]; configured_plugins: string[] };

export function resourceSelectable(row: InstalledResource) {
  return row.enabled && row.project_only && !row.error;
}

export function SpaceResources({
  computer,
  folder,
  workbench,
  selected,
  onChange,
}: {
  computer: string;
  folder: string;
  workbench: string;
  selected: string[];
  onChange: (plugins: string[]) => void;
}) {
  const key = computer ? null : folder;
  const [request, setRequest] = useState(0);
  // The request's key is part of the state: an old host/folder result cannot appear on another draft.
  const [loaded, setLoaded] = useState<{ key: string; data?: Inventory; error?: string } | null>(null);
  useEffect(() => {
    if (key === null) return;
    let live = true;
    setLoaded(null);
    invoke<Inventory>("space_creation_resources", { workdir: { kind: "local", path: key } })
      .then((data) => {
        if (live) setLoaded({ key, data });
      })
      .catch((error) => {
        if (live) setLoaded({ key, error: String(error) });
      });
    return () => {
      live = false;
    };
  }, [key, request]);

  if (computer) {
    return (
      <div role="status" className="flex flex-col gap-2 rounded-md border border-border-strong p-3">
        <div className="flex items-center gap-2 font-semibold">
          <Folder className="size-4" /> {computer}
        </div>
        <p className="m-0 text-[13px] text-text-2">
          Resource inventory for this machine is not available here. Creating this Space will not copy any local skills
          or plugins or select a workbench. Existing host-backed conversations can use their configured resources; the
          Primary Coordinator is not available on remote hosts yet.
        </p>
      </div>
    );
  }
  const current = loaded?.key === key ? loaded : null;
  const data = current?.data;
  const unavailable = data
    ? selected.filter((id) => !data.plugins.some((row) => row.id === id && resourceSelectable(row)))
    : [];
  return (
    <section aria-label="Space resources" className="flex flex-col gap-3">
      <div className="flex items-center gap-2 rounded-md border border-border px-3 py-2 text-[12.5px]">
        <Folder className="size-4 shrink-0 text-text-3" />
        <span className="min-w-0 flex-1 truncate" title={folder}>
          {folder}
        </span>
        <span className="shrink-0 text-text-3">This computer</span>
      </div>
      {workbench && (
        <p className="m-0 text-[12px] text-text-2">
          The selected <strong>{workbench}</strong> workbench brings its own skills and tools. They are managed with the
          workbench.
        </p>
      )}
      {!current ? (
        <p role="status" className="m-0 text-[13px] text-text-3">
          Loading host resources…
        </p>
      ) : current.error ? (
        <div className="rounded-md border border-border-strong p-3">
          <p role="status" className="m-0 mb-2 text-[13px]">
            Resource inventory unavailable. Existing selections, if any, will be validated again when creating.
          </p>
          <p className="m-0 mb-2 break-words text-[12px] text-text-3">{current.error}</p>
          <div className="flex flex-wrap gap-2">
            <Button size="sm" onClick={() => setRequest((n) => n + 1)}>
              Retry
            </Button>
            {!!selected.length && (
              <Button size="sm" onClick={() => onChange([])}>
                Clear selections
              </Button>
            )}
          </div>
        </div>
      ) : data ? (
        <>
          <div className="flex flex-col gap-2">
            <div className="flex items-center gap-2 font-semibold">
              <Sparkles className="size-4 text-text-3" /> Skills
            </div>
            <p className="m-0 text-[12px] text-text-3">
              Skills discovered in the working folder and on this machine. They follow the configured skill policy; they
              are not individually toggled here.
            </p>
            <div className="max-h-[140px] overflow-y-auto rounded-md border border-border">
              {data.skills.length ? (
                data.skills.map((skill) => (
                  <div
                    key={skill.name}
                    className="flex items-start gap-2 border-b border-border px-3 py-2 text-[12.5px] last:border-b-0"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="font-semibold">{skill.name}</div>
                      <div className="truncate text-text-3" title={skill.description}>
                        {skill.description || skill.from || skill.kind}
                      </div>
                    </div>
                    <span className="shrink-0 text-[11px] text-text-3">
                      {skill.kind === "project" ? "Workspace" : "Machine"} ·{" "}
                      {skill.model_invocation ? "Available" : "Manual only"}
                    </span>
                  </div>
                ))
              ) : (
                <p className="m-0 px-3 py-2 text-[12.5px] text-text-3">No directory skills found.</p>
              )}
            </div>
          </div>
          <div className="flex flex-col gap-2">
            <div className="flex items-center gap-2 font-semibold">
              <Puzzle className="size-4 text-text-3" /> Installed plugins
            </div>
            <p className="m-0 text-[12px] text-text-3">
              Machine-enabled defaults apply to new sessions. Select only an enabled Space-scoped plugin to make it
              available to this Space. This never installs or enables a disabled plugin.
            </p>
            <div className="max-h-[200px] overflow-y-auto rounded-md border border-border">
              {!data.plugins.length && (
                <p className="m-0 px-3 py-2 text-[12.5px] text-text-3">No marketplace plugins installed.</p>
              )}
              {data.plugins.map((row) => {
                const selectable = resourceSelectable(row);
                const checked = selected.includes(row.id);
                return (
                  <div
                    key={row.id}
                    className="flex items-center gap-2 border-b border-border px-3 py-2 text-[12.5px] last:border-b-0"
                  >
                    {selectable ? (
                      <input
                        type="checkbox"
                        aria-label={`Select ${row.name}`}
                        checked={checked}
                        onChange={(e) =>
                          onChange(e.target.checked ? [...selected, row.id] : selected.filter((id) => id !== row.id))
                        }
                      />
                    ) : row.enabled && !row.project_only && !row.error ? (
                      <CheckCircle2 className="size-4 shrink-0 text-text-3" aria-hidden="true" />
                    ) : (
                      <span className="size-4" aria-hidden="true" />
                    )}
                    <div className="min-w-0 flex-1">
                      <div className="font-semibold">{row.name}</div>
                      <div className="text-[11px] text-text-3">
                        {row.marketplace}
                        {row.has_hooks && row.hooks_allowed ? " · Hooks allowed" : ""}
                      </div>
                    </div>
                    <span className="shrink-0 text-[11px] text-text-3">
                      {row.error
                        ? "Unavailable"
                        : !row.enabled
                          ? "Disabled"
                          : row.project_only
                            ? checked
                              ? "Selected"
                              : "Space-scoped"
                            : "Machine default"}
                    </span>
                  </div>
                );
              })}
            </div>
            {!!unavailable.length && (
              <div className="flex items-center gap-2 rounded-md border border-border-strong px-3 py-2 text-[12px]">
                <span className="flex-1">
                  Some selected plugins are no longer available. Clear them before creating.
                </span>
                <Button size="sm" onClick={() => onChange(selected.filter((id) => !unavailable.includes(id)))}>
                  Clear unavailable
                </Button>
              </div>
            )}
            {!!data.configured_plugins.length && (
              <div className="rounded-md border border-border px-3 py-2 text-[12px] text-text-3">
                Configured machine plugins: {data.configured_plugins.join(", ")}
              </div>
            )}
          </div>
        </>
      ) : null}
    </section>
  );
}
