// The project page's Artifacts tab: every image, video, recording, PDF, page and other file the project's chats and
// threads kept (store/artifacts.ts, projectArtifacts), newest first, as a grid with a search and a kind filter. One
// opens in the viewer the side panel uses (ArtifactView), with the way back to the grid and to the chat that made it.

import { ArrowLeft } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { ArtifactView, KINDS, kindIcon, timeText } from "@/components/side/Artifacts";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { plural } from "@/lib/format";
import { mediaUrl } from "@/lib/transport";
import type { ArtifactKind, WorkspaceRow, WorkspaceScope, ProjectArtifact } from "@/lib/types";
import { KIND_NAME, workspaceArtifacts, sizeText } from "@/store/artifacts";
import { SearchBox } from "./common";

const key = (a: ProjectArtifact) => `${a.made_by.session}:${a.id}`;

export function ProjectArtifacts({ p, scope, compact }: { p: WorkspaceRow; scope: WorkspaceScope; compact?: boolean }) {
  const [list, setList] = useState<ProjectArtifact[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<ArtifactKind | "">("");
  const [open, setOpen] = useState<string | null>(null);
  const compactView = useRef<HTMLElement>(null);
  // Selecting a card or returning to the gallery removes the focused button.
  // Keep keyboard focus inside the adjacent panel so Escape can still close it.
  useEffect(() => {
    if (compact) compactView.current?.focus();
  }, [compact, open]);
  useEffect(() => {
    let live = true;
    setList(null);
    setFailed(false);
    setOpen(null);
    workspaceArtifacts(scope)
      .then((l) => live && setList(l))
      .catch(() => live && (setFailed(true), setList([])));
    return () => {
      live = false;
    };
  }, [p.id]);

  const all = list || [];
  const q = query.trim().toLowerCase();
  const shown = all.filter(
    (a) => (!kind || a.kind === kind) && (!q || a.title.toLowerCase().includes(q) || a.chat.toLowerCase().includes(q)),
  );
  const kindsHere = KINDS.filter((k) => !k.id || all.some((a) => a.kind === k.id));
  const current = open ? all.find((a) => key(a) === open) : undefined;

  if (current)
    return (
      <section
        ref={compact ? compactView : undefined}
        tabIndex={compact ? -1 : undefined}
        aria-label="Artifact"
        className="flex min-w-0 flex-col gap-2.5 outline-none"
      >
        <Button
          variant="ghost"
          className="self-start py-[5px] pl-1.5 pr-[9px] text-text-3"
          onClick={() => setOpen(null)}
        >
          <ArrowLeft />
          All artifacts
        </Button>
        <div
          className={cn(
            "overflow-hidden rounded-md border border-border bg-bg",
            compact ? "h-[max(240px,min(520px,calc(100vh-250px)))]" : "h-[max(360px,min(760px,calc(100vh-330px)))]",
          )}
        >
          <ArtifactView a={current} />
        </div>
      </section>
    );

  return (
    <section
      ref={compact ? compactView : undefined}
      tabIndex={compact ? -1 : undefined}
      aria-label="Artifacts"
      className="flex min-w-0 flex-col gap-2.5 outline-none"
    >
      <div className="flex flex-wrap items-center gap-2">
        <SearchBox value={query} onChange={setQuery} label={`Search ${p.name}'s artifacts`} />
        <select
          value={kind}
          onChange={(e) => setKind(e.target.value as ArtifactKind | "")}
          aria-label="Kind"
          className="h-[34px] rounded-sm border border-border-strong bg-bg px-2 text-[13px] text-text-2 outline-none focus:border-text"
        >
          {kindsHere.map((k) => (
            <option key={k.id} value={k.id}>
              {k.label}
            </option>
          ))}
        </select>
      </div>
      <span className="text-[12.5px] text-text-3">
        {list === null
          ? "Loading…"
          : q || kind
            ? plural(shown.length, "artifact matches", "artifacts match")
            : plural(all.length, "artifact", "artifacts")}
      </span>
      {list !== null && !shown.length ? (
        <div className="rounded-md border border-border px-3.5 py-6 text-center text-text-3">
          {failed
            ? "The artifacts could not be listed."
            : all.length
              ? "No artifacts match."
              : "Images, videos, recordings and other files this project's chats make show here."}
        </div>
      ) : (
        <ul
          className={cn(
            "m-0 grid list-none gap-3 p-0",
            compact
              ? "grid-cols-[repeat(auto-fill,minmax(min(150px,100%),1fr))]"
              : "grid-cols-[repeat(auto-fill,minmax(180px,1fr))]",
          )}
        >
          {shown.map((a) => (
            <Card
              bot={scope.project !== undefined && p.id === scope.project && "kind" in p && p.kind === "bot"}
              key={key(a)}
              a={a}
              onOpen={() => setOpen(key(a))}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

function Card({ a, onOpen, bot }: { a: ProjectArtifact; onOpen: () => void; bot?: boolean }) {
  const [broken, setBroken] = useState(false);
  const picture = a.kind === "image" && !a.gone && !broken;
  const dims = a.width && a.height ? ` · ${a.width}×${a.height}` : "";
  return (
    <li>
      <button
        type="button"
        onClick={onOpen}
        className="flex w-full flex-col overflow-hidden rounded-md border border-border bg-bg text-left hover:border-border-strong focus-visible:border-text"
      >
        <span className="grid aspect-[16/10] w-full place-items-center overflow-hidden border-b border-border bg-surface text-text-3 [&>svg]:size-6">
          {picture ? (
            <img
              src={mediaUrl(a.made_by.session, a.id)}
              alt=""
              loading="lazy"
              onError={() => setBroken(true)}
              className="size-full object-cover"
            />
          ) : (
            kindIcon(a.kind)
          )}
        </span>
        <span className="flex min-w-0 flex-col gap-0.5 px-2.5 py-2">
          <span
            className={cn(
              "truncate text-[13px] font-medium text-text",
              a.gone && "text-text-3 line-through decoration-text-3/60",
            )}
          >
            {a.title}
          </span>
          <span className="truncate text-[11.5px] text-text-3">
            {a.gone ? "The file is gone" : `${KIND_NAME[a.kind]}${dims} · ${sizeText(a.size)}`}
          </span>
          <span className="flex min-w-0 items-center gap-1.5 text-[11.5px] text-text-3">
            <span className="truncate">
              {a.chat} · {timeText(a.created)}
            </span>
            {a.made_by.thread_of && <Tag className="shrink-0">{bot ? "task" : "thread"}</Tag>}
          </span>
        </span>
      </button>
    </li>
  );
}
