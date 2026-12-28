// The side panel's views of a bot, one tab each, opened from the buttons in its chat's header: its routines, its memory
// files and its artifacts. A memory file opens whole in a dialog.

import { CalendarClock, FileText, Plus } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { ArtifactRow } from "@/components/side/Artifacts";
import { FileDialog, type OpenFile } from "@/components/side/FileDialog";
import { Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { bytes } from "@/lib/format";
import type { Bot, ProjectArtifact } from "@/lib/types";
import { showPage } from "@/store/app";
import { refreshOthers, useArt } from "@/store/artifacts";
import { projectPage, type ProjectMemory } from "@/store/projectPage";
import { nextLabel, openScheduleDialog, refreshSchedules, repeatsLabel, stateWord, useSched } from "@/store/schedules";

// Routines, with a row at the end to add one.
export function BotRoutines({ b }: { b: Bot }) {
  const routines = useRoutines(b);
  return (
    <View>
      <RoutineList list={routines} />
      <ul className="m-0 list-none p-0 px-1.5">
        <li>
          <button
            type="button"
            onClick={() => openScheduleDialog(null, b.id, b.id)}
            className="flex w-full items-center gap-2.5 rounded-sm px-1.5 py-1.5 text-left text-[13px] text-text-2 hover:bg-surface-2 hover:text-text"
          >
            <Plus className="size-4 shrink-0" />
            New routine
          </button>
        </li>
      </ul>
    </View>
  );
}

export function BotMemoryView({ b }: { b: Bot }) {
  const mem = useMemory(b);
  return (
    <View>
      <MemoryList b={b} mem={mem} />
    </View>
  );
}

// Bots keep many artifacts: the list scrolls with no scroll bar.
export function BotArtifacts() {
  const arts = useArtifacts();
  return <View>{arts.length ? <BotArtifactRows arts={arts} /> : <Empty>Nothing kept yet.</Empty>}</View>;
}

const View = ({ children }: { children: ReactNode }) => (
  <div className="scroll-hidden h-full overflow-y-auto pb-4 pt-2">{children}</div>
);

const Empty = ({ children }: { children: ReactNode }) => (
  <p className="m-0 px-3 py-1.5 text-[12.5px] text-text-3">{children}</p>
);

function useMemory(b: Bot) {
  const [mem, setMem] = useState<ProjectMemory | null>(null);
  useEffect(() => void projectPage<ProjectMemory>(b.id, "memory").then(setMem, () => setMem(null)), [b.id]);
  return mem;
}

export function useArtifacts() {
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

// Each memory file as a row; a click opens the whole file in a dialog, where it can be edited.
function MemoryList({ b, mem }: { b: Bot; mem: ProjectMemory | null }) {
  const [file, setFile] = useState<OpenFile | null>(null);
  if (!mem) return null;
  if (!mem.enabled) return <Empty>Memory is off in Settings.</Empty>;
  if (!mem.files.length) return <Empty>Nothing kept yet.</Empty>;
  const open = (path: string) =>
    setFile({
      name: path,
      path,
      facts: "Memory",
      read: () => projectPage<string>(b.id, "memory_read", { path }),
      write: (text) => projectPage(b.id, "memory_save", { path, text }).then(() => undefined),
    });
  return (
    <>
      <ul className="m-0 list-none p-0 px-1.5">
        {mem.files.map((f) => (
          <li key={f.path}>
            <button
              type="button"
              onClick={() => open(f.path)}
              className="flex w-full items-center gap-2.5 rounded-sm px-1.5 py-1.5 text-left hover:bg-surface-2"
            >
              <FileText className="size-4 shrink-0 text-text-2" />
              <span className="min-w-0 flex-1 truncate text-[13px]">{f.path}</span>
              <span className="shrink-0 text-[11.5px] text-text-3">{bytes(f.bytes)}</span>
            </button>
          </li>
        ))}
      </ul>
      <FileDialog file={file} onClose={() => setFile(null)} />
    </>
  );
}

/** Shared rows for the full artifact view and the latest-three task summary. */
export function BotArtifactRows({ arts }: { arts: ReturnType<typeof useArtifacts> }) {
  const session = useArt((s) => s.session);
  return (
    <ul className="m-0 list-none p-0 px-1.5">
      {arts.map((a) => {
        const other = "chat" in a ? (a as ProjectArtifact) : null;
        return (
          <ArtifactRow
            key={`${a.made_by.session}:${a.id}`}
            a={a}
            session={other ? a.made_by.session : session || ""}
            gone={!!other?.gone}
            chat={other?.chat}
          />
        );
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
            <button
              type="button"
              onClick={() => showPage({ kind: "schedule", id: s.id })}
              className="flex w-full items-start gap-2.5 rounded-sm px-1.5 py-1.5 text-left hover:bg-surface-2"
            >
              <CalendarClock className={cn("mt-px size-4 shrink-0", stateWord(s) ? "text-text-3" : "text-text-2")} />
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="flex min-w-0 items-center gap-1.5 text-[13px]">
                  <span className="truncate">{s.name}</span>
                  {stateWord(s) && <Tag>{stateWord(s)}</Tag>}
                </span>
                <span className="truncate text-[11.5px] text-text-3">
                  {repeatsLabel(s)}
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
