// The project page's Agents tab: the agents its chats can hand work to (the general subagent, and the named agents in
// ~/.leeway/agents and the project's .leeway/agents), each with the runs the project's chats made of it. A run opens
// as its trace: the task, what the agent wrote and every tool call with its result. A named agent's instructions can
// be edited, and "Improve from runs" starts a chat in the project that reads its recent runs and rewrites them.

import { ArrowLeft, Bot, Pencil, Plus, Sparkles } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Tag } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { cn } from "@/lib/cn";
import { ago, plural } from "@/lib/format";
import { Markdown } from "@/lib/markdown";
import type { Project } from "@/lib/types";
import { fillInput, newChatIn } from "@/store/app";
import { GENERAL, projectPage, type AgentDef, type AgentRun, type Agents, type Tier, type Trace } from "@/store/projectPage";
import { toast } from "@/store/toast";

const TIERS: { value: "" | Tier; label: string }[] = [
  { value: "", label: "Any tier" },
  { value: "fast", label: "Fast" },
  { value: "standard", label: "Standard" },
  { value: "deep", label: "Deep" },
];
const tierName = (t?: string | null) => TIERS.find((x) => x.value === (t || ""))?.label || t || "";
const money = (c?: number | null) => (c == null ? "" : c < 0.01 ? ` · $${c.toFixed(4)}` : ` · $${c.toFixed(2)}`);

export function ProjectAgents({ p }: { p: Project }) {
  const [data, setData] = useState<Agents | null>(null);
  const [error, setError] = useState("");
  const [open, setOpen] = useState<string | null>(null);
  const [editing, setEditing] = useState<AgentDef | "new" | null>(null);
  const load = () =>
    projectPage<Agents>(p.id, "agents")
      .then((d) => (setData(d), setError("")))
      .catch((e) => setError(String(e)));
  useEffect(() => {
    setData(null);
    setOpen(null);
    void load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.id]);

  if (error) return <p className="m-0 text-[13px] text-text-3">{error}</p>;
  if (!data) return <p className="m-0 text-[13px] text-text-3">Loading…</p>;
  const runsOf = (name: string) => data.runs.filter((r) => (r.agent || GENERAL) === name);
  const def = open !== null && open !== GENERAL ? data.agents.find((a) => a.name === open) : undefined;

  return (
    <section aria-label="Agents" className="flex min-w-0 flex-col gap-2.5">
      {open !== null && (open === GENERAL || def) ? (
        <AgentDetail p={p} def={def} runs={runsOf(open)} onBack={() => setOpen(null)} onEdit={() => def && setEditing(def)} />
      ) : (
        <>
          <div className="flex items-center gap-2">
            <span className="flex-1 text-[12.5px] text-text-3">{plural(data.agents.length + 1, "agent", "agents")}</span>
            <Button variant="outline" onClick={() => setEditing("new")}>
              <Plus />
              New agent
            </Button>
          </div>
          <ul className="m-0 list-none overflow-hidden rounded-md border border-border p-0 [&>li+li]:border-t [&>li+li]:border-border">
            <AgentLine name="General" description="Any task, on the tier the chat picks" tags={["built in"]} runs={runsOf(GENERAL).length} onOpen={() => setOpen(GENERAL)} />
            {data.agents.map((a) => (
              <AgentLine
                key={a.name}
                name={a.name}
                description={a.description}
                tags={[a.tier ? tierName(a.tier) : "", a.scope === "user" ? "yours" : ""].filter(Boolean)}
                runs={runsOf(a.name).length}
                onOpen={() => setOpen(a.name)}
              />
            ))}
          </ul>
          {!data.subagents && <p className="m-0 text-[12.5px] text-text-3">Subagents are off for this project's chats.</p>}
        </>
      )}
      <AgentDialog
        p={p}
        agent={editing}
        onClose={() => setEditing(null)}
        onSaved={(a) => {
          setEditing(null);
          void load();
          setOpen(a.name);
        }}
      />
    </section>
  );
}

function AgentLine({ name, description, tags, runs, onOpen }: { name: string; description: string; tags: string[]; runs: number; onOpen: () => void }) {
  return (
    <li>
      <button type="button" onClick={onOpen} className="flex w-full items-center gap-3 px-3.5 py-2.5 text-left hover:bg-side">
        <Bot className="size-[18px] shrink-0 text-text-2" />
        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="flex items-center gap-1.5 font-medium">
            <span className="truncate">{name}</span>
            {tags.map((t) => (
              <Tag key={t}>{t}</Tag>
            ))}
          </span>
          {description && <span className="truncate text-[12.5px] text-text-2">{description}</span>}
        </span>
        <span className="shrink-0 text-[12px] text-text-3">{plural(runs, "run", "runs")}</span>
      </button>
    </li>
  );
}

function AgentDetail({ p, def, runs, onBack, onEdit }: { p: Project; def?: AgentDef; runs: AgentRun[]; onBack: () => void; onEdit: () => void }) {
  const [trace, setTrace] = useState<AgentRun | null>(null);
  const improve = async () => {
    if (!def) return;
    try {
      const { text } = await projectPage<{ text: string }>(p.id, "improve", { agent: def.name });
      await newChatIn(p.id);
      fillInput(text);
    } catch (e) {
      toast(String(e), 6000);
    }
  };
  return (
    <>
      <Button variant="ghost" className="self-start py-[5px] pl-1.5 pr-[9px] text-text-3" onClick={onBack}>
        <ArrowLeft />
        All agents
      </Button>
      <div className="flex flex-wrap items-center gap-2">
        <Bot className="size-5 text-text-2" />
        <h2 className="m-0 text-[17px] font-semibold">{def ? def.name : "General"}</h2>
        {def?.tier && <Tag>{tierName(def.tier)}</Tag>}
        <span className="flex-1" />
        {def && (
          <>
            <Button variant="outline" onClick={onEdit}>
              <Pencil />
              Edit
            </Button>
            <Button variant="primary" disabled={!runs.length || p.offline} onClick={() => void improve()}>
              <Sparkles />
              Improve from runs
            </Button>
          </>
        )}
      </div>
      {def?.description && <p className="m-0 text-[13px] text-text-2">{def.description}</p>}
      {def && (
        <div className="max-h-[320px] overflow-y-auto rounded-md border border-border bg-side px-4 py-3 font-chat text-[13.5px] leading-[1.55]" title={def.path}>
          <Markdown text={def.instructions} />
        </div>
      )}
      <h3 className="m-0 mt-1 text-[12px] font-semibold text-text-2">Runs</h3>
      {runs.length ? (
        <ul className="m-0 list-none overflow-hidden rounded-md border border-border p-0 [&>li+li]:border-t [&>li+li]:border-border">
          {runs.map((r) => (
            <li key={`${r.chat}/${r.run}`}>
              <button type="button" onClick={() => setTrace(r)} className="flex w-full flex-col gap-0.5 px-3.5 py-2.5 text-left hover:bg-side">
                <span className="flex min-w-0 items-center gap-1.5">
                  <span className="truncate font-medium">{r.task.split("\n")[0] || "(no task)"}</span>
                  {r.status !== "done" && <Tag className={cn(r.status === "failed" && "border-text-2 text-text")}>{r.status}</Tag>}
                </span>
                <span className="truncate text-[11.5px] text-text-3">
                  {r.chat_title} · {ago(r.created)} · {r.model}
                  {money(r.cost)} · {plural(r.calls, "model call", "model calls")}
                </span>
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <p className="m-0 text-[13px] text-text-3">No runs in this project yet.</p>
      )}
      <TraceDialog p={p} run={trace} onClose={() => setTrace(null)} />
    </>
  );
}

function TraceDialog({ p, run, onClose }: { p: Project; run: AgentRun | null; onClose: () => void }) {
  const [trace, setTrace] = useState<Trace | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    if (!run) return;
    let live = true;
    setTrace(null);
    setError("");
    projectPage<Trace>(p.id, "run", { chat: run.chat, run: run.run })
      .then((t) => live && setTrace(t))
      .catch((e) => live && setError(String(e)));
    return () => {
      live = false;
    };
  }, [p.id, run]);
  return (
    <Dialog open={!!run} onClose={onClose} title={run ? `${run.agent || "General"} · ${run.chat_title}` : ""} className="w-[min(860px,calc(100vw-32px))]">
      {error && <p className="m-0 text-[13px] text-text-3">{error}</p>}
      {!trace && !error && <p className="m-0 text-[13px] text-text-3">Loading…</p>}
      {trace && (
        <div className="flex flex-col gap-3">
          <Step label="Task">
            <pre className="m-0 whitespace-pre-wrap font-chat text-[13.5px] [overflow-wrap:anywhere]">{trace.task.trim()}</pre>
          </Step>
          {trace.steps.map((s, i) =>
            s.kind === "assistant" ? (
              <Step key={i} label="Reply">
                <div className="font-chat text-[13.5px] leading-[1.55]">
                  <Markdown text={s.text} />
                </div>
              </Step>
            ) : s.kind === "call" ? (
              <Step key={i} label={s.name || "Tool"}>
                <pre className="m-0 max-h-[200px] overflow-auto whitespace-pre-wrap rounded-sm bg-surface px-2.5 py-2 font-code text-[12px] [overflow-wrap:anywhere]">{s.text}</pre>
              </Step>
            ) : s.kind === "result" ? (
              <details key={i} className="-mt-2 ml-[92px] text-[12px] text-text-3">
                <summary className="cursor-pointer select-none">Result</summary>
                <pre className="m-0 mt-1 max-h-[260px] overflow-auto whitespace-pre-wrap rounded-sm bg-surface px-2.5 py-2 font-code text-[12px] text-text-2 [overflow-wrap:anywhere]">
                  {s.text}
                </pre>
              </details>
            ) : (
              <Step key={i} label={s.kind === "note" ? "Note" : "Message"}>
                <p className="m-0 whitespace-pre-wrap text-[12.5px] text-text-2">{s.text}</p>
              </Step>
            ),
          )}
          <p className="m-0 text-[12px] text-text-3">{trace.status}</p>
        </div>
      )}
    </Dialog>
  );
}

function Step({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[80px_minmax(0,1fr)] gap-3">
      <span className="truncate pt-0.5 text-[12px] font-semibold text-text-3">{label}</span>
      <div className="min-w-0">{children}</div>
    </div>
  );
}

// Make a new agent in the project's .leeway/agents, or edit one.
function AgentDialog({ p, agent, onClose, onSaved }: { p: Project; agent: AgentDef | "new" | null; onClose: () => void; onSaved: (a: AgentDef) => void }) {
  const editing = agent && agent !== "new" ? agent : null;
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [tier, setTier] = useState<"" | Tier>("");
  const [instructions, setInstructions] = useState("");
  const [saving, setSaving] = useState(false);
  useEffect(() => {
    setName(editing?.name || "");
    setDescription(editing?.description || "");
    setTier(editing?.tier || "");
    setInstructions(editing?.instructions || "");
  }, [agent]); // eslint-disable-line react-hooks/exhaustive-deps
  const save = async () => {
    setSaving(true);
    try {
      const a = await projectPage<AgentDef>(p.id, "save_agent", { name: name.trim(), description, tier, instructions, path: editing?.path || "" });
      onSaved(a);
    } catch (e) {
      toast(String(e), 6000);
    } finally {
      setSaving(false);
    }
  };
  const field = "w-full rounded-sm border border-border-strong bg-bg px-2.5 py-[7px] text-text outline-none focus:border-text";
  return (
    <Dialog
      open={!!agent}
      onClose={onClose}
      title={editing ? `Edit ${editing.name}` : "New agent"}
      className="w-[min(680px,calc(100vw-32px))]"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" disabled={saving || !name.trim() || !instructions.trim()} onClick={() => void save()}>
            {saving ? "Saving…" : "Save"}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3.5">
        <label className="flex flex-col gap-1">
          <span className="text-[12px] font-semibold text-text-2">Name</span>
          <input className={cn(field, "font-code text-[12.5px]")} value={name} placeholder="reviewer" spellCheck={false} onChange={(e) => setName(e.target.value.toLowerCase())} />
        </label>
        <label className="flex flex-col gap-1">
          <span className="text-[12px] font-semibold text-text-2">Description</span>
          <input className={field} value={description} placeholder="Reviews a change for bugs" onChange={(e) => setDescription(e.target.value)} />
        </label>
        <div className="flex flex-col gap-1">
          <span className="text-[12px] font-semibold text-text-2">Tier</span>
          <Select<"" | Tier> label="Tier" value={tier} onChange={setTier} options={TIERS} className="self-start" />
        </div>
        <label className="flex flex-col gap-1">
          <span className="text-[12px] font-semibold text-text-2">Instructions</span>
          <textarea
            className={cn(field, "h-[240px] resize-y font-code text-[12.5px] leading-[1.55]")}
            value={instructions}
            spellCheck={false}
            onChange={(e) => setInstructions(e.target.value)}
          />
        </label>
      </div>
    </Dialog>
  );
}
