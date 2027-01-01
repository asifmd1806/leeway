import { workspaceKey } from "@/lib/workspace";
// The Research workbench's Experiments (view "experiments", the app's own; store/experiments.ts): every experiment of
// the open session's project, with its status. Running ones come first and show their runs as a bar. Status chips
// filter the list; a click opens the experiment in a tab of its own. New experiment makes an empty one; Plan one with
// the agent starts a message asking the agent to plan one.
import { Circle, Disc, Loader, Plus } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Empty } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { ago } from "@/lib/format";
import { fillInput, useApp } from "@/store/app";
import {
  chatsText,
  createExperiment,
  loadExperiments,
  runsText,
  STATUS_LABEL,
  useXp,
  type Experiment,
  type XStatus,
} from "@/store/experiments";
import { openExperimentTab } from "@/store/workbench";

export function ExperimentsView() {
  const list = useXp((s) => s.list);
  const error = useXp((s) => s.error);
  const project = useApp(workspaceKey);
  const chat = useApp((s) => !!s.worker);
  const [filter, setFilter] = useState<XStatus | null>(null);
  const [making, setMaking] = useState(false);

  useEffect(() => {
    void loadExperiments();
  }, [project]);

  const counts = useMemo(() => {
    const c: Record<XStatus, number> = { planned: 0, running: 0, done: 0, failed: 0 };
    for (const x of list || []) c[x.status] = (c[x.status] || 0) + 1;
    return c;
  }, [list]);
  const shown = (list || []).filter((x) => !filter || x.status === filter);
  const total = list?.length ?? 0;

  return (
    <div className="flex h-full min-h-0 flex-col">
      {total > 0 && (
        <div
          className="flex flex-wrap items-center gap-1.5 px-3 pb-2 pt-3"
          role="radiogroup"
          aria-label="Show experiments"
        >
          <Chip on={!filter} onClick={() => setFilter(null)}>
            All {total}
          </Chip>
          {(["running", "planned", "done", "failed"] as XStatus[])
            .filter((st) => counts[st])
            .map((st) => (
              <Chip key={st} on={filter === st} onClick={() => setFilter(filter === st ? null : st)}>
                {STATUS_LABEL[st]} {counts[st]}
              </Chip>
            ))}
        </div>
      )}
      <div className={cn("min-h-0 flex-1 overflow-y-auto px-3 pb-3", !total && "pt-3")}>
        {!project ? (
          <Empty>Experiments belong to a project. Open a chat in a project to see its experiments.</Empty>
        ) : error && !list ? (
          <Empty>{error}</Empty>
        ) : !list ? (
          <Empty>Loading…</Empty>
        ) : !total ? (
          <Empty>Experiments you or the agent make in this project show here, with their status.</Empty>
        ) : !shown.length ? (
          <Empty>No {filter ? STATUS_LABEL[filter].toLowerCase() : ""} experiments.</Empty>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {shown.map((x) => (
              <Card key={x.id} x={x} />
            ))}
          </ul>
        )}
      </div>
      {project && (
        <div className="flex items-center gap-2 border-t border-border px-3 py-2.5">
          <Button variant="primary" size="sm" onClick={() => setMaking(true)}>
            <Plus /> New experiment
          </Button>
          {chat && (
            <Button size="sm" onClick={() => fillInput("Plan an experiment to find out ")}>
              Plan one with the agent
            </Button>
          )}
        </div>
      )}
      {making && <NewExperimentDialog onClose={() => setMaking(false)} />}
    </div>
  );
}

function Chip({ on, onClick, children }: { on: boolean; onClick: () => void; children: React.ReactNode }) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={on}
      onClick={onClick}
      className={cn(
        "rounded-full border px-2.5 py-[3px] text-[12.5px] leading-snug",
        on ? "border-text bg-text text-bg" : "border-border bg-bg text-text-2 hover:bg-surface",
      )}
    >
      {children}
    </button>
  );
}

// The mark of a status, as on the page's status control.
export function StatusMark({ status, className }: { status: XStatus; className?: string }) {
  const cls = cn("shrink-0", className);
  switch (status) {
    case "running":
      return <Loader className={cls} />;
    case "done":
      return <Circle className={cn(cls, "fill-current")} />;
    case "failed":
      return <Disc className={cls} />;
    default:
      return <Circle className={cls} />;
  }
}

export function StatusBadge({ status }: { status: XStatus }) {
  return (
    <span
      className={cn(
        "shrink-0 rounded-[5px] border px-1.5 py-px text-[11.5px] leading-snug",
        status === "running" ? "border-text bg-text text-bg" : "border-border text-text-2",
      )}
    >
      {STATUS_LABEL[status]}
    </span>
  );
}

// The line under an experiment's question: where it stands.
export function standing(x: Experiment): string {
  const day = (t?: number) => (t ? new Date(t * 1000).toLocaleDateString([], { month: "short", day: "numeric" }) : "");
  switch (x.status) {
    case "running":
      return [runsText(x), `updated ${ago(x.updated)}`, chatsText(x)].filter(Boolean).join(" · ");
    case "done":
      return [`Done ${day(x.finished)}`.trim(), runsText(x), x.note || ""].filter(Boolean).join(" · ");
    case "failed":
      return [`Stopped ${day(x.finished)}`.trim(), x.note || ""].filter(Boolean).join(" · ");
    default:
      return ["Planned", runsText(x)].join(" · ");
  }
}

function Card({ x }: { x: Experiment }) {
  const r = x.runs;
  const bar = x.status === "running" && r && r.total > 0 ? Math.min(1, r.done / r.total) : null;
  return (
    <li>
      <button
        type="button"
        onClick={() => openExperimentTab(x.id)}
        className={cn(
          "flex w-full items-start gap-2.5 rounded-[8px] border border-border px-3 py-2.5 text-left hover:bg-surface",
          x.status === "running" && "bg-surface",
        )}
      >
        <StatusMark status={x.status} className="mt-[3px] size-3.5 text-text-2" />
        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="flex items-start gap-2">
            <span className="min-w-0 flex-1 text-[13.5px] font-medium leading-snug text-text [overflow-wrap:anywhere]">
              {x.title}
            </span>
            <StatusBadge status={x.status} />
          </span>
          {x.question && (
            <span className="text-[12.5px] leading-snug text-text-2 [overflow-wrap:anywhere]">{x.question}</span>
          )}
          <span className="truncate text-[12px] text-text-3">{standing(x)}</span>
          {bar != null && (
            <span className="mt-1 block h-[3px] overflow-hidden rounded-full bg-border" aria-hidden>
              <span className="block h-full rounded-full bg-text" style={{ width: `${Math.round(bar * 100)}%` }} />
            </span>
          )}
        </span>
      </button>
    </li>
  );
}

// The title and question form, for New experiment and the page's Edit details.
export function ExperimentFields({
  title,
  question,
  setTitle,
  setQuestion,
}: {
  title: string;
  question: string;
  setTitle: (v: string) => void;
  setQuestion: (v: string) => void;
}) {
  return (
    <>
      <label className="flex flex-col gap-1.5">
        <span className="font-semibold">Title</span>
        <input className="field" value={title} maxLength={400} onChange={(e) => setTitle(e.target.value)} />
      </label>
      <label className="flex flex-col gap-1.5">
        <span className="font-semibold">Question</span>
        <input className="field" value={question} maxLength={400} onChange={(e) => setQuestion(e.target.value)} />
      </label>
    </>
  );
}

function NewExperimentDialog({ onClose }: { onClose: () => void }) {
  const [title, setTitle] = useState("");
  const [question, setQuestion] = useState("");
  const [busy, setBusy] = useState(false);
  const make = async () => {
    if (!title.trim() || busy) return;
    setBusy(true);
    const x = await createExperiment(title.trim(), question.trim());
    setBusy(false);
    if (x) {
      onClose();
      openExperimentTab(x.id);
    }
  };
  return (
    <Dialog
      open
      onClose={onClose}
      title="New experiment"
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={!title.trim() || busy} onClick={() => void make()}>
            {busy ? "Making…" : "Make"}
          </Button>
        </>
      }
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          void make();
        }}
      >
        <ExperimentFields title={title} question={question} setTitle={setTitle} setQuestion={setQuestion} />
        <button type="submit" hidden />
      </form>
    </Dialog>
  );
}
