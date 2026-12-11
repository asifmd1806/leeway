// The rest of the project page: its Skills, Plugins and Memory tabs, and the Context and Memory cards on its right.
// What they show is what a new chat in the project would start with (Backend::project_page).

import { ChevronDown, ChevronRight, FileText, Plus, Puzzle, Sparkles } from "lucide-react";
import { useCallback, useEffect, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Caption, Tag } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { FileDialog, type OpenFile } from "@/components/side/FileDialog";
import { openProjectSettings } from "@/components/dialogs/ProjectSettingsDialog";
import { baseName, plural, tokens } from "@/lib/format";
import type { Project } from "@/lib/types";
import { updateProject } from "@/store/app";
import { projectPage, type Instruction, type PluginRow, type ProjectContext, type ProjectMemory, type SkillRow } from "@/store/projectPage";
import { toast } from "@/store/toast";

// One action's answer for a project, loaded when the page opens and again on reload().
function usePage<T>(p: Project, action: string) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState("");
  const reload = useCallback(
    () =>
      projectPage<T>(p.id, action)
        .then((d) => (setData(d), setError("")))
        .catch((e) => setError(String(e))),
    [p.id, action],
  );
  useEffect(() => {
    setData(null);
    void reload();
  }, [reload]);
  return { data, error, reload, setData };
}

const Note = ({ children }: { children: ReactNode }) => <p className="m-0 text-[13px] text-text-3">{children}</p>;
const List = ({ children }: { children: ReactNode }) => (
  <ul className="m-0 list-none overflow-hidden rounded-md border border-border p-0 [&>li+li]:border-t [&>li+li]:border-border">{children}</ul>
);

const memoryFile = (p: Project, path: string, editNow = false, facts = "Memory"): OpenFile => ({
  name: path,
  path,
  facts,
  editNow,
  text: editNow ? "" : undefined,
  read: () => (editNow ? Promise.resolve("") : projectPage<string>(p.id, "memory_read", { path })),
  write: (text) => projectPage(p.id, "memory_save", { path, text }).then(() => undefined),
});

// ---- Skills ----

export function ProjectSkills({ p }: { p: Project }) {
  const { data, error } = usePage<{ skills: SkillRow[] }>(p, "skills");
  if (error) return <Note>{error}</Note>;
  if (!data) return <Note>Loading…</Note>;
  return (
    <section aria-label="Skills" className="flex min-w-0 flex-col gap-2.5">
      <span className="text-[12.5px] text-text-3">{plural(data.skills.length, "skill", "skills")}</span>
      {data.skills.length ? (
        <List>
          {data.skills.map((k) => (
            <li key={k.path} title={k.path} className="flex items-center gap-3 px-3.5 py-2.5">
              <Sparkles className="size-[16px] shrink-0 text-text-2" />
              <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                <span className="flex items-center gap-1.5 font-medium">
                  <span className="truncate">{k.name}</span>
                  {!k.model_invocation && <Tag>slash only</Tag>}
                </span>
                {k.description && <span className="line-clamp-2 text-[12.5px] text-text-2">{k.description}</span>}
              </span>
              <Tag className="shrink-0">{k.from || k.kind}</Tag>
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
export function ProjectPlugins({ p }: { p: Project }) {
  const { data, error, reload } = usePage<{ plugins: PluginRow[] }>(p, "plugins");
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
        <Button variant="outline" onClick={() => openProjectSettings(p.id, "plugins")}>
          <Plus />
          Add plugins
        </Button>
      </div>
      {data.plugins.length ? (
        <List>
          {data.plugins.map((r) => {
            const s = r.summary;
            const parts = s ? [plural(s.skills.length, "skill", "skills"), plural(s.commands.length, "command", "commands"), plural(s.agents.length, "agent", "agents"), plural(s.mcp_servers.length, "MCP server", "MCP servers")] : [];
            const shown = open === r.id;
            return (
              <li key={r.id}>
                <button type="button" onClick={() => setOpen(shown ? null : r.id)} className="flex w-full items-center gap-3 px-3.5 py-2.5 text-left hover:bg-side">
                  <Puzzle className="size-[16px] shrink-0 text-text-2" />
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="flex items-center gap-1.5 font-medium">
                      <span className="truncate">{r.name}</span>
                      {r.version && <span className="text-[12px] font-normal text-text-3">{r.version}</span>}
                      <Tag>{r.project ? "this project" : "all chats"}</Tag>
                      {r.error && <Tag>error</Tag>}
                    </span>
                    {s?.description && <span className="truncate text-[12.5px] text-text-2">{s.description}</span>}
                    <span className="text-[11.5px] text-text-3">
                      {r.marketplace}
                      {parts.length ? ` · ${parts.join(" · ")}` : ""}
                    </span>
                  </span>
                  {shown ? <ChevronDown className="size-4 text-text-3" /> : <ChevronRight className="size-4 text-text-3" />}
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
                            <span className="min-w-0 font-code text-[12px] [overflow-wrap:anywhere]">{v.join(", ")}</span>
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

function useMemory(p: Project) {
  return usePage<ProjectMemory>(p, "memory");
}

export function ProjectMemoryTab({ p }: { p: Project }) {
  const { data, error, reload } = useMemory(p);
  const [file, setFile] = useState<OpenFile | null>(null);
  const [naming, setNaming] = useState<string | null>(null);
  if (error) return <Note>{error}</Note>;
  if (!data) return <Note>Loading…</Note>;
  const close = () => (setFile(null), void reload());
  return (
    <section aria-label="Memory" className="flex min-w-0 flex-col gap-2.5">
      <div className="flex items-center gap-2">
        <span className="flex-1 text-[12.5px] text-text-3">{data.enabled ? plural(data.files.length, "memory file", "memory files") : "Memory is off"}</span>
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
            setFile(memoryFile(p, path, true));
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
                <button type="button" onClick={() => setFile(memoryFile(p, f.path, false, `Memory · ${tokens(f.tokens)} tokens`))} className="flex w-full items-center gap-3 px-3.5 py-2.5 text-left hover:bg-side">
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

// The right column's memory card: the first few files, and the way to all of them.
export function MemoryCard({ p, onAll }: { p: Project; onAll: () => void }) {
  const { data, reload } = useMemory(p);
  const [file, setFile] = useState<OpenFile | null>(null);
  const files = data?.files || [];
  return (
    <Card title="Memory" action={data?.enabled && files.length > 5 ? <Button variant="link" className="text-[12.5px]" onClick={onAll}>All {files.length}</Button> : null}>
      {!data ? (
        <span className="text-[13px] text-text-3">Loading…</span>
      ) : !data.enabled ? (
        <span className="text-[13px] text-text-3">Off</span>
      ) : files.length ? (
        <ul className="m-0 flex list-none flex-col p-0">
          {files.slice(0, 5).map((f) => (
            <li key={f.path}>
              <button type="button" onClick={() => setFile(memoryFile(p, f.path))} className="-mx-1.5 flex w-[calc(100%+12px)] items-center gap-2 rounded-sm px-1.5 py-1 text-left hover:bg-surface-2">
                <span className="min-w-0 flex-1 truncate font-code text-[12px]">{f.path}</span>
                <span className="shrink-0 text-[11.5px] text-text-3">{tokens(f.tokens)}</span>
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <span className="text-[13px] text-text-3">No memory files</span>
      )}
      <FileDialog file={file} onClose={() => (setFile(null), void reload())} />
    </Card>
  );
}

// ---- Context ----

// The right column's context card: the model a new chat starts on and what it is sent. A click opens it.
export function ContextCard({ p }: { p: Project }) {
  const { data, error, reload, setData } = usePage<ProjectContext>(p, "context");
  const [open, setOpen] = useState(false);
  // The project's own model changes what the card shows.
  useEffect(() => void reload(), [p.model, reload]);
  const a = data?.activity;
  return (
    <Card title="Context">
      <button
        type="button"
        disabled={!data}
        onClick={() => setOpen(true)}
        className="-mx-1.5 flex w-[calc(100%+12px)] flex-col gap-1 rounded-sm px-1.5 py-1 text-left hover:enabled:bg-surface-2"
      >
        {error ? (
          <span className="text-[13px] text-text-3">{error}</span>
        ) : !data ? (
          <span className="text-[13px] text-text-3">Loading…</span>
        ) : (
          <>
            <span className="truncate font-code text-[12px]">{data.model}</span>
            <span className="text-[12px] text-text-3">
              {plural(a?.instructions.length || 0, "instruction file", "instruction files")}
              {a ? ` · ${tokens(a.context.used)} tokens` : ""}
            </span>
          </>
        )}
      </button>
      {data && <ContextDialog p={p} open={open} data={data} onClose={() => setOpen(false)} onChange={setData} />}
    </Card>
  );
}

function ContextDialog({ p, open, data, onClose, onChange }: { p: Project; open: boolean; data: ProjectContext; onClose: () => void; onChange: (d: ProjectContext) => void }) {
  const [file, setFile] = useState<OpenFile | null>(null);
  const a = data.activity;
  const options = [{ value: "", label: `Default (${data.settings_model})` }, ...data.models.filter((m) => m.value !== "").map((m) => ({ value: m.value, label: m.name ? `${m.name} (${m.value})` : m.value }))];
  if (data.project_model && !options.some((o) => o.value === data.project_model)) options.push({ value: data.project_model, label: data.project_model });
  const pick = async (v: string) => {
    try {
      await updateProject(p, { model: v || null });
      onChange(await projectPage<ProjectContext>(p.id, "context"));
    } catch (e) {
      toast(String(e), 6000);
    }
  };
  const instruction = (f: Pick<Instruction, "path" | "text">, editNow = false): OpenFile => ({
    name: baseName(f.path),
    path: f.path,
    facts: f.path,
    text: f.text,
    editNow,
    write: (text) => projectPage<ProjectContext>(p.id, "save_instructions", { path: f.path, text }).then(onChange),
  });
  const window = a?.context.window;
  return (
    <Dialog open={open} onClose={onClose} title="Context" className="w-[min(620px,calc(100vw-32px))]">
      <div className="flex flex-col gap-5">
        <div className="flex flex-col gap-1.5">
          <span className="text-[12px] font-semibold text-text-2">Model</span>
          <Select<string> label="Model" value={data.project_model || ""} onChange={(v) => void pick(v)} options={options} className="self-start" />
        </div>
        <div className="flex flex-col gap-1.5">
          <div className="flex items-center">
            <span className="flex-1 text-[12px] font-semibold text-text-2">Instruction files</span>
            {!data.agents_md.exists && (
              <Button variant="outline" size="sm" onClick={() => setFile(instruction({ path: data.agents_md.path, text: "" }, true))}>
                <Plus className="size-[13px]" />
                AGENTS.md
              </Button>
            )}
          </div>
          {a?.instructions.length ? (
            <List>
              {a.instructions.map((f) => (
                <li key={f.path}>
                  <button type="button" title={f.path} onClick={() => setFile(instruction(f))} className="flex w-full items-center gap-3 px-3 py-2 text-left hover:bg-side">
                    <FileText className="size-[15px] shrink-0 text-text-2" />
                    <span className="min-w-0 flex-1 truncate font-code text-[12.5px]">{f.path}</span>
                    <Tag className="shrink-0">{f.kind}</Tag>
                    <span className="shrink-0 text-[12px] text-text-3">{tokens(f.tokens)}</span>
                  </button>
                </li>
              ))}
            </List>
          ) : (
            <span className="text-[13px] text-text-3">None</span>
          )}
        </div>
        {a && (
          <div className="flex flex-col gap-1.5">
            <span className="text-[12px] font-semibold text-text-2">
              Starts with {tokens(a.context.used)}
              {window ? ` of ${tokens(window)}` : ""} tokens
            </span>
            <ul className="m-0 flex list-none flex-col gap-1 p-0 text-[13px]">
              {a.context.categories
                .filter((c) => c.tokens > 0)
                .map((c) => (
                  <li key={c.key} className="flex items-center gap-2">
                    <span className="flex-1">{c.label}</span>
                    <span className="text-text-3">{tokens(c.tokens)}</span>
                  </li>
                ))}
            </ul>
          </div>
        )}
      </div>
      <FileDialog file={file} onClose={() => setFile(null)} />
    </Dialog>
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
