import { workspaceKey } from "@/lib/workspace";
// The Studio workbench's Media panel (docs/workbenches.md#media): the footage, sound and pictures in the project, as a
// media bin. The project's folders are on the left, the files of the picked folder as thumbnails in the middle, and
// the clicked file plays on the right with its details. Search and sort work on the shown folder. Add puts a file at
// the end of its lane in the shown edit; dragging one onto the Edit tab's timeline puts it where it is dropped. In a
// narrow panel the folders become a dropdown and the clicked file plays above the thumbnails.
import { ContextMenu } from "radix-ui";
import { Check, Folder, FolderOpen, Image as ImageIcon, LayoutGrid, Music, Plus, Search, X } from "lucide-react";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { cn } from "@/lib/cn";
import { bytes } from "@/lib/format";
import { ALL, inPlace, order, SORTS, type SortBy, tree, UNUSED, USED } from "@/lib/mediabin";
import { clock } from "@/lib/timeline";
import { projectMediaUrl, spaceMediaUrl } from "@/lib/transport";
import { useApp } from "@/store/app";
import { addToEdit, loadEdits, loadMedia, startCarry, useProjectHost, useStudio, type MediaRow } from "@/store/studio";
import { openMediaTab } from "@/store/workbench";
import { Item } from "./EditView";
import { MediaPlayer } from "./play";

// Below this width the folders and the player don't sit beside the thumbnails.
const WIDE = 820;

export function MediaView() {
  const projectId = useApp(workspaceKey);
  const media = useStudio((s) => s.media);
  const edit = useStudio((s) => s.edit);
  const folder = useStudio((s) => s.folder);
  const [picked, setPicked] = useState<string | null>(null);
  const [place, setPlace] = useState(ALL);
  const [query, setQuery] = useState("");
  const [sort, setSort] = useState<SortBy>("name");
  const host = useProjectHost();
  const [box, setBox] = useState<HTMLDivElement | null>(null);
  const [width, setWidth] = useState(0);

  useEffect(() => {
    if (!useStudio.getState().edits) void loadEdits();
  }, [projectId]);
  useEffect(() => {
    void loadMedia();
  }, [projectId, folder]);
  useEffect(() => {
    if (!box) return;
    const seen = new ResizeObserver(() => setWidth(box.clientWidth));
    seen.observe(box);
    return () => seen.disconnect();
  }, [box]);

  const folders = useMemo(() => tree(media || []), [media]);
  const shown = useMemo(() => {
    const words = query.trim().toLowerCase();
    return (media || [])
      .filter((m) => inPlace(m, place) && (!words || m.name.toLowerCase().includes(words)))
      .sort(order(sort));
  }, [media, place, query, sort]);

  if (!projectId)
    return <Empty className="p-4">Media shows the footage, sound and pictures of a Studio project.</Empty>;
  if (!media) return <Empty className="p-4">Loading…</Empty>;
  if (!media.length) return <Empty className="p-4">No footage, sound or pictures in this project yet.</Empty>;
  const row = media.find((m) => m.path === picked) || null;
  const wide = width >= WIDE;
  const places = [
    { value: ALL, label: "All media" },
    ...folders.map((f) => ({ value: f.path, label: f.path })),
    ...(edit
      ? [
          { value: USED, label: `Used in ${edit.name}` },
          { value: UNUSED, label: "Not used" },
        ]
      : []),
  ];

  return (
    <div ref={setBox} className="flex h-full min-h-0">
      {wide && (
        <div className="flex w-[190px] shrink-0 flex-col gap-px overflow-y-auto border-r border-border px-1.5 py-2">
          <Place
            icon={<LayoutGrid />}
            label="All media"
            count={media.length}
            on={place === ALL}
            pick={() => setPlace(ALL)}
          />
          {folders.map((f) => (
            <Place
              key={f.path}
              icon={<Folder />}
              label={f.name}
              depth={f.depth}
              count={f.count}
              on={place === f.path}
              pick={() => setPlace(f.path)}
            />
          ))}
          {edit && (
            <>
              <div className="px-2 pb-1 pt-2.5 text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">
                Show
              </div>
              <Place
                icon={<Check />}
                label={`Used in ${edit.name}`}
                count={media.filter((m) => m.used).length}
                on={place === USED}
                pick={() => setPlace(USED)}
              />
              <Place
                icon={<X />}
                label="Not used"
                count={media.filter((m) => !m.used).length}
                on={place === UNUSED}
                pick={() => setPlace(UNUSED)}
              />
            </>
          )}
        </div>
      )}
      <div className="flex min-w-0 flex-1 flex-col">
        <div className="flex shrink-0 items-center gap-1.5 border-b border-border px-2.5 py-1.5">
          {wide ? (
            <span className="min-w-0 flex-1 truncate text-[12.5px] font-medium">
              {places.find((p) => p.value === place)?.label}
            </span>
          ) : (
            <Select
              size="sm"
              label="Folder"
              value={place}
              onChange={setPlace}
              options={places}
              className="min-w-0 max-w-[45%]"
            />
          )}
          {!wide && <span className="flex-1" />}
          <label className="flex h-[26px] w-[200px] min-w-0 items-center gap-1.5 rounded-sm border border-border-strong bg-bg px-2 text-text-3 focus-within:border-text [&_svg]:size-3.5 [&_svg]:shrink-0">
            <Search />
            <input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => e.key === "Escape" && setQuery("")}
              placeholder="Search"
              aria-label="Search media"
              className="min-w-0 flex-1 bg-transparent text-[12.5px] text-text outline-none placeholder:text-text-3"
            />
          </label>
          <Select size="sm" label="Sort by" value={sort} onChange={setSort} options={SORTS} />
        </div>
        {!wide && row && <Preview row={row} edit={!!edit} host={host} above />}
        <div className="min-h-0 flex-1 overflow-y-auto">
          {shown.length ? (
            <div
              role="listbox"
              aria-label="Media"
              className="grid grid-cols-[repeat(auto-fill,minmax(140px,1fr))] gap-x-2.5 gap-y-3 p-2.5"
            >
              {shown.map((m) => (
                <Tile
                  key={m.path}
                  m={m}
                  on={picked === m.path}
                  pick={() => setPicked(m.path)}
                  edit={!!edit}
                  host={host}
                />
              ))}
            </div>
          ) : (
            <Empty className="p-4">No files match.</Empty>
          )}
        </div>
      </div>
      {wide && (
        <div className="flex w-[340px] shrink-0 flex-col overflow-y-auto border-l border-border">
          {row ? (
            <Preview row={row} edit={!!edit} host={host} />
          ) : (
            <Empty className="p-4">Click a file to see it here.</Empty>
          )}
        </div>
      )}
    </div>
  );
}

// One place in the folder list: All media, a folder, or the used and unused files.
function Place({
  icon,
  label,
  count,
  on,
  pick,
  depth = 0,
}: {
  icon: ReactNode;
  label: string;
  count: number;
  on: boolean;
  pick: () => void;
  depth?: number;
}) {
  return (
    <button
      type="button"
      onClick={pick}
      aria-pressed={on}
      style={{ paddingLeft: 8 + depth * 14 }}
      className={cn(
        "flex items-center gap-2 rounded-sm py-1 pr-2 text-left text-[12.5px] [&_svg]:size-3.5 [&_svg]:shrink-0",
        on ? "bg-surface-2 font-medium text-text" : "text-text-2 hover:bg-surface",
      )}
    >
      {icon}
      <span className="min-w-0 flex-1 truncate">{label}</span>
      <span className="text-[11.5px] font-normal text-text-3 tabular-nums">{count}</span>
    </button>
  );
}

// A file in the bin: its thumbnail with its length and whether the shown edit uses it, its name and a short line.
function Tile({
  m,
  on,
  pick,
  edit,
  host,
}: {
  m: MediaRow;
  on: boolean;
  pick: () => void;
  edit: boolean;
  host: string;
}) {
  return (
    <ContextMenu.Root>
      <ContextMenu.Trigger asChild>
        <div
          role="option"
          aria-selected={on}
          tabIndex={0}
          onClick={pick}
          onFocus={pick}
          onPointerDown={(e) => startCarry(e, m.path, m.name)}
          onContextMenu={pick}
          onDoubleClick={() => void addToEdit(m.path)}
          onKeyDown={(e) => e.key === "Enter" && void addToEdit(m.path)}
          className={cn(
            "min-w-0 cursor-default rounded-md border p-1 outline-none",
            on ? "border-border-strong bg-surface-2" : "border-transparent hover:bg-surface",
          )}
        >
          <div className="relative">
            <Thumb path={m.path} kind={m.kind} className="aspect-video h-auto w-full rounded-[4px] [&_svg]:size-6" />
            {m.duration != null && m.kind !== "picture" && (
              <Badge className="bottom-1 right-1 font-code">{clock(m.duration)}</Badge>
            )}
            {m.used && edit && <Badge className="right-1 top-1">Used</Badge>}
          </div>
          <div className="mt-1 truncate text-[12.5px] font-medium">{m.name}</div>
          <div className="truncate text-[11.5px] text-text-3">{brief(m)}</div>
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
  );
}

function Badge({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <span className={cn("absolute rounded-[3px] bg-black/65 px-1 text-[10.5px] leading-4 text-white", className)}>
      {children}
    </span>
  );
}

// The clicked file, played, with its details and Add.
function Preview({ row, edit, host, above }: { row: MediaRow; edit: boolean; host: string; above?: boolean }) {
  const facts: [string, string][] = [];
  if (row.duration) facts.push(["Length", clock(row.duration)]);
  if (row.width && row.height) facts.push(["Size", `${row.width}×${row.height}`]);
  if (row.fps) facts.push(["Frame rate", `${fps(row.fps)} fps`]);
  const codecs = [row.video_codec, row.audio_codec].filter(Boolean).join(", ");
  if (codecs) facts.push(["Codecs", codecs]);
  facts.push(["File size", bytes(row.size)]);
  facts.push(["Folder", row.folder ? `${row.folder}/` : "Project folder"]);
  return (
    <div className={cn("flex shrink-0 flex-col", above && "border-b border-border")}>
      <MediaPlayer
        path={row.path}
        name={row.name}
        kind={row.kind}
        modified={row.modified}
        className="max-h-[40vh]"
        engine="flex h-[240px] shrink-0 flex-col border-b border-border"
      />
      <div className="flex flex-col gap-2.5 px-3.5 py-3">
        <div className="truncate text-[14px] font-semibold">{row.name}</div>
        <dl className="m-0 grid grid-cols-[84px_1fr] gap-y-1 text-[12.5px]">
          {facts.map(([k, v]) => (
            <div key={k} className="contents">
              <dt className="text-text-3">{k}</dt>
              <dd className="m-0 min-w-0 truncate">{v}</dd>
            </div>
          ))}
        </dl>
        <div className="flex gap-1.5">
          <Button size="sm" disabled={!edit} onClick={() => void addToEdit(row.path)}>
            <Plus /> Add to edit
          </Button>
          {!host && (
            <Button size="sm" variant="ghost" onClick={() => void openMediaTab("abs", row.path)}>
              <FolderOpen /> Open
            </Button>
          )}
        </div>
      </div>
    </div>
  );
}

// "1920×1080 · 212 MB", or "PCM · 12 MB" for sound.
function brief(m: MediaRow) {
  const parts: string[] = [];
  if (m.width && m.height) parts.push(`${m.width}×${m.height}`);
  if (m.kind === "sound" && m.audio_codec) parts.push(m.audio_codec);
  parts.push(bytes(m.size));
  return parts.join(" · ");
}

// 29.97, 23.976, 25: at most three places, no trailing zeros.
const fps = (r: number) => String(Math.round(r * 1000) / 1000);

// A small picture of the file: the picture itself, a movie's frame half a second in, or a note for sound.
export function Thumb({ path, kind, className }: { path: string; kind: string; className?: string }) {
  const project = useApp((s) => s.projectId);
  const space = useApp((s) => s.spaceId);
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
  const src = space ? spaceMediaUrl(space, path) : project ? projectMediaUrl(project, path) : "";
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
