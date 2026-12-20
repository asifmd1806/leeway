// What a bot's task made, as small pictures: in the task's head in the side panel (TaskHead) and under its row in the
// bot's task list (BotTasks). An image shows itself, a video its first frame, a page is drawn small with nothing in it
// running, and a PDF shows its first page; a canvas, a recording or any other file shows its kind's icon and, in the
// larger size, its title. A click opens the artifact in a dialog beside the task's conversation (TaskArtifactDialog).

import { Play } from "lucide-react";
import { type ReactNode, useEffect, useMemo, useState } from "react";
import { create } from "zustand";
import { kindIcon } from "@/components/side/Artifacts";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { openPdf } from "@/lib/pdf";
import { mediaUrl } from "@/lib/transport";
import type { Artifact } from "@/lib/types";
import { refreshOthers, useArt } from "@/store/artifacts";

// The task artifact open in the dialog, if any.
export const useTaskArtifact = create<{ art: Artifact | null }>(() => ({ art: null }));
export const openTaskArtifact = (art: Artifact | null) => useTaskArtifact.setState({ art });

type Size = "sm" | "md";

// Each task's artifacts, newest first, keyed by the task's session. A task is a thread of the bot's chat: its artifacts
// are among the project's other chats' (`others`), or the open chat's own when the task is the chat open in the main
// view.
export function useTaskArtifacts(): Map<string, Artifact[]> {
  const list = useArt((s) => s.list);
  const others = useArt((s) => s.others);
  return useMemo(() => {
    const by = new Map<string, Artifact[]>();
    const seen = new Set<string>();
    for (const a of [...list, ...others].sort((x, y) => y.created - x.created)) {
      const key = `${a.made_by.session}:${a.id}`;
      if (!a.made_by.thread_of || seen.has(key)) continue;
      seen.add(key);
      const at = by.get(a.made_by.session);
      if (at) at.push(a);
      else by.set(a.made_by.session, [a]);
    }
    return by;
  }, [list, others]);
}

// Reads the project's artifacts again each time `stamp` changes (a task moved), so what a running task makes shows.
export function useFreshArtifacts(stamp: number) {
  useEffect(() => {
    if (stamp) void refreshOthers();
  }, [stamp]);
}

// Pictures of artifacts, in a line (small) or wrapping (larger). `max` cuts them short with a count of the rest.
export function ArtifactThumbs({ arts, size, max }: { arts: Artifact[]; size: Size; max?: number }) {
  const missing = useArt((s) => s.missing);
  if (!arts.length) return null;
  const shown = max ? arts.slice(0, max) : arts;
  const more = arts.length - shown.length;
  return (
    <div className={cn("flex items-center", size === "sm" ? "gap-1" : "flex-wrap gap-1.5")}>
      {shown.map((a) => (
        <Thumb
          key={`${a.made_by.session}:${a.id}`}
          a={a}
          size={size}
          gone={"gone" in a ? !!a.gone : missing.includes(a.id)}
        />
      ))}
      {more > 0 &&
        (size === "sm" ? (
          <span className="pl-0.5 text-[11.5px] text-text-3">+{more}</span>
        ) : (
          <span
            className={cn(
              "grid place-items-center rounded-[4px] border border-border text-[12px] text-text-3",
              BOX.md.cls,
            )}
          >
            +{more}
          </span>
        ))}
    </div>
  );
}

const BOX: Record<Size, { w: number; h: number; cls: string }> = {
  sm: { w: 36, h: 24, cls: "h-[24px] w-[36px] [&>svg]:size-3.5" },
  md: { w: 84, h: 56, cls: "h-[56px] w-[84px] [&>svg]:size-[18px]" },
};

function Thumb({ a, size, gone }: { a: Artifact; size: Size; gone: boolean }) {
  const [broken, setBroken] = useState(false);
  const box = BOX[size];
  const src = mediaUrl(a.made_by.session, a.id);
  const live = !gone && !broken;
  const fail = () => setBroken(true);
  let body: ReactNode;
  if (live && a.kind === "image")
    body = <img src={src} alt="" loading="lazy" onError={fail} className="size-full object-cover" />;
  else if (live && a.kind === "video")
    body = (
      <>
        <video
          src={`${src}#t=0.1`}
          preload="metadata"
          muted
          playsInline
          tabIndex={-1}
          onError={fail}
          className="pointer-events-none size-full object-cover"
        />
        {size === "md" && (
          <span className="absolute bottom-1 left-1 grid size-4 place-items-center rounded-full bg-black/55 text-white [&>svg]:size-2.5">
            <Play fill="currentColor" />
          </span>
        )}
      </>
    );
  else if (live && a.kind === "html") body = <PageThumb src={src} title={a.title} w={box.w} h={box.h} />;
  else if (live && a.kind === "pdf") body = <PdfThumb a={a} onFail={fail} />;
  else
    body =
      size === "md" ? (
        <span className="flex w-full flex-col items-center gap-1 px-1.5 [&>svg]:size-4">
          {kindIcon(a.kind)}
          <span className="line-clamp-2 w-full text-center text-[10.5px] leading-[1.2] text-text-2 [overflow-wrap:anywhere]">
            {a.title}
          </span>
        </span>
      ) : (
        kindIcon(a.kind)
      );
  return (
    <Tip label={a.title}>
      <button
        type="button"
        aria-label={`Open ${a.title}`}
        onClick={(e) => {
          e.stopPropagation();
          openTaskArtifact(a);
        }}
        className={cn(
          "relative grid shrink-0 place-items-center overflow-hidden rounded-[4px] border border-border bg-surface text-text-3 hover:border-border-strong focus-visible:border-text focus-visible:outline-none",
          box.cls,
          gone && "opacity-50",
        )}
      >
        {body}
      </button>
    </Tip>
  );
}

// The width a page is laid out at before it's drawn small.
const PAGE_WIDTH = 1024;

// A page the agent made, laid out at a desktop width and scaled down to the box. No scripts, no forms, nothing from the
// network (the viewer's own frame is the same), and it takes no clicks: they go to the button around it.
function PageThumb({ src, title, w, h }: { src: string; title: string; w: number; h: number }) {
  const scale = w / PAGE_WIDTH;
  return (
    <span className="absolute inset-0 overflow-hidden bg-white">
      <iframe
        src={src}
        title={title}
        sandbox=""
        referrerPolicy="no-referrer"
        loading="lazy"
        tabIndex={-1}
        aria-hidden
        style={{
          width: PAGE_WIDTH,
          height: Math.ceil(h / scale),
          transform: `scale(${scale})`,
          transformOrigin: "0 0",
        }}
        className="pointer-events-none block border-0"
      />
    </span>
  );
}

// A PDF's first page as a picture, drawn once per file and kept for the rest of the app's run.
const pdfPictures = new Map<string, Promise<string>>();

function firstPage(session: string, id: string): Promise<string> {
  const key = `${session}:${id}`;
  let got = pdfPictures.get(key);
  if (!got) {
    got = (async () => {
      const doc = await openPdf({ kind: "artifact", session, id });
      try {
        const page = await doc.getPage(1);
        const v = page.getViewport({ scale: 1 });
        const view = page.getViewport({ scale: 240 / v.width });
        const canvas = document.createElement("canvas");
        canvas.width = Math.ceil(view.width);
        canvas.height = Math.ceil(view.height);
        await page.render({ canvas, viewport: view }).promise;
        return canvas.toDataURL("image/png");
      } finally {
        void doc.loadingTask.destroy();
      }
    })();
    got.catch(() => pdfPictures.delete(key));
    pdfPictures.set(key, got);
  }
  return got;
}

function PdfThumb({ a, onFail }: { a: Artifact; onFail: () => void }) {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    firstPage(a.made_by.session, a.id).then(
      (u) => live && setUrl(u),
      () => live && onFail(),
    );
    return () => {
      live = false;
    };
  }, [a.made_by.session, a.id, a.hash]);
  return url ? <img src={url} alt="" className="size-full bg-white object-cover object-top" /> : kindIcon(a.kind);
}
