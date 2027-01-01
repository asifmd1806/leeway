import { Archive, Pin, Plus } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Segmented, Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { ago, folderLabel, plural } from "@/lib/format";
import type { Project, SessionRow } from "@/lib/types";
import { openSpacePrimary, plainProjects, resume, showPage, useApp } from "@/store/app";
import { PageHead, PageWrap, SearchBox } from "./common";
import { openProjectDialog, ProjectMenu } from "./ProjectMenu";

const CARD_HITS = 3;
const matches = (text: string | null | undefined, q: string) => (text || "").toLowerCase().includes(q);
type Filter = "active" | "pinned" | "archived" | "all";
const KEEP: Record<Filter, (p: Project) => boolean> = {
  active: (p) => !p.archived,
  pinned: (p) => p.pinned && !p.archived,
  archived: (p) => p.archived,
  all: () => true,
};

// Every project, as cards; a search also finds the chats in them.
export function ProjectsPage() {
  const projects = plainProjects(useApp((s) => s.projects));
  const chats = useApp((s) => s.chats);
  const filter = useApp((s) => s.projectFilter);
  const [query, setQuery] = useState("");
  const q = query.trim().toLowerCase();
  const rows: [Project, SessionRow[] | null][] = [];
  for (const p of projects.filter(KEEP[filter])) {
    if (!q) {
      rows.push([p, null]);
      continue;
    }
    const own =
      matches(p.name, q) || matches(folderLabel(p.workdir), q) || p.sources.some((f) => matches(folderLabel(f), q));
    const hits = chats.filter((c) => c.project === p.id && !c.archived && matches(c.title || c.id, q));
    if (own || hits.length) rows.push([p, hits]);
  }
  const archived = projects.filter((p) => p.archived).length;
  return (
    <PageWrap>
      <PageHead
        title="Spaces"
        sub={
          <p className="m-0 text-[12.5px] text-text-3">{`${plural(projects.length, "Space", "Spaces")}, ${archived} archived`}</p>
        }
      >
        <Button variant="primary" onClick={() => openProjectDialog(null)}>
          <Plus />
          New Space
        </Button>
      </PageHead>
      <div className="flex flex-wrap items-center gap-2.5">
        <SearchBox value={query} onChange={setQuery} label="Search Spaces and chats" />
        <Segmented<Filter>
          label="Which Spaces"
          value={filter}
          onChange={(v) => useApp.setState({ projectFilter: v })}
          options={[
            { value: "active", label: "Active" },
            { value: "pinned", label: "Pinned" },
            { value: "archived", label: "Archived" },
            { value: "all", label: "All" },
          ]}
        />
      </div>
      {rows.length ? (
        <div className="grid grid-cols-[repeat(auto-fill,minmax(250px,1fr))] gap-3">
          {rows.map(([p, hits]) => (
            <ProjectCard key={p.id} p={p} hits={hits} />
          ))}
        </div>
      ) : (
        <p className="m-0 p-1.5 text-text-3">
          {projects.length ? "No Spaces match." : "No Spaces yet. Make one with New Space."}
        </p>
      )}
      <div className="mt-2 flex flex-wrap items-center justify-between gap-2 border-t border-border pt-3">
        <p className="m-0 text-[12px] text-text-3">Existing channel conversations are preserved separately.</p>
        <Button variant="ghost" size="sm" className="text-text-3" onClick={() => showPage({ kind: "channels" })}>
          <Archive />
          Open legacy channels
        </Button>
      </div>
    </PageWrap>
  );
}

function ProjectCard({ p, hits }: { p: Project; hits: SessionRow[] | null }) {
  const open = () => {
    if (p.primary_session_id && !p.offline) {
      void openSpacePrimary(p.id).catch(() => showPage({ kind: "project", id: p.id }));
    } else showPage({ kind: "project", id: p.id });
  };
  const bits = [plural(p.sources.length, "source folder", "source folders")];
  if (p.offline) bits.push(`${p.workdir.host} offline`);
  else {
    bits.push(plural(p.chats, "chat", "chats"));
    if (p.archived_chats) bits.push(`${p.archived_chats} archived`);
    bits.push(`active ${ago(p.last_active)}`);
  }
  return (
    <div
      role="link"
      tabIndex={0}
      onClick={open}
      onKeyDown={(e) => {
        if (e.key === "Enter" && e.target === e.currentTarget) open();
      }}
      className="flex min-w-0 cursor-pointer flex-col gap-1.5 rounded-md border border-border bg-bg px-3.5 pb-3 pt-3.5 transition-colors hover:border-border-strong hover:bg-side"
    >
      <div className="flex min-w-0 items-center gap-1.5">
        <span className={cn("truncate text-[14.5px] font-semibold", p.offline && "text-text-3")}>{p.name}</span>
        {p.pinned && <Pin aria-label="Pinned" className="size-[13px] shrink-0 text-text-3" />}
        {p.archived && <Tag>archived</Tag>}
        <span className="flex-1" />
        <ProjectMenu p={p} />
      </div>
      <div className="truncate font-code text-[11.5px] text-text-2" title={folderLabel(p.workdir)}>
        {folderLabel(p.workdir)}
      </div>
      <div className="text-[12px] text-text-3">{bits.join(" · ")}</div>
      {hits?.length ? (
        <ul className="mt-1 flex flex-col gap-px border-t border-border pt-1.5">
          {hits.slice(0, CARD_HITS).map((c) => (
            <li
              key={c.id}
              role="link"
              tabIndex={0}
              onClick={(e) => {
                e.stopPropagation();
                void resume(c.id);
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.stopPropagation();
                  void resume(c.id);
                }
              }}
              className="-mx-1.5 flex items-baseline gap-2 rounded-sm px-1.5 py-1 text-[13px] hover:bg-surface-2"
            >
              <span className="min-w-0 flex-1 truncate">{c.title || c.id}</span>
              <span className="whitespace-nowrap text-[11px] text-text-3">{ago(c.updated)}</span>
            </li>
          ))}
          {hits.length > CARD_HITS && (
            <li className="px-1.5 py-1 text-[11px] text-text-3">and {hits.length - CARD_HITS} more</li>
          )}
        </ul>
      ) : null}
    </div>
  );
}
