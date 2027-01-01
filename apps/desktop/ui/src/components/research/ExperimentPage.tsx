// One experiment in a tab of its own (store/experiments.ts): its status, which the person sets here or the agent does,
// its question and the canvas blocks the agent wrote (the table of runs, the results so far). The page is read again
// whenever the experiment's version changes. The ⋯ menu edits the title and question or removes the experiment.
import { MessageSquare, MoreHorizontal, Pencil, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { BlockBody, type CanvasBlock } from "@/components/side/Canvas";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Menu, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { ask, fillInput, useApp } from "@/store/app";
import {
  chatsText,
  editExperiment,
  loadExperiment,
  removeExperiment,
  runsText,
  setExperimentStatus,
  STATUS_LABEL,
  STATUSES,
  useXp,
  type Experiment,
} from "@/store/experiments";
import { closeTab } from "@/store/workbench";
import { ExperimentFields, StatusMark } from "./ExperimentsView";

export function ExperimentPage({ x }: { x: Experiment }) {
  const page = useXp((s) => s.pages[x.id]);
  const projectName = useApp((s) =>
    s.spaceId ? s.spaces.find((p) => p.id === s.spaceId)?.name : s.projects.find((p) => p.id === s.projectId)?.name,
  );
  const chat = useApp((s) => !!s.worker);
  const [editing, setEditing] = useState(false);

  useEffect(() => {
    void loadExperiment(x.id);
  }, [x.id, x.version]);

  const by = chatsText(x);
  const sub = ["Experiment", projectName ? `project ${projectName}` : "", by ? `edited by ${by}` : ""]
    .filter(Boolean)
    .join(" · ");
  const blocks: CanvasBlock[] = page?.blocks || [];
  // The question leads the first facts block, as one more fact, or stands alone when the page opens otherwise.
  const firstFacts = blocks[0]?.type === "facts" && !blocks[0].title ? blocks[0] : null;
  const questionFact = x.question ? [{ label: "Question", value: x.question }] : [];

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex items-center gap-1 border-b border-border px-3 py-1.5">
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="truncate text-[13px] font-medium text-text" title={x.title}>
            {x.title}
          </span>
          <span className="truncate text-[11.5px] text-text-3">{sub}</span>
        </span>
        {chat && (
          <Tip label="Ask about this experiment">
            <Button
              variant="ghost"
              size="act"
              aria-label="Ask about this experiment"
              onClick={() => fillInput(`About the experiment "${x.title}" (${x.id}): `)}
            >
              <MessageSquare />
            </Button>
          </Tip>
        )}
        <Menu>
          <Tip label="More">
            <MenuTrigger asChild>
              <Button variant="ghost" size="act" aria-label="More">
                <MoreHorizontal />
              </Button>
            </MenuTrigger>
          </Tip>
          <MenuContent>
            <MenuItem onSelect={() => setEditing(true)}>
              <Pencil /> Edit details
            </MenuItem>
            <MenuSep />
            <MenuItem
              danger
              onSelect={async () => {
                if (!(await ask(`Remove ${x.title}?`, "It leaves the project, for every chat in it.", "Remove")))
                  return;
                await closeTab(`x:${x.id}`);
                await removeExperiment(x.id);
              }}
            >
              <Trash2 /> Remove experiment
            </MenuItem>
          </MenuContent>
        </Menu>
      </div>
      <div className="@container/xp min-h-0 flex-1 overflow-y-auto">
        <article className="min-h-full bg-bg px-4 py-5 @[440px]/xp:px-6">
          <div className="mx-auto flex max-w-[760px] flex-col gap-4">
            <header className="flex flex-col gap-2.5">
              <span className="text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">Experiment</span>
              <h1 className="m-0 font-chat text-[22px] font-semibold leading-tight text-text">{x.title}</h1>
              <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
                <StatusControl x={x} />
                <span className="text-[12.5px] text-text-3">{progressLine(x)}</span>
              </div>
              {x.note && <p className="m-0 text-[13px] text-text-2">{x.note}</p>}
            </header>
            {!firstFacts && !!questionFact.length && (
              <BlockBody b={{ id: "question", type: "facts", v: 1, items: questionFact }} />
            )}
            {!page ? (
              <p className="m-0 text-[13px] text-text-3">Loading…</p>
            ) : !blocks.length ? (
              <p className="m-0 text-[13px] text-text-3">
                Nothing on the page yet. The agent fills it in as it plans and runs the experiment.
              </p>
            ) : (
              blocks.map((b) => (
                <section key={b.id} data-block={b.id} className="flex flex-col gap-1.5">
                  {b.title && <h2 className="m-0 text-[15px] font-semibold text-text">{b.title}</h2>}
                  <BlockBody b={b === firstFacts ? { ...b, items: [...questionFact, ...(b.items || [])] } : b} />
                </section>
              ))
            )}
          </div>
        </article>
      </div>
      {editing && <EditDialog x={x} onClose={() => setEditing(false)} />}
    </div>
  );
}

// "7 of 12 runs · started Dec 10, 09:12".
function progressLine(x: Experiment): string {
  const at = (t: number) =>
    new Date(t * 1000).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
  const parts = [runsText(x)];
  if (x.status === "done" && x.finished) parts.push(`done ${at(x.finished)}`);
  else if (x.status === "failed" && x.finished) parts.push(`stopped ${at(x.finished)}`);
  else if (x.started) parts.push(`started ${at(x.started)}`);
  return parts.join(" · ");
}

function StatusControl({ x }: { x: Experiment }) {
  return (
    <div
      role="radiogroup"
      aria-label="Status"
      className="inline-flex items-center gap-0.5 rounded-[7px] border border-border bg-surface p-0.5"
    >
      {STATUSES.map((st) => (
        <button
          key={st}
          type="button"
          role="radio"
          aria-checked={x.status === st}
          onClick={() => void setExperimentStatus(x, st)}
          aria-label={STATUS_LABEL[st]}
          title={x.status === st ? undefined : STATUS_LABEL[st]}
          className={cn(
            "flex items-center gap-1.5 whitespace-nowrap rounded-[5px] px-2 py-1 text-[13px] @[440px]/xp:px-2.5",
            x.status === st ? "bg-bg text-text shadow-[0_0_0_1px_var(--border-strong)]" : "text-text-2 hover:text-text",
          )}
        >
          <StatusMark status={st} className="size-3" />
          {/* In a narrow panel only the chosen status keeps its word; the others show their mark. */}
          <span className={cn(x.status !== st && "hidden @[440px]/xp:inline")}>{STATUS_LABEL[st]}</span>
        </button>
      ))}
    </div>
  );
}

function EditDialog({ x, onClose }: { x: Experiment; onClose: () => void }) {
  const [title, setTitle] = useState(x.title);
  const [question, setQuestion] = useState(x.question);
  const save = async () => {
    if (!title.trim()) return;
    await editExperiment(x.id, title.trim(), question.trim());
    onClose();
  };
  return (
    <Dialog
      open
      onClose={onClose}
      title="Edit details"
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={!title.trim()} onClick={() => void save()}>
            Save
          </Button>
        </>
      }
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        <ExperimentFields title={title} question={question} setTitle={setTitle} setQuestion={setQuestion} />
        <button type="submit" hidden />
      </form>
    </Dialog>
  );
}
