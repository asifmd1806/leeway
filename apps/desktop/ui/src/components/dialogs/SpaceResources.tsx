import { useEffect, useState, type ReactNode } from "react";
import { Plus, Puzzle, Sparkles } from "lucide-react";
import { Button } from "@/components/ui/button";
import { invoke } from "@/lib/transport";
import type { SpaceRow, SpaceSkillRef } from "@/lib/types";
import { refreshProjects, useApp } from "@/store/app";

type Skill = {
  name: string;
  description: string;
  kind: string;
  from: string;
  model_invocation: boolean;
  selection: SpaceSkillRef;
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
type Inventory = {
  skills: Skill[];
  plugins: InstalledResource[];
  selected_skills?: SpaceSkillRef[];
  selected_plugins?: string[];
};
const skillKey = (s: SpaceSkillRef) => JSON.stringify([s.origin, s.path, s.name]);
const chooseSkill = (skills: SpaceSkillRef[], skill: SpaceSkillRef) => [
  ...skills.filter((s) => s.name !== skill.name),
  skill,
];
function skillLabel(ref: SpaceSkillRef, catalog: Skill[]) {
  const same = catalog.filter((s) => s.name === ref.name);
  if (same.length < 2) return ref.name;
  const source = ref.origin === "builtin" ? "Built-in" : ref.origin === "project" ? "Workspace" : "Yours";
  return `${ref.name} · ${source}${same.filter((s) => s.selection.origin === ref.origin).length > 1 ? ` · ${ref.path}` : ""}`;
}
const selectable = (p: InstalledResource) => p.enabled && !p.error;
const listClass = "max-h-[220px] overflow-auto rounded-md border border-border divide-y divide-border";
const rowClass = "flex min-w-0 items-center gap-3 px-3 py-2.5 text-[13px]";
function useInventory(key: string | null, command: string, args: Record<string, unknown>) {
  const [revision, setRevision] = useState(0);
  const [loaded, setLoaded] = useState<{ key: string; data?: Inventory; error?: string }>();
  useEffect(() => {
    if (key === null) return;
    let live = true;
    setLoaded(undefined);
    invoke<Inventory>(command, args).then(
      (data) => {
        if (live) setLoaded({ key, data });
      },
      (e) => {
        if (live) setLoaded({ key, error: String(e) });
      },
    );
    return () => {
      live = false;
    };
    // The immutable key identifies the args and owner.
  }, [key, command, revision]);
  return {
    current: loaded?.key === key ? loaded : undefined,
    reload: () => {
      setLoaded(undefined);
      setRevision((n) => n + 1);
    },
  };
}
function InventoryState({ error, reload }: { error?: string; reload: () => void }) {
  return (
    <div role="status" className="flex flex-col items-start gap-2 text-[13px] text-text-2">
      {error || "Loading…"}
      {error && (
        <Button size="sm" onClick={reload}>
          Retry
        </Button>
      )}
    </div>
  );
}
function ChoiceList({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="flex min-w-0 flex-col gap-2" aria-label={title}>
      <h3 className="m-0 text-[14px] font-semibold">{title}</h3>
      <div className={listClass}>{children}</div>
    </section>
  );
}
export function SpaceResources({
  computer,
  folder,
  skills,
  plugins,
  onSkills,
  onPlugins,
}: {
  computer: string;
  folder: string;
  skills: SpaceSkillRef[];
  plugins: string[];
  onSkills: (next: SpaceSkillRef[]) => void;
  onPlugins: (next: string[]) => void;
}) {
  const { current, reload } = useInventory(computer ? null : folder, "space_creation_resources", {
    workdir: { kind: "local", path: folder },
  });
  if (computer) return <p role="status">Remote inventory is unavailable. No local resources will be substituted.</p>;
  if (!current?.data) return <InventoryState error={current?.error} reload={reload} />;
  const data = current.data;
  return (
    <section aria-label="Space tools" className="grid gap-4 sm:grid-cols-2">
      <ChoiceList title="Skills">
        {data.skills.map((s) => {
          const k = skillKey(s.selection);
          const checked = skills.some((x) => skillKey(x) === k);
          return (
            <label key={k} className={rowClass}>
              <input
                type="checkbox"
                aria-label={`Select ${skillLabel(s.selection, data.skills)}`}
                checked={checked}
                onChange={(e) =>
                  onSkills(
                    e.target.checked ? chooseSkill(skills, s.selection) : skills.filter((x) => skillKey(x) !== k),
                  )
                }
              />
              <span className="min-w-0">
                <span className="block font-medium">{skillLabel(s.selection, data.skills)}</span>
                <span title={s.description} className="line-clamp-2 text-[12px] text-text-3">
                  {s.description || s.from}
                </span>
              </span>
            </label>
          );
        })}
        {skills
          .filter((ref) => !data.skills.some((s) => skillKey(s.selection) === skillKey(ref)))
          .map((ref) => (
            <div key={skillKey(ref)} className={rowClass}>
              <span className="flex-1">{ref.name} · Unavailable</span>
              <Button size="sm" onClick={() => onSkills(skills.filter((r) => skillKey(r) !== skillKey(ref)))}>
                Remove
              </Button>
            </div>
          ))}
      </ChoiceList>
      <ChoiceList title="Plugins">
        {data.plugins.filter(selectable).map((p) => (
          <label key={p.id} className={rowClass}>
            <input
              type="checkbox"
              aria-label={`Select ${p.name}`}
              checked={plugins.includes(p.id)}
              onChange={(e) => onPlugins(e.target.checked ? [...plugins, p.id] : plugins.filter((id) => id !== p.id))}
            />
            <span className="min-w-0">
              <span className="block font-medium">{p.name}</span>
              <span className="text-[12px] text-text-3">{p.marketplace}</span>
            </span>
          </label>
        ))}
        {plugins
          .filter((id) => !data.plugins.some((p) => p.id === id && selectable(p)))
          .map((id) => (
            <div key={id} className={rowClass}>
              <span className="flex-1">{id} · Unavailable</span>
              <Button size="sm" onClick={() => onPlugins(plugins.filter((p) => p !== id))}>
                Remove
              </Button>
            </div>
          ))}
      </ChoiceList>
    </section>
  );
}

// Persistent attachments are saved together so adding one resource cannot overwrite a stale list of another kind.
export function SpaceResourceSettings({ project, only }: { project: SpaceRow; only?: "skills" | "plugins" }) {
  // Refresh when another settings surface updates attachments. A late response for
  // the previous revision must not make a removed skill appear attached again.
  const revision = JSON.stringify([project.id, project.resource_version, project.skills, project.plugins]);
  const { current, reload } = useInventory(revision, "space_resource_inventory", { id: project.id });
  const [adding, setAdding] = useState<"skills" | "plugins" | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [query, setQuery] = useState("");
  if (!current?.data) return <InventoryState error={current?.error} reload={reload} />;
  const data = current.data;
  const skills = data.selected_skills;
  const plugins = data.selected_plugins;
  if (!skills || !plugins)
    return <InventoryState error="Could not read this Space’s selected resources." reload={reload} />;
  const save = async (nextSkills: SpaceSkillRef[], nextPlugins: string[]) => {
    if (busy || useApp.getState().spaces.find((s) => s.id === project.id)?.offline) return;
    setBusy(true);
    setError("");
    try {
      await invoke("update_space_resources", { id: project.id, skills: nextSkills, plugins: nextPlugins });
      setAdding(null);
      reload();
      await refreshProjects();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  const startAdd = (kind: "skills" | "plugins") => {
    setQuery("");
    setAdding(adding === kind ? null : kind);
  };
  const matches = (name: string) => name.toLowerCase().includes(query.trim().toLowerCase());
  return (
    <div className="flex flex-col gap-4">
      {error && (
        <p role="alert" className="m-0 text-[13px] text-text-2">
          {error}
        </p>
      )}
      {only !== "plugins" && <section aria-label="Skills" className="flex flex-col gap-1">
        <div className="flex items-center justify-between">
          <h3 className="m-0 text-[14px] font-semibold">Skills</h3>
          <Button size="sm" disabled={busy} onClick={() => startAdd("skills")}>
            <Plus /> Add skill
          </Button>
        </div>
        {skills.map((s) => (
          <div key={skillKey(s)} className={`${rowClass} border-b border-border`}>
            <Sparkles className="size-4 shrink-0 text-text-2" />
            <span className="min-w-0 flex-1 truncate font-medium">
              {skillLabel(s, data.skills)}
              {!data.skills.some((x) => skillKey(x.selection) === skillKey(s)) && " · Unavailable"}
            </span>
            <Button
              variant="ghost"
              size="sm"
              aria-label={`Remove ${s.name}`}
              disabled={busy}
              onClick={() =>
                void save(
                  skills.filter((x) => skillKey(x) !== skillKey(s)),
                  plugins,
                )
              }
            >
              Remove
            </Button>
          </div>
        ))}
        {adding === "skills" && (
          <div className="flex flex-col gap-2">
            <input
              className="field"
              aria-label="Search skills"
              placeholder="Search skills"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
            <div className={listClass}>
              {data.skills
                .filter((s) => matches(s.name) && !skills.some((x) => skillKey(x) === skillKey(s.selection)))
                .map((s) => (
                  <button
                    type="button"
                    key={skillKey(s.selection)}
                    disabled={busy}
                    onClick={() => void save(chooseSkill(skills, s.selection), plugins)}
                    className={`${rowClass} w-full hover:bg-surface-2 text-left`}
                  >
                    <span className="flex-1">{skillLabel(s.selection, data.skills)}</span>
                    {skills.some((x) => x.name === s.name) && <span className="text-[12px] text-text-3">Replace</span>}
                    <Plus className="size-4" />
                  </button>
                ))}
            </div>
          </div>
        )}
      </section>}
      {only !== "skills" && <section aria-label="Plugins" className="flex flex-col gap-1">
        <div className="flex items-center justify-between">
          <h3 className="m-0 text-[14px] font-semibold">Plugins</h3>
          <Button size="sm" disabled={busy} onClick={() => startAdd("plugins")}>
            <Plus /> Add plugin
          </Button>
        </div>
        {plugins.map((id) => (
          <div key={id} className={`${rowClass} border-b border-border`}>
            <Puzzle className="size-4 shrink-0 text-text-2" />
            <span className="min-w-0 flex-1 truncate font-medium">
              {data.plugins.find((p) => p.id === id)?.name ?? id}
              {!data.plugins.some((p) => p.id === id && selectable(p)) && " · Unavailable"}
            </span>
            <Button
              variant="ghost"
              size="sm"
              aria-label={`Remove ${id}`}
              disabled={busy}
              onClick={() =>
                void save(
                  skills,
                  plugins.filter((p) => p !== id),
                )
              }
            >
              Remove
            </Button>
          </div>
        ))}
        {adding === "plugins" && (
          <div className="flex flex-col gap-2">
            <input
              className="field"
              aria-label="Search plugins"
              placeholder="Search plugins"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
            <div className={listClass}>
              {data.plugins
                .filter((p) => selectable(p) && matches(p.name) && !plugins.includes(p.id))
                .map((p) => (
                  <button
                    type="button"
                    key={p.id}
                    disabled={busy}
                    onClick={() => void save(skills, [...plugins, p.id])}
                    className={`${rowClass} w-full hover:bg-surface-2 text-left`}
                  >
                    <span className="flex-1">{p.name}</span>
                    <span className="text-text-3">{p.marketplace}</span>
                    <Plus className="size-4" />
                  </button>
                ))}
            </div>
          </div>
        )}
      </section>}
    </div>
  );
}
