// The Studio workbench's Exports panel (docs/workbenches.md#exports): the files in the project's exports folder, the
// newest first, with the edit each came from. A movie being written shows how far along it is; a picked file plays
// above the list. Export writes the shown edit as a new MP4, named and sized by the person.
import { ContextMenu } from "radix-ui";
import { Download, FolderOpen, Upload } from "lucide-react";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { cn } from "@/lib/cn";
import { bytes } from "@/lib/format";
import { clock } from "@/lib/timeline";
import { projectMediaUrl } from "@/lib/transport";
import { useApp } from "@/store/app";
import {
  download,
  exportEdit,
  loadEdits,
  loadExports,
  useProjectHost,
  useStudio,
  type ExportRow,
} from "@/store/studio";
import { openMediaTab } from "@/store/workbench";
import { Item } from "./EditView";
import { FilePlayer, useVideoCheck } from "./play";
import { Thumb } from "./MediaView";

// How often the list is read again while it shows, so a running export's progress moves.
const EVERY = 2000;

export function ExportsView() {
  const projectId = useApp((s) => s.projectId);
  const exports = useStudio((s) => s.exports);
  const [picked, setPicked] = useState<string | null>(null);
  const host = useProjectHost();

  useEffect(() => {
    void loadExports();
    const t = window.setInterval(() => void loadExports(), EVERY);
    return () => window.clearInterval(t);
  }, [projectId]);

  if (!projectId) return <Empty className="p-4">Exports shows what a Studio project's edits were exported to.</Empty>;
  if (!exports) return <Empty className="p-4">Loading…</Empty>;
  if (!exports.length)
    return (
      <div className="flex h-full min-h-0 flex-col">
        <ExportBar />
        <Empty className="p-4">No exports yet.</Empty>
      </div>
    );
  const done = exports.filter((e) => e.running == null);
  const shown = done.find((e) => e.path === picked) || done[0] || null;
  return (
    <div className="flex h-full min-h-0 flex-col overflow-y-auto">
      <ExportBar />
      {shown && <Player row={shown} />}
      <div className="flex flex-col" role="listbox" aria-label="Exports">
        {exports.map((e) => (
          <ContextMenu.Root key={e.path}>
            <ContextMenu.Trigger asChild>
              <div
                role="option"
                aria-selected={shown?.path === e.path}
                tabIndex={0}
                onClick={() => e.running == null && setPicked(e.path)}
                className={cn(
                  "flex cursor-default items-center gap-3 border-b border-border px-3 py-2 outline-none",
                  shown?.path === e.path ? "bg-surface-2" : "hover:bg-surface-1",
                )}
              >
                <Thumb path={e.path} kind={e.running == null ? e.kind : "other"} />
                <div className="min-w-0 flex-1">
                  <div className="truncate text-[13px] font-medium">{e.name}</div>
                  <div className="truncate text-[12px] text-text-3">{details(e)}</div>
                  {e.running != null && (
                    <div
                      className="mt-1 h-1 overflow-hidden rounded-full bg-surface-2"
                      role="progressbar"
                      aria-valuenow={Math.round(e.running * 100)}
                      aria-valuemin={0}
                      aria-valuemax={100}
                    >
                      <div className="h-full bg-text" style={{ width: `${e.running * 100}%` }} />
                    </div>
                  )}
                </div>
                {e.running != null && (
                  <span className="shrink-0 text-[12px] text-text-3 tabular-nums">{Math.floor(e.running * 100)}%</span>
                )}
              </div>
            </ContextMenu.Trigger>
            <ContextMenu.Portal>
              <ContextMenu.Content
                collisionPadding={8}
                className="float z-40 flex min-w-[160px] flex-col rounded-md border border-border-strong bg-bg p-[5px] shadow-pop"
              >
                {host ? (
                  <Item disabled={e.running != null} onSelect={() => void download(e.path, e.name)}>
                    <Download /> Download
                  </Item>
                ) : (
                  <Item disabled={e.running != null} onSelect={() => void openMediaTab("abs", e.path)}>
                    <FolderOpen /> Open in a tab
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

const SIZES = [
  { value: "", label: "Canvas size" },
  { value: "720", label: "720p" },
  { value: "1080", label: "1080p" },
  { value: "2160", label: "4K" },
];

// Export: the shown edit's name and a size, then Export starts writing exports/NAME.mp4.
function ExportBar() {
  const edit = useStudio((s) => s.edit);
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const [size, setSize] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (!useStudio.getState().edits) void loadEdits();
  }, []);
  const start = async () => {
    if (!name.trim() || busy) return;
    setBusy(true);
    const ok = await exportEdit(name.trim(), size ? Number(size) : undefined);
    setBusy(false);
    if (ok) setOpen(false);
  };
  return (
    <div className="flex shrink-0 items-center gap-1.5 border-b border-border px-3 py-1.5">
      {open ? (
        <>
          <input
            autoFocus
            value={name}
            onChange={(e) => setName(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") void start();
              if (e.key === "Escape") setOpen(false);
            }}
            placeholder="Name"
            aria-label="Export name"
            className="h-[26px] min-w-0 flex-1 rounded-sm border border-border bg-bg px-2 text-[12.5px] outline-none focus:border-border-strong"
          />
          <Select size="sm" label="Size" value={size} onChange={setSize} options={SIZES} />
          <Button size="sm" variant="primary" disabled={!name.trim() || busy} onClick={() => void start()}>
            Export
          </Button>
          <Button size="sm" variant="ghost" onClick={() => setOpen(false)}>
            Cancel
          </Button>
        </>
      ) : (
        <>
          <span className="min-w-0 flex-1 truncate text-[12px] text-text-3">{edit ? edit.name : ""}</span>
          <Button
            size="sm"
            variant="outline"
            disabled={!edit}
            onClick={() => {
              setName(edit?.name || "");
              setOpen(true);
            }}
          >
            <Upload /> Export
          </Button>
        </>
      )}
    </div>
  );
}

// "Recap · 0:58 · 1920×1080 · −14 LUFS · 12 MB"
function details(e: ExportRow) {
  const parts: string[] = [];
  if (e.edit) parts.push(e.edit);
  if (e.running != null) {
    parts.push("Exporting");
    return parts.join(" · ");
  }
  if (e.duration) parts.push(clock(e.duration));
  if (e.width && e.height) parts.push(`${e.width}×${e.height}`);
  if (e.lufs != null) parts.push(`${Math.round(e.lufs)} LUFS`.replace("-", "−"));
  parts.push(bytes(e.size));
  return parts.join(" · ");
}

function Player({ row }: { row: ExportRow }) {
  const project = useApp((s) => s.projectId) || "";
  const src = projectMediaUrl(project, row.path, String(row.modified ?? ""));
  // A movie the web view can't play is played in Studio's engine.
  const [engine, setEngine] = useState(false);
  useEffect(() => setEngine(false), [src]);
  const check = useVideoCheck(src, row.kind === "video" && !engine, () => setEngine(true));
  if (engine && row.kind === "video")
    return (
      <FilePlayer
        file={row.path}
        failed="This file can't be shown here."
        className="flex h-[45vh] shrink-0 flex-col border-b border-border"
      />
    );
  return (
    <div className="flex shrink-0 justify-center border-b border-border bg-black">
      {row.kind === "picture" ? (
        <img src={src} alt={row.name} className="max-h-[45vh] max-w-full object-contain" />
      ) : row.kind === "sound" ? (
        <audio key={src} src={src} controls className="m-3 w-full" />
      ) : row.kind === "video" ? (
        <video key={src} src={src} controls preload="metadata" {...check} className="max-h-[45vh] max-w-full" />
      ) : (
        <Empty className="p-4">This file can't be shown here.</Empty>
      )}
    </div>
  );
}
