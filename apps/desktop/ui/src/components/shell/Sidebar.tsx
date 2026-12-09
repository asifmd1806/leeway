import { Folder, Plus } from "lucide-react";
import { useEffect, useRef } from "react";
import { Button } from "@/components/ui/button";
import { Caption } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { ago } from "@/lib/format";
import {
  newSession,
  pickWorkdir,
  projectName,
  refreshSessions,
  resume,
  setSessionFilter,
  setWorkdirInput,
  useApp,
} from "@/store/app";
import { ArchiveRowButton, PinMark } from "./SessionRow";
import { Mark } from "./Mark";

// The sessions sidebar: opened from the rail, closed when the window opens.
export function Sidebar() {
  const version = useApp((s) => s.info?.version);
  const workdir = useApp((s) => s.workdirInput);
  const focusWorkdir = useApp((s) => s.focusWorkdir);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (focusWorkdir) input.current?.focus();
  }, [focusWorkdir]);
  return (
    <aside aria-label="Sessions" className="flex h-full w-[272px] flex-col gap-3.5 border-r border-border bg-side px-3.5 pb-3 pt-4 max-[860px]:w-[230px]">
      <div className="flex items-center gap-[9px] px-1 py-0.5">
        <Mark />
        <span className="text-[15px] font-semibold tracking-[-.01em]">Leeway</span>
        <span className="ml-auto font-code text-[11px] text-text-3">{version ? `v${version}` : ""}</span>
      </div>
      <Button variant="primary" className="w-full" onClick={() => void newSession()}>
        <Plus />
        New session
      </Button>
      <section className="flex flex-col gap-[7px]">
        <label className="text-[11px] font-semibold uppercase tracking-[.07em] text-text-3" htmlFor="workdir">
          Working folder
        </label>
        <div className="flex gap-1.5">
          <input
            ref={input}
            id="workdir"
            className="field flex-1 font-code text-[12px]"
            placeholder="/path/to/project"
            spellCheck={false}
            value={workdir}
            onChange={(e) => setWorkdirInput(e.target.value)}
            onBlur={() => void refreshSessions()}
            onKeyDown={(e) => {
              if (e.key === "Enter") void refreshSessions();
            }}
          />
          <Tip label="Choose a folder">
            <Button size="icon" aria-label="Choose a folder" onClick={() => void pickWorkdir()}>
              <Folder />
            </Button>
          </Tip>
        </div>
      </section>
      <SessionList />
    </aside>
  );
}

function SessionList() {
  const rows = useApp((s) => s.sessions);
  const all = useApp((s) => s.allFolders);
  const archived = useApp((s) => s.archivedOnly);
  const open = useApp((s) => s.sessionId);
  const projects = useApp((s) => s.projects);
  const none = archived ? "No archived sessions." : all ? "No sessions yet." : "No sessions in this folder.";
  return (
    <section className="flex min-h-0 flex-1 flex-col gap-1.5">
      <div className="flex items-center justify-between px-0.5">
        <Caption>Sessions</Caption>
        <span className="flex gap-2.5">
          <label className="flex cursor-pointer items-center gap-[5px] text-[12px] text-text-3">
            <input type="checkbox" className="m-0" checked={all} onChange={(e) => setSessionFilter({ allFolders: e.target.checked })} /> All folders
          </label>
          <label className="flex cursor-pointer items-center gap-[5px] text-[12px] text-text-3">
            <input type="checkbox" className="m-0" checked={archived} onChange={(e) => setSessionFilter({ archivedOnly: e.target.checked })} /> Archived
          </label>
        </span>
      </div>
      <ul className="-mx-1.5 flex-1 overflow-y-auto px-1.5">
        {!rows.length && <li className="px-2.5 py-2 text-text-3">{none}</li>}
        {rows.map((r) => {
          const cost = r.cost == null ? "" : ` · $${r.cost.toFixed(2)}`;
          const where = all ? ` · ${r.cwd}` : "";
          const project = r.project ? `${projectName(r.project, projects)} · ` : "";
          const active = r.id === open;
          return (
            <li
              key={r.id}
              role="button"
              tabIndex={0}
              title={`${r.id}\n${r.cwd}`}
              onClick={() => void resume(r.id)}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  void resume(r.id);
                }
              }}
              aria-current={active || undefined}
              className={cn(
                "group relative flex cursor-pointer flex-col gap-0.5 rounded-sm py-2 pl-2.5 pr-[34px] hover:bg-surface-2",
                active && "bg-surface-2 before:absolute before:inset-y-2 before:left-0 before:w-0.5 before:rounded-sm before:bg-text",
              )}
            >
              <span className="truncate font-medium">
                {r.pinned && <PinMark className="mr-[5px]" />}
                {r.title || r.id}
              </span>
              <span className="truncate text-[11.5px] text-text-3">
                {project}
                {ago(r.updated)} · {r.turns} turns{cost} · {r.status}
                {where}
              </span>
              <ArchiveRowButton row={r} />
            </li>
          );
        })}
      </ul>
    </section>
  );
}
