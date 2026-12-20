// The Studio workbench's Media panel (docs/workbenches.md#media): the footage, sound and pictures in the project,
// with which the shown edit has. Add puts a file at the end of its lane in that edit; dragging one onto the Edit tab's
// timeline puts it where it is dropped.
import { ContextMenu } from "radix-ui";
import { FolderOpen, Image as ImageIcon, Music, Plus } from "lucide-react";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { bytes } from "@/lib/format";
import { clock } from "@/lib/timeline";
import { projectMediaUrl } from "@/lib/transport";
import { useApp } from "@/store/app";
import { addToEdit, loadEdits, loadMedia, startCarry, useProjectHost, useStudio, type MediaRow } from "@/store/studio";
import { openMediaTab } from "@/store/workbench";
import { Item } from "./EditView";

export function MediaView() {
  const projectId = useApp((s) => s.projectId);
  const media = useStudio((s) => s.media);
  const edit = useStudio((s) => s.edit);
  const folder = useStudio((s) => s.folder);
  const [picked, setPicked] = useState<string | null>(null);
  const host = useProjectHost();

  useEffect(() => {
    if (!useStudio.getState().edits) void loadEdits();
  }, [projectId]);
  useEffect(() => {
    void loadMedia();
  }, [projectId, folder]);

  if (!projectId)
    return <Empty className="p-4">Media shows the footage, sound and pictures of a Studio project.</Empty>;
  if (!media) return <Empty className="p-4">Loading…</Empty>;
  if (!media.length) return <Empty className="p-4">No footage, sound or pictures in this project yet.</Empty>;
  const row = media.find((m) => m.path === picked) || null;
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 items-center gap-2 border-b border-border px-3 py-1.5">
        <span className="min-w-0 truncate text-[12px] text-text-3">
          {edit ? `In ${edit.name}: ${media.filter((m) => m.used).length} of ${media.length}` : `${media.length} files`}
        </span>
        <span className="flex-1" />
        <Button size="sm" variant="outline" disabled={!row || !edit} onClick={() => row && void addToEdit(row.path)}>
          <Plus /> Add
        </Button>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto" role="listbox" aria-label="Media">
        {media.map((m) => (
          <ContextMenu.Root key={m.path}>
            <ContextMenu.Trigger asChild>
              <div
                role="option"
                aria-selected={picked === m.path}
                tabIndex={0}
                onClick={() => setPicked(m.path)}
                onPointerDown={(e) => startCarry(e, m.path, m.name)}
                onContextMenu={() => setPicked(m.path)}
                onDoubleClick={() => void addToEdit(m.path)}
                onKeyDown={(e) => e.key === "Enter" && void addToEdit(m.path)}
                className={cn(
                  "flex cursor-default items-center gap-3 border-b border-border px-3 py-2 outline-none",
                  picked === m.path ? "bg-surface-2" : "hover:bg-surface-1",
                )}
              >
                <Thumb path={m.path} kind={m.kind} />
                <div className="min-w-0 flex-1">
                  <div className="truncate text-[13px] font-medium">{m.name}</div>
                  <div className="truncate text-[12px] text-text-3">{details(m)}</div>
                </div>
                {m.used && <span className="shrink-0 text-[11.5px] text-text-3">Used</span>}
              </div>
            </ContextMenu.Trigger>
            <ContextMenu.Portal>
              <ContextMenu.Content
                collisionPadding={8}
                className="float z-40 flex min-w-[180px] flex-col rounded-md border border-border-strong bg-bg p-[5px] shadow-pop"
              >
                <Item disabled={!edit} onSelect={() => void addToEdit(m.path)}>
                  <Plus /> Add to the edit
                </Item>
                {!host && (
                  <Item onSelect={() => void openMediaTab("abs", m.path)}>
                    <FolderOpen /> Open
                  </Item>
                )}
              </ContextMenu.Content>
            </ContextMenu.Portal>
          </ContextMenu.Root>
        ))}
      </div>
    </div>
  );
}

// "0:24 · 1920×1080 · 29.97 fps · H.264, AAC · 9 MB · footage/": how long it runs, its size in pixels, its frame
// rate, its picture's and sound's codecs, the file's size and its folder.
function details(m: MediaRow) {
  const parts: string[] = [];
  if (m.duration) parts.push(clock(m.duration));
  if (m.width && m.height) parts.push(`${m.width}×${m.height}`);
  if (m.fps) parts.push(`${fps(m.fps)} fps`);
  const codecs = [m.video_codec, m.audio_codec].filter(Boolean);
  if (codecs.length) parts.push(codecs.join(", "));
  parts.push(bytes(m.size));
  if (m.folder) parts.push(`${m.folder}/`);
  return parts.join(" · ");
}

// 29.97, 23.976, 25: at most three places, no trailing zeros.
const fps = (r: number) => String(Math.round(r * 1000) / 1000);

// A small picture of the file: the picture itself, a movie's frame half a second in, or a note for sound.
export function Thumb({ path, kind, className }: { path: string; kind: string; className?: string }) {
  const project = useApp((s) => s.projectId) || "";
  const [broken, setBroken] = useState(false);
  const box = cn(
    "flex h-9 w-16 shrink-0 items-center justify-center overflow-hidden rounded-[3px] bg-surface-2 text-text-3 [&_svg]:size-4",
    className,
  );
  if (kind === "sound")
    return (
      <span className={box}>
        <Music />
      </span>
    );
  if (broken || (kind !== "picture" && kind !== "video"))
    return (
      <span className={box}>
        <ImageIcon />
      </span>
    );
  const src = projectMediaUrl(project, path);
  return (
    <span className={cn(box, "bg-black")}>
      {kind === "picture" ? (
        <img src={src} alt="" loading="lazy" onError={() => setBroken(true)} className="size-full object-cover" />
      ) : (
        <video
          src={`${src}#t=0.5`}
          muted
          preload="metadata"
          onError={() => setBroken(true)}
          className="size-full object-cover"
        />
      )}
    </span>
  );
}
