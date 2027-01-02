// The rest of the project page: its Skills, Plugins and Memory tabs, and the Context and Memory cards on its right.
// What they show is what a new chat in the project would start with (Backend::project_page).

import { ChevronDown, ChevronRight, FileText, Plus, Puzzle, Sparkles } from "lucide-react";
import { useCallback, useEffect, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Caption, Tag } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { VideoCapabilitySummary, type VideoCapabilities } from "@/components/settings/VideoCapabilitySummary";
import { FileDialog, type OpenFile } from "@/components/side/FileDialog";
import { openProjectSettings, openSpaceSettings } from "@/components/dialogs/ProjectSettingsDialog";
import { plural, tokens } from "@/lib/format";
import type { WorkspaceRow, WorkspaceScope } from "@/lib/types";
import { updateWorkspace } from "@/store/app";
import {
  workspacePage,
  type ContextFile,
  type PluginRow,
  type ProjectContext,
  type SkillRow,
} from "@/store/projectPage";
import { workspaceMemoryFile, useWorkspaceMemory } from "@/store/projectMemory";
import { toast } from "@/store/toast";

// One action's answer for a project, loaded when the page opens and again on reload().
type ResourceProps = { p: WorkspaceRow; scope: WorkspaceScope };
function usePage<T>(scope: WorkspaceScope, action: string) {
  const { space, project } = scope;
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState("");
  const reload = useCallback(
    () =>
      workspacePage<T>(space !== undefined ? { space } : { project: project! }, action)
        .then((d) => (setData(d), setError("")))
        .catch((e) => setError(String(e))),
    [space, project, action],
  );
  useEffect(() => {
    setData(null);
    void reload();
  }, [reload]);
  return { data, error, reload, setData };
}

const Note = ({ children }: { children: ReactNode }) => <p className="m-0 text-[13px] text-text-3">{children}</p>;
const List = ({ children }: { children: ReactNode }) => (
  <ul className="m-0 list-none overflow-hidden rounded-md border border-border p-0 [&>li+li]:border-t [&>li+li]:border-border">
    {children}
  </ul>
);

// ---- Skills ----

export function ProjectSkills({ scope }: ResourceProps) {
  const { data, error } = usePage<{ skills: SkillRow[] }>(scope, "skills");
  if (error) return <Note>{error}</Note>;
  if (!data) return <Note>Loading…</Note>;
  return (
    <section aria-label="Skills" className="flex min-w-0 flex-col gap-2.5">
      <span className="text-[12.5px] text-text-3">
        {[
          plural(data.skills.filter((k) => k.role === "skill").length, "skill", "skills"),
          ...(["command", "agent"] as const).flatMap((r) => {
            const n = data.skills.filter((k) => k.role === r).length;
            return n ? [plural(n, `plugin ${r}`, `plugin ${r}s`)] : [];
          }),
        ].join(" · ")}
      </span>
      {data.skills.length ? (
        <List>
          {data.skills.map((k) => (
            <li key={k.path} title={k.path} className="flex items-center gap-3 px-3.5 py-2.5">
              <Sparkles className="size-[16px] shrink-0 text-text-2" />
              <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                <span className="flex items-center gap-1.5 font-medium">
                  <span className="truncate">{k.name}</span>
                  {k.role !== "skill" && <Tag>{k.role}</Tag>}
                  {!k.model_invocation && <Tag>slash only</Tag>}
                </span>
                {k.description && <span className="line-clamp-2 text-[12.5px] text-text-2">{k.description}</span>}
              </span>
              <Tag className="shrink-0">{k.from || (k.kind === "builtin" ? "Built-in" : k.kind)}</Tag>
            </li>
          ))}
        </List>
      ) : (
        <Note>No skills.</Note>
      )}
    </section>
  );
}

// ---- Plugins ----

// What the project's chats get: its own plugins (added in its settings) and those on for every chat.
export function ProjectPlugins({ p, scope }: ResourceProps) {
  const { data, error, reload } = usePage<{ plugins: PluginRow[] }>(scope, "plugins");
  const [open, setOpen] = useState<string | null>(null);
  // Adding or removing one in the project's settings changes the project's list.
  const own = (p.plugins || []).join(",");
  useEffect(() => void reload(), [own, reload]);
  if (error) return <Note>{error}</Note>;
  if (!data) return <Note>Loading…</Note>;
  return (
    <section aria-label="Plugins" className="flex min-w-0 flex-col gap-2.5">
      <div className="flex items-center gap-2">
        <span className="flex-1 text-[12.5px] text-text-3">{plural(data.plugins.length, "plugin", "plugins")}</span>
        <Button
          variant="outline"
          onClick={() =>
            scope.space !== undefined ? openSpaceSettings(p.id, "plugins") : openProjectSettings(p.id, "plugins")
          }
        >
          <Plus />
          Add plugins
        </Button>
      </div>
      {data.plugins.length ? (
        <List>
          {data.plugins.map((r) => {
            const s = r.summary;
            const parts = s
              ? [
                  plural(s.skills.length, "skill", "skills"),
                  plural(s.commands.length, "command", "commands"),
                  plural(s.agents.length, "agent", "agents"),
                  plural(s.mcp_servers.length, "MCP server", "MCP servers"),
                ]
              : [];
            const shown = open === r.id;
            return (
              <li key={r.id}>
                <button
                  type="button"
                  onClick={() => setOpen(shown ? null : r.id)}
                  className="flex w-full items-center gap-3 px-3.5 py-2.5 text-left hover:bg-side"
                >
                  <Puzzle className="size-[16px] shrink-0 text-text-2" />
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="flex items-center gap-1.5 font-medium">
                      <span className="truncate">{r.name}</span>
                      {r.version && <span className="text-[12px] font-normal text-text-3">{r.version}</span>}
                      <Tag>{r.project ? (scope.space !== undefined ? "this Space" : "this project") : "all chats"}</Tag>
                      {r.error && <Tag>error</Tag>}
                    </span>
                    {s?.description && <span className="truncate text-[12.5px] text-text-2">{s.description}</span>}
                    <span className="text-[11.5px] text-text-3">
                      {r.marketplace}
                      {parts.length ? ` · ${parts.join(" · ")}` : ""}
                    </span>
                  </span>
                  {shown ? (
                    <ChevronDown className="size-4 text-text-3" />
                  ) : (
                    <ChevronRight className="size-4 text-text-3" />
                  )}
                </button>
                {shown && (
                  <div className="flex flex-col gap-2 border-t border-border bg-side px-3.5 py-2.5 pl-[44px] text-[12.5px]">
                    {r.error && <span className="text-text-2">{r.error}</span>}
                    {s &&
                      (
                        [
                          ["Skills", s.skills],
                          ["Commands", s.commands],
                          ["Agents", s.agents],
                          ["MCP servers", s.mcp_servers],
                        ] as const
                      )
                        .filter(([, v]) => v.length)
                        .map(([label, v]) => (
                          <div key={label} className="flex gap-2">
                            <span className="w-[92px] shrink-0 font-semibold text-text-2">{label}</span>
                            <span className="min-w-0 font-code text-[12px] [overflow-wrap:anywhere]">
                              {v.join(", ")}
                            </span>
                          </div>
                        ))}
                  </div>
                )}
              </li>
            );
          })}
        </List>
      ) : (
        <Note>No plugins.</Note>
      )}
    </section>
  );
}

// ---- Memory ----

export function ProjectMemoryTab({ p, scope }: ResourceProps) {
  // Changing project closes its edit dialog and draft; a previous project's file cannot be saved in this view.
  return <MemoryTab key={`${scope.space !== undefined ? "space" : "project"}:${p.id}`} p={p} scope={scope} />;
}

function MemoryTab({ scope }: ResourceProps) {
  const { data, error, reload } = useWorkspaceMemory(scope);
  const [file, setFile] = useState<OpenFile | null>(null);
  const [naming, setNaming] = useState<string | null>(null);
  if (error) return <Note>{error}</Note>;
  if (!data) return <Note>Loading…</Note>;
  const close = () => (setFile(null), void reload());
  return (
    <section aria-label="Memory" className="flex min-w-0 flex-col gap-2.5">
      <div className="flex items-center gap-2">
        <span className="flex-1 text-[12.5px] text-text-3">
          {data.enabled ? plural(data.files.length, "memory file", "memory files") : "Memory is off"}
        </span>
        {data.enabled && (
          <Button variant="outline" onClick={() => setNaming("")}>
            <Plus />
            New memory file
          </Button>
        )}
      </div>
      {naming !== null && (
        <form
          className="flex items-center gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            const name = naming.trim().replace(/^\/+/, "");
            if (!name) return;
            const path = /\.[a-z0-9]+$/i.test(name) ? name : `${name}.md`;
            setNaming(null);
            setFile(workspaceMemoryFile(scope, path, true));
          }}
        >
          <input
            autoFocus
            aria-label="File name"
            placeholder="topics/deploys.md"
            value={naming}
            spellCheck={false}
            onChange={(e) => setNaming(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && setNaming(null)}
            className="flex-1 rounded-sm border border-border-strong bg-bg px-2.5 py-[7px] font-code text-[12.5px] text-text outline-none focus:border-text"
          />
          <Button type="submit" variant="primary" disabled={!naming.trim()}>
            Create
          </Button>
          <Button variant="ghost" onClick={() => setNaming(null)}>
            Cancel
          </Button>
        </form>
      )}
      {data.enabled &&
        (data.files.length ? (
          <List>
            {data.files.map((f) => (
              <li key={f.path}>
                <button
                  type="button"
                  onClick={() =>
                    setFile(workspaceMemoryFile(scope, f.path, false, `Memory · ${tokens(f.tokens)} tokens`))
                  }
                  className="flex w-full items-center gap-3 px-3.5 py-2.5 text-left hover:bg-side"
                >
                  <FileText className="size-[16px] shrink-0 text-text-2" />
                  <span className="min-w-0 flex-1 truncate font-code text-[12.5px]">{f.path}</span>
                  <span className="shrink-0 text-[12px] text-text-3">{tokens(f.tokens)} tokens</span>
                </button>
              </li>
            ))}
          </List>
        ) : (
          <Note>No memory files yet.</Note>
        ))}
      {data.dir && <p className="m-0 font-code text-[11.5px] text-text-3 [overflow-wrap:anywhere]">{data.dir}</p>}
      <FileDialog file={file} onClose={close} />
    </section>
  );
}

// ---- Context ----

// The right column's Context section: the model new chats start on, the project's AGENTS.md and the memory index
// (MEMORY.md) every chat reads first, each with its size. A file opens to read or edit.
export function ContextCard({ p, scope }: ResourceProps) {
  return <ProjectContextCard key={`${scope.space !== undefined ? "space" : "project"}:${p.id}`} p={p} scope={scope} />;
}

function ProjectContextCard({ p, scope }: ResourceProps) {
  const { data, error, reload, setData } = usePage<ProjectContext>(scope, "context");
  const [file, setFile] = useState<OpenFile | null>(null);
  // The project's own model changes what the section shows.
  useEffect(() => void reload(), [p.model, reload]);
  const pick = async (v: string) => {
    try {
      await updateWorkspace(scope, { model: v || null });
      setData(await workspacePage<ProjectContext>(scope, "context"));
    } catch (e) {
      toast(String(e), 6000);
    }
  };
  if (error || !data) {
    return (
      <Card title="Context">
        <span className="text-[13px] text-text-3">{error || "Loading…"}</span>
      </Card>
    );
  }
  const options = [
    { value: "", label: "Default" },
    ...data.models
      .filter((m) => m.value !== "")
      .map((m) => ({ value: m.value, label: m.name ? `${m.name} (${m.value})` : m.value })),
  ];
  if (data.project_model && !options.some((o) => o.value === data.project_model))
    options.push({ value: data.project_model, label: data.project_model });
  const agents = data.agents_md;
  const openAgents = () =>
    setFile({
      name: "AGENTS.md",
      path: agents.path,
      facts: agents.path,
      text: agents.text ?? "",
      editNow: !agents.exists,
      write: (text) =>
        workspacePage<ProjectContext>(scope, "save_instructions", { path: agents.path, text }).then(setData),
    });
  const mem = data.memory_md;
  return (
    <Card title="Context">
      <div className="flex flex-col gap-1">
        <span className="text-[12px] font-semibold text-text-2">Model</span>
        <Select<string>
          label="Model"
          size="sm"
          value={data.project_model || ""}
          onChange={(v) => void pick(v)}
          options={options}
          className="w-full"
        />
      </div>
      <FileLine
        name="AGENTS.md"
        file={agents}
        tag={
          data.claude_md === "link"
            ? "CLAUDE.md links here"
            : data.claude_md === "file"
              ? "CLAUDE.md not read"
              : undefined
        }
        onOpen={openAgents}
      />
      {mem ? (
        <FileLine
          name="MEMORY.md"
          file={mem}
          onOpen={() =>
            setFile({ ...workspaceMemoryFile(scope, "MEMORY.md", !mem.exists, mem.path), name: "MEMORY.md" })
          }
        />
      ) : (
        <div className="flex items-center gap-2 text-[13px]">
          <span className="flex-1 font-code text-[12px]">MEMORY.md</span>
          <span className="text-text-3">Memory off</span>
        </div>
      )}
      <FileDialog file={file} onClose={() => (setFile(null), void reload())} />
    </Card>
  );
}

// ---- Media models ----

interface MediaSlot {
  id: string;
  label: string;
  // The project's pick as "provider/model"; empty: Studio's.
  value: string;
  // What Studio would use: "fal · fal-ai/flux/dev".
  default: string;
  options: { value: string; label: string }[];
  capabilities?: VideoCapabilities | null;
}

interface MediaPage {
  slots: MediaSlot[];
  // Whether the project's chats make media; a Studio project's always do.
  generation: boolean;
  studio: boolean;
}

// The project's media: whether its chats make pictures, video and sound (a Studio project's always do), and for each
// thing they make, Studio's pick or one of the project's own.
export function MediaCard({ scope }: ResourceProps) {
  const { data, error, setData } = usePage<MediaPage>(scope, "media");
  const run = async (action: string, args: Record<string, unknown>) => {
    try {
      setData(await workspacePage<MediaPage>(scope, action, args));
    } catch (e) {
      toast(String(e), 6000);
    }
  };
  if (!error && data && data.studio && !data.slots.length) return null;
  return (
    <Card
      title="Media models"
      action={
        data && !data.studio ? (
          <Switch
            on={data.generation}
            label="Media generation"
            onChange={() => void run("media_generation", { on: !data.generation })}
          />
        ) : undefined
      }
    >
      {error || !data ? (
        <span className="text-[13px] text-text-3">{error || "Loading…"}</span>
      ) : (
        data.generation &&
        data.slots.map((s) => (
          <div key={s.id} className="flex flex-col gap-1">
            <span className="text-[12px] font-semibold text-text-2">{s.label}</span>
            <Select<string>
              label={s.label}
              size="sm"
              value={s.value}
              onChange={(v) => v !== s.value && void run("media_pick", { slot: s.id, value: v })}
              options={[
                { value: "", label: s.default ? `Studio default (${s.default})` : "Studio default" },
                ...s.options,
              ]}
              className="w-full"
            />
            {s.id === "video" && <VideoCapabilitySummary value={s.capabilities} />}
          </div>
        ))
      )}
    </Card>
  );
}

function FileLine({ name, file, tag, onOpen }: { name: string; file: ContextFile; tag?: string; onOpen: () => void }) {
  return (
    <button
      type="button"
      title={file.path}
      onClick={onOpen}
      className="-mx-1.5 flex w-[calc(100%+12px)] flex-col gap-0.5 rounded-sm px-1.5 py-1 text-left hover:bg-surface-2"
    >
      <span className="flex items-center gap-1.5">
        <FileText className="size-[14px] shrink-0 text-text-2" />
        <span className="flex-1 truncate font-code text-[12px]">{name}</span>
        {!file.exists && <span className="text-[12px] text-text-3">Create</span>}
      </span>
      {file.exists && (
        <span className="text-[12px] text-text-3">
          {plural(file.words, "word", "words")} · {tokens(file.tokens)} tokens
        </span>
      )}
      {tag && <Tag className="self-start">{tag}</Tag>}
    </button>
  );
}

function Card({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section aria-label={title} className="flex flex-col gap-2 rounded-md border border-border bg-side px-4 py-3.5">
      <div className="flex min-h-[22px] items-center">
        <Caption>{title}</Caption>
        <span className="flex-1" />
        {action}
      </div>
      {children}
    </section>
  );
}
