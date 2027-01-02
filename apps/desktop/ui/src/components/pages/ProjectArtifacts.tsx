// The project page's Artifacts tab: every image, video, recording, PDF, page and other file the project's chats and
// threads kept (store/artifacts.ts, projectArtifacts), newest first, as a grid with a search and a kind filter. One
// opens in the viewer the side panel uses (ArtifactView), with the way back to the grid and to the chat that made it.

import { ArrowLeft } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { canvasPage, type CanvasPage } from "@/components/side/Canvas";
import {
  artifactIdentity,
  collectArtifacts,
  canvasPreviewLines,
  sourceArtifact,
  type ArtifactCollection,
} from "@/lib/artifactCollections";
import { ArtifactView, KINDS, kindIcon, timeText } from "@/components/side/Artifacts";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { plural } from "@/lib/format";
import { mediaUrl } from "@/lib/transport";
import type { ArtifactKind, WorkspaceRow, WorkspaceScope, ProjectArtifact } from "@/lib/types";
import { KIND_NAME, workspaceArtifacts, sizeText } from "@/store/artifacts";
import { toast } from "@/store/toast";
import { SearchBox } from "./common";

const key = artifactIdentity;

export function ProjectArtifacts({
  p,
  scope,
  compact,
  collection = "all",
}: {
  p: WorkspaceRow;
  scope: WorkspaceScope;
  compact?: boolean;
  collection?: ArtifactCollection;
}) {
  const canvas = collection === "canvas";
  const [list, setList] = useState<ProjectArtifact[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<ArtifactKind | "">("");
  const [open, setOpen] = useState<string | null>(null);
  const [returnCanvas, setReturnCanvas] = useState<string | null>(null);
  const compactView = useRef<HTMLElement>(null);
  const cardNodes = useRef(new Map<string, HTMLButtonElement>());
  const returnFocus = useRef<string | null>(null);
  // Selecting a card or returning to the gallery removes the focused button.
  // Keep keyboard focus inside the adjacent panel so Escape can still close it.
  useEffect(() => {
    if (!compact) return;
    const returning = !open && returnFocus.current ? cardNodes.current.get(returnFocus.current) : null;
    if (!open) returnFocus.current = null;
    (returning || compactView.current)?.focus();
  }, [compact, open]);
  useEffect(() => {
    let live = true;
    setList(null);
    setFailed(false);
    setOpen(null);
    setReturnCanvas(null);
    workspaceArtifacts(scope)
      .then((l) => live && setList(l))
      .catch(() => live && (setFailed(true), setList([])));
    return () => {
      live = false;
    };
  }, [p.id, collection]);

  const all = collectArtifacts(list || [], collection);
  const q = query.trim().toLowerCase();
  const shown = all.filter(
    (a) => (!kind || a.kind === kind) && (!q || a.title.toLowerCase().includes(q) || a.chat.toLowerCase().includes(q)),
  );
  const kindsHere = KINDS.filter((k) => !k.id || all.some((a) => a.kind === k.id));
  // A canvas may link to a file in another task. Only follow an exact source
  // identity already listed in this same Bot; keep that preview in this panel.
  const current = open ? (returnCanvas ? list || [] : all).find((a) => key(a) === open) : undefined;
  const openLinked = (session: string, id: string) => {
    const target = (list || []).find((a) => key(a) === sourceArtifact(session, id));
    if (!target || target.gone) return toast("This linked artifact is unavailable in the bot.");
    if (!open || key(target) === open) return;
    setReturnCanvas(returnCanvas || open);
    setOpen(key(target));
  };

  if (current)
    return (
      <section
        ref={compact ? compactView : undefined}
        tabIndex={compact ? -1 : undefined}
        aria-label={canvas ? "Canvas preview" : "Artifact"}
        className="flex min-w-0 flex-col gap-2.5 outline-none"
      >
        <Button
          variant="ghost"
          className="self-start py-[5px] pl-1.5 pr-[9px] text-text-3"
          onClick={() => {
            if (returnCanvas) {
              setOpen(returnCanvas);
              setReturnCanvas(null);
            } else {
              returnFocus.current = open;
              setOpen(null);
            }
          }}
        >
          <ArrowLeft />
          {returnCanvas ? "Back to canvas" : canvas ? "All canvases" : "All artifacts"}
        </Button>
        <div
          className={cn(
            "overflow-hidden rounded-md border border-border bg-bg",
            compact ? "h-[max(240px,min(520px,calc(100vh-250px)))]" : "h-[max(360px,min(760px,calc(100vh-330px)))]",
          )}
        >
          <ArtifactView
            key={key(current)}
            a={current}
            ask={!canvas}
            allowRemove={!canvas}
            onOpenCanvasMedia={canvas ? openLinked : undefined}
          />
        </div>
      </section>
    );

  return (
    <section
      ref={compact ? compactView : undefined}
      tabIndex={compact ? -1 : undefined}
      aria-label={canvas ? "Canvases" : "Artifacts"}
      className="flex min-w-0 flex-col gap-2.5 outline-none"
    >
      <div className="flex flex-wrap items-center gap-2">
        <SearchBox
          value={query}
          onChange={setQuery}
          label={canvas ? "Search canvases" : `Search ${p.name}'s artifacts`}
        />
        {!canvas && (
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
        )}
      </div>
      {!canvas && (
        <span className="text-[12.5px] text-text-3">
          {list === null
            ? "Loading…"
            : q || kind
              ? plural(shown.length, "artifact matches", "artifacts match")
              : plural(all.length, "artifact", "artifacts")}
        </span>
      )}
      {canvas && list === null && (
        <span role="status" className="text-[12.5px] text-text-3">
          Loading…
        </span>
      )}
      {list !== null && !shown.length ? (
        <div className="rounded-md border border-border px-3.5 py-6 text-center text-text-3">
          {failed
            ? canvas
              ? "The canvases could not be listed."
              : "The artifacts could not be listed."
            : all.length
              ? canvas
                ? "No canvases match."
                : "No artifacts match."
              : canvas
                ? "No canvases yet."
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
              canvas={canvas}
              register={(node) => {
                if (node) cardNodes.current.set(key(a), node);
                else cardNodes.current.delete(key(a));
              }}
              onOpen={() => setOpen(key(a))}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

function Card({
  a,
  onOpen,
  bot,
  canvas,
  register,
}: {
  a: ProjectArtifact;
  onOpen: () => void;
  bot?: boolean;
  canvas?: boolean;
  register: (node: HTMLButtonElement | null) => void;
}) {
  const [broken, setBroken] = useState(false);
  const picture = a.kind === "image" && !a.gone && !broken;
  const dims = a.width && a.height ? ` · ${a.width}×${a.height}` : "";
  return (
    <li>
      <button
        type="button"
        ref={register}
        onClick={onOpen}
        className="flex w-full flex-col overflow-hidden rounded-md border border-border bg-bg text-left hover:border-border-strong focus-visible:border-text"
      >
        <span className="grid aspect-[16/10] w-full place-items-center overflow-hidden border-b border-border bg-surface text-text-3 [&>svg]:size-6">
          {canvas ? (
            <CanvasThumbnail a={a} />
          ) : picture ? (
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
          {(!canvas || a.gone) && (
            <span className="truncate text-[11.5px] text-text-3">
              {a.gone ? "The file is gone" : `${KIND_NAME[a.kind]}${dims} · ${sizeText(a.size)}`}
            </span>
          )}
          <span className="flex min-w-0 items-center gap-1.5 text-[11.5px] text-text-3">
            {canvas ? (
              <>
                <span className="min-w-0 truncate" title={a.chat}>
                  {a.chat}
                </span>
                <span className="shrink-0">· {timeText(a.updated || a.created)}</span>
              </>
            ) : (
              <span className="truncate">
                {a.chat} · {timeText(a.created)}
              </span>
            )}
            {a.made_by.thread_of && <Tag className="shrink-0">{bot ? "task" : "thread"}</Tag>}
          </span>
        </span>
      </button>
    </li>
  );
}

// Canvas is a document, not an image. Fetch only visible card previews on the
// source session, render a few plain-text lines, and never execute live blocks.
function CanvasThumbnail({ a }: { a: ProjectArtifact }) {
  const root = useRef<HTMLSpanElement>(null);
  const [page, setPage] = useState<CanvasPage | null>(null);
  const session = a.made_by.session;
  useEffect(() => {
    let live = true;
    let started = false;
    setPage(null);
    if (a.gone) return;
    const load = () => {
      if (started || !live) return;
      started = true;
      void canvasPage(session, a.id).then(
        (p) => live && setPage(p),
        () => {},
      );
    };
    const observer =
      typeof IntersectionObserver === "undefined"
        ? null
        : new IntersectionObserver((entries) => {
            if (entries.some((e) => e.isIntersecting)) {
              observer?.disconnect();
              load();
            }
          });
    if (observer && root.current) observer.observe(root.current);
    else load();
    return () => {
      live = false;
      observer?.disconnect();
    };
  }, [session, a.id, a.hash, a.gone]);
  return (
    <span ref={root} aria-hidden className="grid size-full place-items-center p-2">
      {page ? (
        <span className="flex h-full w-[76%] min-w-0 flex-col gap-1 overflow-hidden rounded-[3px] border border-border bg-bg px-2 py-2 text-left">
          <span className="truncate border-b border-border pb-1 text-[9px] font-semibold text-text-2">
            {page.title}
          </span>
          {canvasPreviewLines(page).map((line, i) => (
            <span className="truncate text-[8.5px] leading-[1.4] text-text-3" key={i}>
              {line}
            </span>
          ))}
        </span>
      ) : (
        kindIcon("canvas")
      )}
    </span>
  );
}
