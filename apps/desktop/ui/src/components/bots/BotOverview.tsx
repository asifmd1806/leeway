// The side panel's one view in a bot's chat: everything the bot has, in one place. Two layouts while we choose:
// "all" lists its memory, artifacts and routines one under another; "page" is the bot's page (picture, name and
// purpose) with Memory, Artifacts and Routines as tabs under it.

import { CalendarClock, ChevronRight, FileText, Plus } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { ArtifactRow } from "@/components/side/Artifacts";
import { Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { bytes } from "@/lib/format";
import { Markdown } from "@/lib/markdown";
import type { Bot, ProjectArtifact } from "@/lib/types";
import { showPage } from "@/store/app";
import { refreshOthers, useArt } from "@/store/artifacts";
import { projectPage, type ProjectMemory } from "@/store/projectPage";
import { describeWhen, nextLabel, openScheduleDialog, refreshSchedules, useSched } from "@/store/schedules";
import { BotPicture } from "./BotPicture";

export function BotOverview({ b, layout }: { b: Bot; layout: "all" | "page" }) {
  return layout === "all" ? <AllInOne b={b} /> : <PageLike b={b} />;
}

function AllInOne({ b }: { b: Bot }) {
  const mem = useMemory(b);
  const arts = useArtifacts();
  const routines = useRoutines(b);
  return (
    <div className="h-full overflow-y-auto pb-4">
      <Section title="Memory" count={mem?.files.length}>
        <MemoryList b={b} mem={mem} />
      </Section>
      <Section title="Artifacts" count={arts.length}>
        <ArtifactList arts={arts} />
      </Section>
      <Section title="Routines" count={routines.length} add={() => openScheduleDialog(null, b.id, b.id)}>
        <RoutineList list={routines} />
      </Section>
    </div>
  );
}

const TABS = ["Memory", "Artifacts", "Routines"] as const;

function PageLike({ b }: { b: Bot }) {
  const [tab, setTab] = useState<(typeof TABS)[number]>("Memory");
  const mem = useMemory(b);
  const arts = useArtifacts();
  const routines = useRoutines(b);
  const counts = { Memory: mem?.files.length ?? 0, Artifacts: arts.length, Routines: routines.length };
  return (
    <div className="flex h-full min-h-0 flex-col">
      <header className="flex items-center gap-3 px-3 pb-2 pt-3">
        <BotPicture name={b.name} picture={b.picture} dim={b.paused || b.offline} />
        <div className="flex min-w-0 flex-col gap-0.5">
          <span className="truncate text-[15px] font-semibold">{b.name}</span>
          <span className="line-clamp-2 text-[12px] text-text-2">{b.purpose}</span>
        </div>
      </header>
      <div role="tablist" className="flex gap-1 border-b border-border px-2">
        {TABS.map((t) => (
          <button
            key={t}
            type="button"
            role="tab"
            aria-selected={tab === t}
            onClick={() => setTab(t)}
            className={cn("-mb-px border-b-2 px-2 pb-1.5 pt-1 text-[12.5px]", tab === t ? "border-text font-medium" : "border-transparent text-text-2 hover:text-text")}
          >
            {t} <span className="text-text-3">{counts[t]}</span>
          </button>
        ))}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto py-2">
        {tab === "Memory" && <MemoryList b={b} mem={mem} />}
        {tab === "Artifacts" && <ArtifactList arts={arts} />}
        {tab === "Routines" && (
          <>
            <button type="button" onClick={() => openScheduleDialog(null, b.id, b.id)} className="mx-3 mb-1 flex items-center gap-1.5 text-[12.5px] text-text-2 hover:text-text [&>svg]:size-3.5">
              <Plus />
              New routine
            </button>
            <RoutineList list={routines} />
          </>
        )}
      </div>
    </div>
  );
}

function Section({ title, count, add, children }: { title: string; count?: number; add?: () => void; children: ReactNode }) {
  return (
    <section className="pt-3">
      <h3 className="m-0 flex items-center gap-1.5 px-3 pb-1 text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">
        <span className="flex-1">
          {title} {count ? <span className="font-normal">{count}</span> : null}
        </span>
        {add && (
          <button type="button" aria-label={`New ${title.toLowerCase().replace(/s$/, "")}`} onClick={add} className="grid size-5 place-items-center rounded-sm hover:bg-surface-2 hover:text-text [&>svg]:size-3.5">
            <Plus />
          </button>
        )}
      </h3>
      {children}
    </section>
  );
}

const Empty = ({ children }: { children: ReactNode }) => <p className="m-0 px-3 py-1.5 text-[12.5px] text-text-3">{children}</p>;

function useMemory(b: Bot) {
  const [mem, setMem] = useState<ProjectMemory | null>(null);
  useEffect(() => void projectPage<ProjectMemory>(b.id, "memory").then(setMem, () => setMem(null)), [b.id]);
  return mem;
}

function useArtifacts() {
  const list = useArt((s) => s.list);
  const others = useArt((s) => s.others);
  useEffect(() => void refreshOthers(), []);
  return [...list, ...others].sort((x, y) => y.created - x.created);
}

function useRoutines(b: Bot) {
  const all = useSched((s) => s.list);
  useEffect(() => void refreshSchedules(), []);
  return all.filter((s) => s.bot === b.id);
}

// Each memory file as a row that opens in place; MEMORY.md starts open.
function MemoryList({ b, mem }: { b: Bot; mem: ProjectMemory | null }) {
  const [open, setOpen] = useState<Record<string, boolean>>({});
  if (!mem) return null;
  if (!mem.enabled) return <Empty>Memory is off in Settings.</Empty>;
  if (!mem.files.length) return <Empty>Nothing kept yet.</Empty>;
  return (
    <ul className="m-0 list-none p-0 px-1.5">
      {mem.files.map((f) => {
        const shown = open[f.path] ?? f.path === "MEMORY.md";
        return (
          <li key={f.path}>
            <button
              type="button"
              aria-expanded={shown}
              onClick={() => setOpen((o) => ({ ...o, [f.path]: !shown }))}
              className="flex w-full items-center gap-2 rounded-sm px-1.5 py-1.5 text-left hover:bg-surface-2"
            >
              <ChevronRight className={cn("size-3.5 shrink-0 text-text-3 transition-transform", shown && "rotate-90")} />
              <FileText className="size-4 shrink-0 text-text-2" />
              <span className="min-w-0 flex-1 truncate text-[13px]">{f.path}</span>
              <span className="shrink-0 text-[11.5px] text-text-3">{bytes(f.bytes)}</span>
            </button>
            {shown && <MemoryFileText b={b} path={f.path} />}
          </li>
        );
      })}
    </ul>
  );
}

function MemoryFileText({ b, path }: { b: Bot; path: string }) {
  const [text, setText] = useState<string | null>(null);
  useEffect(() => void projectPage<string>(b.id, "memory_read", { path }).then(setText, (e) => setText(String(e))), [b.id, path]);
  if (text === null) return null;
  return (
    <div className="mb-1 ml-[26px] mr-1.5 border-l border-border pl-3 text-[12.5px] [&_h1]:text-[14px] [&_h2]:text-[13px]">
      {/\.(md|markdown)$/i.test(path) ? <Markdown text={text} /> : <pre className="m-0 whitespace-pre-wrap font-code text-[12px]">{text}</pre>}
    </div>
  );
}

function ArtifactList({ arts }: { arts: ReturnType<typeof useArtifacts> }) {
  const session = useArt((s) => s.session);
  if (!arts.length) return <Empty>Nothing kept yet.</Empty>;
  return (
    <ul className="m-0 list-none p-0 px-1.5">
      {arts.map((a) => {
        const other = "chat" in a ? (a as ProjectArtifact) : null;
        return <ArtifactRow key={`${a.made_by.session}:${a.id}`} a={a} session={other ? a.made_by.session : session || ""} gone={!!other?.gone} chat={other?.chat} />;
      })}
    </ul>
  );
}

function RoutineList({ list }: { list: ReturnType<typeof useRoutines> }) {
  if (!list.length) return <Empty>No routines yet.</Empty>;
  return (
    <ul className="m-0 list-none p-0 px-1.5">
      {list.map((s) => {
        const next = nextLabel(s);
        return (
          <li key={s.id}>
            <button type="button" onClick={() => showPage({ kind: "schedule", id: s.id })} className="flex w-full items-start gap-2.5 rounded-sm px-1.5 py-1.5 text-left hover:bg-surface-2">
              <CalendarClock className={cn("mt-px size-4 shrink-0", s.paused ? "text-text-3" : "text-text-2")} />
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="flex min-w-0 items-center gap-1.5 text-[13px]">
                  <span className="truncate">{s.name}</span>
                  {s.paused && <Tag>paused</Tag>}
                </span>
                <span className="truncate text-[11.5px] text-text-3">
                  {describeWhen(s.when)}
                  {next ? ` · next ${next}` : ""}
                </span>
              </span>
            </button>
          </li>
        );
      })}
    </ul>
  );
}
