// The Files view (view "files", shared by workbenches; its backend is the leeway-workbench-shared crate): the
// session's folders as a tree, with Go to file. A click on a file previews it beside the tree (FileView below); with
// nothing previewed the tree fills the view. Right-click a file or folder for its menu: Open in a new tab (a tab of
// its own in the panel's bar), Copy and Paste, Copy path. Drag the panel's left edge, or press Widen, for more room.

import { PdfView } from "@/components/pdf/PdfView";
import { PaperBar, PaperBody, saveAndBuild } from "@/components/research/PaperEditor";
import { isTex, useResearch } from "@/store/paper";
import {
  AudioLines,
  ChevronDown,
  ChevronRight,
  Clapperboard,
  ClipboardPaste,
  Copy,
  Eye,
  EyeOff,
  File,
  FileAudio,
  FileImage,
  FileText,
  FileVideoCamera,
  Folder,
  FolderOpen,
  Link2,
  Maximize2,
  PanelTopOpen,
  Minimize2,
  RotateCw,
  Search,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { ContextMenu } from "radix-ui";
import { useEffect, useState, type KeyboardEvent, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { OpenFolderButton, Tag } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { bytes, copyText } from "@/lib/format";
import { Markdown, MarkdownFiles, type MdFiles } from "@/lib/markdown";
import { isSubtitles, parseSubtitles } from "@/lib/subtitles";
import { clock as timeClock } from "@/lib/timeline";
import { mediaKind, type MediaKind } from "@/lib/media";
import { keyLabel, shortcutLabel } from "@/lib/shortcuts";
import { CAN_OPEN_FOLDERS, fileMediaUrl, invoke, IS_MAC } from "@/lib/transport";
import {
  closePeek,
  copyEntry,
  edit,
  fullPath,
  isDirty,
  keyOf,
  loadRoots,
  pasteInto,
  peekFile,
  refreshTree,
  reload,
  save,
  setQuery,
  toggleDir,
  togglePreview,
  useFiles,
  type Doc,
  type RootInfo,
} from "@/store/files";
import { maxWidth, setPanelWidth, usePanelWidth } from "@/store/panelWidth";
import { editKind, openEditView, openFileTab, openMediaTab, useWb } from "@/store/workbench";
import { useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { CodeEditor } from "./CodeEditor";
import { FilePlayer, useVideoCheck } from "@/components/studio/play";

const PANEL = "Side panel"; // the panel's label, which its width is kept under

const Note = ({ children, className }: { children: ReactNode; className?: string }) => (
  <p className={cn("m-0 px-3 py-2 text-[12.5px] text-text-3", className)}>{children}</p>
);

export function FilesView() {
  const roots = useFiles((s) => s.roots);
  const peek = useFiles((s) => (s.peek ? s.docs.find((d) => d.key === s.peek) : undefined));
  useEffect(() => {
    if (roots == null) void loadRoots();
  }, [roots]);
  return (
    <div className="flex h-full min-h-0">
      <div
        className={cn(
          "flex min-h-0 min-w-0 flex-col",
          peek ? "w-[clamp(170px,32%,300px)] shrink-0 border-r border-border" : "flex-1",
        )}
      >
        <TreePane />
      </div>
      {peek && (
        <div className="flex min-h-0 min-w-0 flex-1 flex-col">
          <FileView doc={peek} onClose={closePeek} />
        </div>
      )}
    </div>
  );
}

// A preview beside the tree needs room: a narrow panel widens, as Widen would, when the preview first opens.
function roomForPreview() {
  if (useApp.getState().panelMaximized || useFiles.getState().peek) return;
  const now =
    usePanelWidth.getState().widths[PANEL] ||
    document.querySelector(`aside[aria-label="${PANEL}"]`)?.getBoundingClientRect().width ||
    0;
  if (now < 560) setPanelWidth(PANEL, Math.min(maxWidth(), Math.max(760, Math.round(window.innerWidth * 0.55))));
}

function preview(root: number, path: string) {
  roomForPreview();
  void peekFile(root, path);
}

function WidenButton() {
  const width = usePanelWidth((s) => s.widths[PANEL]);
  const widened = !!width && width >= 600;
  const label = widened ? "Make the panel narrow again" : "Widen the panel";
  return (
    <Tip label={label}>
      <Button
        variant="ghost"
        size="act"
        aria-label={label}
        onClick={() =>
          setPanelWidth(
            PANEL,
            widened ? null : Math.min(maxWidth(), Math.max(760, Math.round(window.innerWidth * 0.55))),
          )
        }
      >
        {widened ? <Minimize2 /> : <Maximize2 />}
      </Button>
    </Tip>
  );
}

// ---- the tree -------------------------------------------------------------------------------------------------------

function TreePane() {
  const roots = useFiles((s) => s.roots);
  const error = useFiles((s) => s.rootsError);
  const query = useFiles((s) => s.query);
  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      <div className="flex min-h-[38px] items-center gap-1 border-b border-border px-2 py-1">
        <label className="flex min-w-0 flex-1 items-center gap-1.5 rounded-sm border border-border bg-bg px-2 py-1 focus-within:border-border-strong">
          <Search className="size-3.5 shrink-0 text-text-3" />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && setQuery("")}
            placeholder="Go to file"
            aria-label="Go to file"
            className="min-w-0 flex-1 bg-transparent text-[12.5px] outline-none placeholder:text-text-3"
          />
          {query && (
            <button
              type="button"
              aria-label="Clear"
              className="text-text-3 hover:text-text"
              onClick={() => setQuery("")}
            >
              <X className="size-3.5" />
            </button>
          )}
        </label>
        <Tip label="Refresh">
          <Button variant="ghost" size="act" aria-label="Refresh the files" onClick={() => void refreshTree()}>
            <RotateCw />
          </Button>
        </Tip>
        <WidenButton />
      </div>
      <div className="min-h-0 flex-1 overflow-auto py-1 text-[12.5px]" role="tree" aria-label="Files">
        {query.trim() ? (
          <Found />
        ) : error ? (
          <Note>{error}</Note>
        ) : roots == null ? (
          <Note>Loading…</Note>
        ) : !roots.length ? (
          <Note>This session has no folders.</Note>
        ) : roots.length === 1 ? (
          <Dir root={roots[0].id} path="" depth={0} />
        ) : (
          roots.map((r) => <RootRow key={r.id} r={r} />)
        )}
      </div>
    </div>
  );
}

function RootRow({ r }: { r: RootInfo }) {
  const open = useFiles((s) => !!s.open[keyOf(r.id, "")]);
  return (
    <div>
      <Row
        depth={0}
        onClick={() => void toggleDir(r.id, "")}
        expanded={open}
        title={r.label}
        entry={{ root: r.id, path: "", dir: true }}
      >
        {open ? (
          <ChevronDown className="size-3.5 shrink-0 text-text-3" />
        ) : (
          <ChevronRight className="size-3.5 shrink-0 text-text-3" />
        )}
        <span className="truncate font-semibold">{r.name}</span>
        {r.role !== "working" && <Tag className="ml-1">source</Tag>}
        {r.host !== "local" && (
          <Tag className="ml-1" title={r.label}>
            {r.host.replace(/^ssh /, "")}
          </Tag>
        )}
      </Row>
      {open && <Dir root={r.id} path="" depth={1} />}
    </div>
  );
}

// What a row stands for, for its menu: a file or folder in one of the session's folders ("" is the folder itself).
interface EntryRef {
  root: number;
  path: string;
  dir: boolean;
}

const dirOf = (path: string) => (path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "");

// Copy and Paste on a row with the keyboard too: Paste puts the copy in a folder's own row, or beside a file.
function rowKeys(e: KeyboardEvent, entry: EntryRef) {
  if (!(IS_MAC ? e.metaKey : e.ctrlKey) || e.shiftKey || e.altKey) return;
  const k = e.key.toLowerCase();
  if (k === "c" && entry.path) {
    e.preventDefault();
    copyEntry(entry.root, entry.path, entry.dir);
  } else if (k === "v") {
    e.preventDefault();
    void pasteInto(entry.root, entry.dir ? entry.path : dirOf(entry.path));
  }
}

function Row({
  depth,
  onClick,
  onChevron,
  children,
  active,
  expanded,
  title,
  entry,
}: {
  depth: number;
  onClick: () => void;
  onChevron?: () => void; // the row's chevron does this instead of `onClick`
  children: ReactNode;
  active?: boolean;
  expanded?: boolean;
  title?: string;
  entry?: EntryRef; // gives the row its menu
}) {
  const row = (
    <button
      type="button"
      role="treeitem"
      aria-expanded={expanded}
      aria-selected={active}
      title={title}
      onClick={(e) => (onChevron && (e.target as Element).closest("[data-chevron]") ? onChevron() : onClick())}
      onKeyDown={entry ? (e) => rowKeys(e, entry) : undefined}
      className={cn(
        "flex w-full min-w-0 items-center gap-1.5 py-[3px] pr-2 text-left hover:bg-surface-2 data-[state=open]:bg-surface-2",
        active && "bg-surface-2 font-medium text-text",
      )}
      style={{ paddingLeft: 8 + depth * 12 }}
    >
      {children}
    </button>
  );
  if (!entry) return row;
  return (
    <ContextMenu.Root>
      <ContextMenu.Trigger asChild>{row}</ContextMenu.Trigger>
      <EntryMenu entry={entry} />
    </ContextMenu.Root>
  );
}

function Item({
  children,
  onSelect,
  disabled,
  keys,
}: {
  children: ReactNode;
  onSelect: () => void;
  disabled?: boolean;
  keys?: string;
}) {
  return (
    <ContextMenu.Item
      disabled={disabled}
      onSelect={onSelect}
      className="flex cursor-pointer select-none items-center gap-2 rounded-sm px-2.5 py-[7px] font-[450] outline-none data-[disabled]:cursor-default data-[disabled]:opacity-40 data-[highlighted]:bg-surface-2 [&_svg]:size-4"
    >
      {children}
      {keys && <span className="ml-auto pl-4 text-[11.5px] text-text-3">{keys}</span>}
    </ContextMenu.Item>
  );
}

// A file's or folder's menu: Open in a new tab (files), Copy and Paste, Copy path and Copy relative path, and, for
// this computer's folders, open it (or the folder it's in) in the file manager.
function EntryMenu({ entry }: { entry: EntryRef }) {
  const clip = useFiles((s) => s.clip);
  const local = useFiles((s) => s.roots?.find((r) => r.id === entry.root)?.host === "local");
  const { root, path, dir } = entry;
  const into = dir ? path : dirOf(path);
  const name = path.split("/").pop() || "";
  const copied = (what: string) => toast(`Copied the ${what}.`, 1800);
  return (
    <ContextMenu.Portal>
      <ContextMenu.Content
        collisionPadding={8}
        className="float z-40 flex min-w-[200px] flex-col rounded-md border border-border-strong bg-bg p-[5px] shadow-pop"
      >
        {!dir && (
          <>
            <Item onSelect={() => void openFileTab(root, path)}>
              <PanelTopOpen /> Open in a new tab
            </Item>
            <ContextMenu.Separator className="mx-0.5 my-1 h-px bg-border" />
          </>
        )}
        {path && (
          <Item keys={keyLabel("Mod+C", IS_MAC)} onSelect={() => copyEntry(root, path, dir)}>
            <Copy /> Copy
          </Item>
        )}
        <Item keys={keyLabel("Mod+V", IS_MAC)} disabled={!clip} onSelect={() => void pasteInto(root, into)}>
          <ClipboardPaste /> Paste
        </Item>
        <ContextMenu.Separator className="mx-0.5 my-1 h-px bg-border" />
        <Item onSelect={() => void copyText(fullPath(root, path)).then(() => copied("path"))}>Copy path</Item>
        {path && (
          <Item onSelect={() => void copyText(path).then(() => copied("relative path"))}>Copy relative path</Item>
        )}
        {local && CAN_OPEN_FOLDERS && (
          <Item
            onSelect={() => invoke("open_folder", { path: fullPath(root, into) }).catch((e) => toast(String(e), 6000))}
          >
            {dir ? "Open in the file manager" : `Show ${name} in its folder`}
          </Item>
        )}
      </ContextMenu.Content>
    </ContextMenu.Portal>
  );
}

const isText = (name: string) => /\.(md|markdown|txt|rst|adoc)$/i.test(name);

function FileIcon({ name }: { name: string }) {
  const cls = "size-3.5 shrink-0 text-text-3";
  const kind = mediaKind(name);
  if (kind === "image") return <FileImage className={cls} />;
  if (kind === "audio") return <FileAudio className={cls} />;
  if (kind === "video") return <FileVideoCamera className={cls} />;
  return isText(name) ? <FileText className={cls} /> : <File className={cls} />;
}

function Dir({ root, path, depth }: { root: number; path: string; depth: number }) {
  const key = keyOf(root, path);
  const listing = useFiles((s) => s.listings[key]);
  const error = useFiles((s) => s.listErrors[key]);
  const open = useFiles((s) => s.open);
  const active = useFiles((s) => s.peek);
  const docs = useFiles((s) => s.docs);
  const dirty = new Set(docs.filter(isDirty).map((d) => d.key));
  const studio = useWb((s) => s.session) && !!editKind();
  const working = useFiles((s) => s.roots?.find((r) => r.role === "working")?.id);
  if (error) return <Note className="py-1">{error}</Note>;
  if (!listing)
    return (
      <div className="py-[3px] text-text-3" style={{ paddingLeft: 8 + depth * 12 }}>
        Loading…
      </div>
    );
  if (!listing.entries.length)
    return (
      <div className="py-[3px] text-text-3" style={{ paddingLeft: 26 + depth * 12 }}>
        Empty
      </div>
    );
  return (
    <div role="group">
      {listing.entries.map((e) => {
        const p = path ? `${path}/${e.name}` : e.name;
        const k = keyOf(root, p);
        if (e.kind === "dir") {
          const o = !!open[k];
          // A Studio edit's folder opens in the Edit view; its chevron still shows the files in it.
          const edit = studio && root === working && /^edits\/[^/]+$/.test(p) ? e.name : null;
          return (
            <div key={e.name}>
              <Row
                depth={depth}
                onClick={() => (edit ? openEditView(edit) : void toggleDir(root, p))}
                onChevron={edit ? () => void toggleDir(root, p) : undefined}
                expanded={o}
                title={p}
                entry={{ root, path: p, dir: true }}
              >
                <span data-chevron className="flex shrink-0">
                  {o ? (
                    <ChevronDown className="size-3.5 shrink-0 text-text-3" />
                  ) : (
                    <ChevronRight className="size-3.5 shrink-0 text-text-3" />
                  )}
                </span>
                {edit ? (
                  <Clapperboard className="size-3.5 shrink-0 text-text-3" />
                ) : o ? (
                  <FolderOpen className="size-3.5 shrink-0 text-text-3" />
                ) : (
                  <Folder className="size-3.5 shrink-0 text-text-3" />
                )}
                <span className="truncate">{e.name}</span>
                {e.link && <Link2 className="size-3 shrink-0 text-text-3" aria-label="link" />}
              </Row>
              {o && <Dir root={root} path={p} depth={depth + 1} />}
            </div>
          );
        }
        return (
          <Row
            key={e.name}
            depth={depth}
            active={active === k}
            onClick={() => (e.kind === "file" ? preview(root, p) : undefined)}
            title={p}
            entry={e.kind === "file" ? { root, path: p, dir: false } : undefined}
          >
            <span className="w-3.5 shrink-0" />
            <FileIcon name={e.name} />
            <span className={cn("truncate", e.kind === "other" && "text-text-3")}>{e.name}</span>
            {e.link && <Link2 className="size-3 shrink-0 text-text-3" aria-label="link" />}
            {dirty.has(k) && <span className="ml-auto size-1.5 shrink-0 rounded-full bg-text" aria-label="unsaved" />}
          </Row>
        );
      })}
      {listing.truncated && <Note className="py-1">Only the first {listing.entries.length} entries are shown.</Note>}
    </div>
  );
}

function Found() {
  const found = useFiles((s) => s.found);
  const more = useFiles((s) => s.more);
  const roots = useFiles((s) => s.roots) || [];
  if (found == null) return <Note>Looking…</Note>;
  if (!found.length) return <Note>No file matches.</Note>;
  return (
    <div>
      {found.map((f) => {
        const name = f.path.split("/").pop()!;
        const dir = f.path.slice(0, f.path.length - name.length).replace(/\/$/, "");
        const r = roots.length > 1 ? roots.find((x) => x.id === f.root)?.name : null;
        return (
          <Row
            key={keyOf(f.root, f.path)}
            depth={0}
            onClick={() => {
              preview(f.root, f.path);
              setQuery("");
            }}
            title={f.path}
            entry={{ root: f.root, path: f.path, dir: false }}
          >
            <FileIcon name={name} />
            <span className="shrink-0">{name}</span>
            <span className="tail-cut min-w-0 text-[11.5px] text-text-3">
              <bdi>{[r, dir].filter(Boolean).join("/")}</bdi>
            </span>
          </Row>
        );
      })}
      {more && (
        <Note>Big folders (such as node_modules and target) are skipped, and only part of the rest was searched.</Note>
      )}
    </div>
  );
}

// ---- the open file --------------------------------------------------------------------------------------------------

const WHY: Record<string, string> = {
  binary: "This file isn't text, so it can't be shown here.",
  too_large: "This file is over 4 MB, which is more than the editor opens.",
  not_utf8: "This file isn't UTF-8 text, so it can't be edited here.",
};

// A subtitle file's lines, each with when it shows.
function Cues({ text }: { text: string }) {
  const cues = parseSubtitles(text);
  if (!cues.length) return <Note className="p-4">No timed lines in this file.</Note>;
  return (
    <ol className="flex flex-col" aria-label="Timed lines">
      {cues.map((c, i) => (
        <li key={i} className="flex gap-3 border-b border-border px-3 py-1.5 text-[13px]">
          <span className="w-[104px] shrink-0 font-mono text-[11.5px] leading-5 text-text-3 tabular-nums">
            {timeClock(c.start, true)}–{timeClock(c.end, true)}
          </span>
          <span className="min-w-0 flex-1 whitespace-pre-wrap">{c.text}</span>
        </li>
      ))}
    </ol>
  );
}

// A Markdown file's pictures are files beside it; a click opens one in a tab of its own.
export function docFiles(doc: Doc): MdFiles {
  const dir = doc.path.includes("/") ? doc.path.slice(0, doc.path.lastIndexOf("/")) : "";
  return { root: doc.root, dir, open: (root, path) => void openMediaTab(root, path) };
}

// What a preview shows for an open file: its Markdown rendered, or an SVG drawing as it stands in the editor. A
// drawing shows as a picture, so nothing in it runs.
export function DocPreview({ doc }: { doc: Doc }) {
  if (isSubtitles(doc.path)) return <Cues text={doc.draft} />;
  if (/\.svg$/i.test(doc.path))
    return (
      <div className="checker flex min-h-full items-center justify-center p-4">
        <img
          src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(doc.draft)}`}
          alt={`Preview of ${doc.path}`}
          className="max-h-full max-w-full"
        />
      </div>
    );
  return (
    <MarkdownFiles.Provider value={docFiles(doc)}>
      <Markdown text={doc.draft} />
    </MarkdownFiles.Provider>
  );
}

// An open file, in its own tab: its name and folder, Save, Revert, and the editor. The eye swaps the editor for the
// Markdown preview in the same place, and back. Pictures, recordings and videos show in a viewer or a player instead
// of the editor (an SVG drawing, which is text, opens in the editor and previews like Markdown).
// `onClose`: the file is previewed beside the tree, and this closes the preview.
export function FileView({ doc, onClose }: { doc: Doc; onClose?: () => void }) {
  const roots = useFiles((s) => s.roots) || [];
  const name0 = doc.path.split("/").pop() || doc.path;
  const subs = isSubtitles(name0) && doc.text != null;
  // Subtitles open as their timed lines; Markdown and drawings as text until the person asks for the preview.
  const shown = useFiles((s) => s.preview[doc.key] ?? subs);
  const root = roots.find((r) => r.id === doc.root);
  const dirty = isDirty(doc);
  const name = name0;
  const md = /\.(md|markdown|mdx)$/i.test(name);
  const svg = /\.svg$/i.test(name) && doc.text != null;
  const previewable = (md || svg || subs) && doc.text != null;
  const preview = previewable && shown;
  const pdf = /\.pdf$/i.test(name) && doc.text == null;
  const media = svg ? null : mediaKind(name);
  const [fit, setFit] = useState(true);
  const [info, setInfo] = useState<string | null>(null);
  const parent = doc.path.includes("/") ? doc.path.slice(0, doc.path.lastIndexOf("/")) : "";
  const local = root?.host === "local";
  // A LaTeX paper in a Research session: Source, Split and Preview, and Build (on this computer's folders).
  const research = useResearch();
  const paper = research && local && isTex(name) && doc.text != null;
  const folder = root ? (parent ? `${root.label.replace(/[\\/]$/, "")}/${parent}` : root.label) : "";
  const status = doc.saving ? "Saving…" : dirty ? "Unsaved" : media ? info : null;
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-[38px] items-center gap-1 border-b border-border px-2 py-1">
        <div className="min-w-0 flex-1" title={doc.path}>
          <div className="truncate text-[12.5px] font-semibold">{name}</div>
          {parent && (
            <div className="tail-cut text-[11px] text-text-3">
              <bdi>{parent}</bdi>
            </div>
          )}
        </div>
        {status && <span className="shrink-0 text-[11.5px] text-text-3">{status}</span>}
        {dirty && (
          <Button size="sm" variant="ghost" onClick={() => void reload(doc.key, true)} title="Drop your changes">
            Revert
          </Button>
        )}
        {doc.text != null && (
          <Tip label={`Save (${shortcutLabel("save", IS_MAC)})`}>
            <Button
              size="sm"
              variant={dirty ? "primary" : "outline"}
              disabled={!dirty || doc.saving}
              onClick={() => void (paper ? saveAndBuild(doc) : save(doc.key))}
            >
              Save
            </Button>
          </Tip>
        )}
        {media === "image" && (
          <Tip label={fit ? "Actual size" : "Fit"}>
            <Button
              variant="ghost"
              size="act"
              aria-label={fit ? "Show at actual size" : "Fit to the panel"}
              onClick={() => setFit(!fit)}
            >
              {fit ? <ZoomIn /> : <ZoomOut />}
            </Button>
          </Tip>
        )}
        {previewable && (
          <Tip label={preview ? "Hide the preview" : "Preview"}>
            <Button
              variant="ghost"
              size="act"
              aria-label={
                preview
                  ? "Hide the preview"
                  : svg
                    ? "Preview the drawing"
                    : subs
                      ? "Show the timed lines"
                      : "Preview the Markdown"
              }
              aria-pressed={preview}
              onClick={() => togglePreview(doc.key, shown)}
            >
              {preview ? <EyeOff /> : <Eye />}
            </Button>
          </Tip>
        )}
        {local && folder && !onClose && <OpenFolderButton path={folder} label="Open the folder it's in" />}
        {onClose ? (
          <Tip label="Close">
            <Button variant="ghost" size="act" aria-label="Close the preview" onClick={onClose}>
              <X />
            </Button>
          </Tip>
        ) : (
          <WidenButton />
        )}
      </div>
      {/* A paper's own row, so the file's header keeps its name and buttons in a narrow panel. */}
      {paper && (
        <div className="flex min-h-[34px] items-center gap-2 border-b border-border px-2 py-1">
          <PaperBar doc={doc} />
        </div>
      )}
      {doc.changedOnDisk && (
        <div className="flex flex-wrap items-center gap-2 border-b border-border bg-surface px-3 py-1.5 text-[12px] text-text-2">
          <span className="min-w-0 flex-1">This file changed on disk while you were editing it.</span>
          <Button size="sm" onClick={() => void reload(doc.key, true)}>
            Load the new version
          </Button>
          <Button
            size="sm"
            variant="ghost"
            onClick={() =>
              useFiles.setState((s) => ({
                docs: s.docs.map((d) => (d.key === doc.key ? { ...d, changedOnDisk: false } : d)),
              }))
            }
          >
            Keep mine
          </Button>
        </div>
      )}
      {doc.error && !doc.saving && <Note className="border-b border-border">{doc.error}</Note>}
      <div className="min-h-0 flex-1">
        {pdf ? (
          <PdfView source={{ kind: "file", root: doc.root, path: doc.path }} title={name} />
        ) : media ? (
          <MediaView
            doc={doc}
            kind={media}
            name={name}
            fit={fit}
            remote={!local}
            engine={root?.role === "working" && !!editKind()}
            onInfo={setInfo}
          />
        ) : doc.text == null ? (
          <Note className="p-4">{WHY[doc.reason || ""] || "This file can't be shown here."}</Note>
        ) : paper ? (
          <PaperBody doc={doc} />
        ) : preview ? (
          // The preview takes the editor's place while the eye is on.
          <div
            aria-label={`Preview of ${name}`}
            className={cn(
              "h-full min-h-0 overflow-auto",
              !svg && !subs && "px-4 py-3 font-chat text-chat leading-[var(--leading)]",
            )}
          >
            <DocPreview doc={doc} />
          </div>
        ) : (
          <CodeEditor
            path={doc.path}
            value={doc.draft}
            onChange={(v) => edit(doc.key, v)}
            onSave={() => void save(doc.key)}
            label={`Editing ${doc.path}`}
          />
        )}
      </div>
    </div>
  );
}

const CANT: Record<MediaKind, string> = {
  image: "This picture can't be shown here.",
  audio: "This recording can't be played here.",
  video: "This video can't be played here.",
};

const clock = (secs: number) => {
  const s = Math.round(secs);
  const h = Math.floor(s / 3600);
  const mm = String(Math.floor((s % 3600) / 60));
  const ss = String(s % 60).padStart(2, "0");
  return h ? `${h}:${mm.padStart(2, "0")}:${ss}` : `${mm}:${ss}`;
};

// A picture, recording or video from the session's folders, in place of the editor. `onInfo` gets a line for the
// header: a picture's size in pixels, or how long a recording or video runs, and the file's size.
// `engine`: a Studio project's file, so a video or recording the web view can't play (ProRes, MKV) plays in Studio's
// engine instead.
function MediaView({
  doc,
  kind,
  name,
  fit,
  remote,
  engine,
  onInfo,
}: {
  doc: Doc;
  kind: MediaKind;
  name: string;
  fit: boolean;
  remote: boolean;
  engine: boolean;
  onInfo: (s: string | null) => void;
}) {
  const [failed, setFailed] = useState(false);
  const src = fileMediaUrl(doc.root, doc.path, doc.version);
  const size = bytes(doc.size);
  useEffect(() => {
    setFailed(false);
    onInfo(size);
  }, [src]);
  // A Studio project's video that plays here only as sound, or not at all, plays in the engine.
  const check = useVideoCheck(src, engine && kind === "video" && !failed, () => setFailed(true));
  if (failed && engine && kind !== "image")
    return <FilePlayer file={doc.path} failed={CANT[kind]} className="flex h-full min-h-0 flex-col" />;
  if (failed)
    return (
      <Note className="p-4">
        {CANT[kind]}
        {remote && doc.size > 64 * 1024 * 1024
          ? " It's over 64 MB, more than is read from the other computer for a preview."
          : ""}
      </Note>
    );
  if (kind === "image")
    return (
      <div className="checker h-full overflow-auto">
        <div
          className={cn(
            "flex min-h-full p-4",
            fit ? "h-full items-center justify-center" : "items-start justify-start",
          )}
        >
          <img
            src={src}
            alt={name}
            onLoad={(e) => onInfo(`${e.currentTarget.naturalWidth} × ${e.currentTarget.naturalHeight} · ${size}`)}
            onError={() => setFailed(true)}
            className={cn("block max-w-none", fit && "max-h-full max-w-full object-contain")}
          />
        </div>
      </div>
    );
  const loaded = (e: { currentTarget: HTMLMediaElement }) => {
    const d = e.currentTarget.duration;
    onInfo(Number.isFinite(d) ? `${clock(d)} · ${size}` : size);
  };
  if (kind === "video")
    return (
      <div className="flex h-full items-center justify-center bg-surface p-4">
        <video
          src={src}
          controls
          preload="metadata"
          onLoadedMetadata={(e) => (loaded(e), check.onLoadedMetadata(e))}
          onError={() => setFailed(true)}
          className="max-h-full max-w-full rounded-[3px] bg-black"
        />
      </div>
    );
  return (
    <div className="flex h-full flex-col items-center justify-center gap-3 bg-surface p-6">
      <span className="grid size-12 place-items-center rounded-full border border-border bg-bg text-text-3 [&>svg]:size-5">
        <AudioLines />
      </span>
      <audio
        src={src}
        controls
        preload="metadata"
        onLoadedMetadata={loaded}
        onError={() => setFailed(true)}
        className="w-full max-w-[420px]"
      />
    </div>
  );
}
