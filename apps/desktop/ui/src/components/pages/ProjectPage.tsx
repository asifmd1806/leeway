import { Pencil, Plus } from "lucide-react";
import { ArchiveRowButton } from "@/components/shell/SessionRow";
import { Button } from "@/components/ui/button";
import { Caption, Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { ago, folderLabel, plural } from "@/lib/format";
import type { Project } from "@/lib/types";
import { newChatIn, resume, showPage, useApp } from "@/store/app";
import { BackButton, BackToChat, PageHead, PageWrap } from "./common";
import { openProjectDialog, ProjectMenu } from "./ProjectMenu";

// One project: its folders and its chats.
export function ProjectPage({ p }: { p: Project }) {
  const chats = useApp((s) => s.chats);
  const open = useApp((s) => s.sessionId);
  const showArchived = useApp((s) => s.showArchivedChats);
  const all = chats.filter((c) => c.project === p.id);
  const archived = all.filter((c) => c.archived);
  const rows = showArchived ? all : all.filter((c) => !c.archived);
  const marks = (
    <>
      {p.pinned && <Tag>pinned</Tag>}
      {p.archived && <Tag>archived</Tag>}
    </>
  );
  return (
    <PageWrap>
      <div className="flex flex-wrap gap-1.5">
        <BackButton onClick={() => showPage({ kind: "all" })}>All projects</BackButton>
        <BackToChat />
      </div>
      <PageHead title={p.name} sub={p.pinned || p.archived ? <div className="flex gap-1.5">{marks}</div> : null}>
        <Button variant="primary" onClick={() => void newChatIn(p.id)}>
          <Plus />
          New chat
        </Button>
        <Button onClick={() => openProjectDialog(p)}>
          <Pencil />
          Edit
        </Button>
        <ProjectMenu p={p} outlined />
      </PageHead>
      <section className="grid grid-cols-2 gap-3 max-[700px]:grid-cols-1">
        <div className="flex min-w-0 flex-col gap-1.5 rounded-md border border-border px-3.5 py-3">
          <Caption>Working folder</Caption>
          <code className="font-code text-[12px] [overflow-wrap:anywhere]">{folderLabel(p.workdir)}</code>
          <span className="text-[12.5px] text-text-3">Sessions start here.</span>
        </div>
        <div className="flex min-w-0 flex-col gap-1.5 rounded-md border border-border px-3.5 py-3">
          <Caption>Source folders</Caption>
          {p.sources.length ? (
            <ul className="flex flex-col gap-1">
              {p.sources.map((f, i) => (
                <li key={i} className="font-code text-[12px] [overflow-wrap:anywhere]">
                  {folderLabel(f)}
                </li>
              ))}
            </ul>
          ) : (
            <span className="text-[12.5px] text-text-3">None yet. Edit the project to add the folders its code lives in.</span>
          )}
        </div>
      </section>
      <section className="flex flex-col gap-1.5">
        <div className="flex items-center justify-between px-0.5">
          <Caption>Chats</Caption>
          {archived.length ? (
            <label className="flex cursor-pointer items-center gap-[5px] text-[12px] text-text-3">
              <input type="checkbox" className="m-0" checked={showArchived} onChange={(e) => useApp.setState({ showArchivedChats: e.target.checked })} /> Show
              archived ({archived.length})
            </label>
          ) : null}
        </div>
        <ul className="overflow-hidden rounded-md border border-border [&>li+li]:border-t [&>li+li]:border-border">
          {!rows.length && (
            <li className="px-3.5 py-2.5 text-text-3">{archived.length ? "Every chat here is archived." : "No chats yet. Start one with New chat."}</li>
          )}
          {rows.map((r) => {
            const cost = r.cost == null ? "" : ` · $${r.cost.toFixed(2)}`;
            return (
              <li
                key={r.id}
                role="link"
                tabIndex={0}
                title={r.id}
                onClick={() => void resume(r.id)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void resume(r.id);
                }}
                className={cn("group relative flex cursor-pointer items-center py-2.5 pl-3.5 pr-10 hover:bg-side", r.id === open && "bg-side")}
              >
                <div className="flex min-w-0 flex-col gap-0.5">
                  <span className={cn("truncate font-medium", r.archived && "text-text-3")}>{r.title || r.id}</span>
                  <span className="text-[11.5px] text-text-3">
                    {ago(r.updated)} · {plural(r.turns, "turn", "turns")}
                    {cost} · {r.archived ? "archived" : r.status}
                  </span>
                </div>
                <ArchiveRowButton row={r} />
              </li>
            );
          })}
        </ul>
      </section>
    </PageWrap>
  );
}
