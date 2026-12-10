// The Files view (view "files", shared by workbenches; its backend is the leeway-workbench-shared crate): the
// session's folders as a tree beside an editor with a tab per open file. In a wide panel the tree and the editor sit
// side by side, and Hide the files gives the open file the whole panel; in a narrow one the open file takes the panel
// and a Files button goes back to the tree. Drag the panel's left edge, or press Widen, for more room.

import {
  ArrowLeft,
  ChevronDown,
  ChevronRight,
  Eye,
  File,
  FileText,
  Folder,
  FolderOpen,
  Link2,
  Maximize2,
  Minimize2,
  PanelLeftClose,
  Pencil,
  RotateCw,
  Search,
  X,
} from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { OpenFolderButton, Tag } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { Markdown } from "@/lib/markdown";
import {
  closeDoc,
  edit,
  isDirty,
  keyOf,
  loadRoots,
  openFile,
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
import { CodeEditor } from "./CodeEditor";

const PANEL = "Workbench"; // the panel's label, which its width is kept under
const WIDE = 600; // from this width the tree and the editor sit side by side
const ALONE_KEY = "leeway-files-alone"; // the open file alone, without the tree, in a wide panel

const Note = ({ children, className }: { children: ReactNode; className?: string }) => (
  <p className={cn("m-0 px-3 py-2 text-[12.5px] text-text-3", className)}>{children}</p>
);

function useWidth<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  const [w, setW] = useState(0);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setW(el.clientWidth));
    ro.observe(el);
    setW(el.clientWidth);
    return () => ro.disconnect();
  }, []);
  return [ref, w] as const;
}

export function FilesView() {
  const roots = useFiles((s) => s.roots);
  const active = useFiles((s) => s.docs.find((d) => d.key === s.active) ?? null);
  const [ref, width] = useWidth<HTMLDivElement>();
  const [showTree, setShowTree] = useState(false);
  const [alone, setAloneState] = useState(() => localStorage.getItem(ALONE_KEY) === "1");
  const setAlone = (on: boolean) => {
    setAloneState(on);
    if (on) localStorage.setItem(ALONE_KEY, "1");
    else localStorage.removeItem(ALONE_KEY);
  };
  useEffect(() => {
    if (roots == null) void loadRoots();
  }, [roots]);
  // Opening a file in a narrow panel shows it.
  useEffect(() => setShowTree(false), [active?.key]);
  const wide = width >= WIDE;
  const tree = !active || wide || showTree;
  return (
    <div ref={ref} className="flex h-full min-h-0 flex-col">
      {wide && active && alone ? (
        <DocPane doc={active} onFiles={() => setAlone(false)} />
      ) : wide ? (
        <div className="grid min-h-0 flex-1 grid-cols-[minmax(180px,30%)_1fr]">
          <TreePane />
          <div className="flex min-h-0 min-w-0 flex-col border-l border-border">
            {active ? <DocPane doc={active} onHideFiles={() => setAlone(true)} /> : <NoFile />}
          </div>
        </div>
      ) : tree ? (
        <TreePane onBack={active ? () => setShowTree(false) : undefined} />
      ) : (
        <DocPane doc={active!} onFiles={() => setShowTree(true)} />
      )}
    </div>
  );
}

function NoFile() {
  return (
    <div className="flex flex-1 items-center justify-center p-6 text-center text-[12.5px] text-text-3">
      Pick a file on the left to read or edit it.
    </div>
  );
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
        onClick={() => setPanelWidth(PANEL, widened ? null : Math.min(maxWidth(), Math.max(760, Math.round(window.innerWidth * 0.55))))}
      >
        {widened ? <Minimize2 /> : <Maximize2 />}
      </Button>
    </Tip>
  );
}

// ---- the tree -------------------------------------------------------------------------------------------------------

function TreePane({ onBack }: { onBack?: () => void }) {
  const roots = useFiles((s) => s.roots);
  const error = useFiles((s) => s.rootsError);
  const query = useFiles((s) => s.query);
  return (
    <div className="flex min-h-0 min-w-0 flex-col">
      <div className="flex items-center gap-1 border-b border-border px-2 py-1.5">
        {onBack && (
          <Tip label="Back to the open file">
            <Button variant="ghost" size="act" aria-label="Back to the open file" onClick={onBack}>
              <ArrowLeft />
            </Button>
          </Tip>
        )}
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
            <button type="button" aria-label="Clear" className="text-text-3 hover:text-text" onClick={() => setQuery("")}>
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
      <Row depth={0} onClick={() => void toggleDir(r.id, "")} expanded={open} title={r.label}>
        {open ? <ChevronDown className="size-3.5 shrink-0 text-text-3" /> : <ChevronRight className="size-3.5 shrink-0 text-text-3" />}
        <span className="truncate font-semibold">{r.name}</span>
        {r.role !== "working" && <Tag className="ml-1">source</Tag>}
        {r.host !== "local" && <Tag className="ml-1" title={r.label}>{r.host.replace(/^ssh /, "")}</Tag>}
      </Row>
      {open && <Dir root={r.id} path="" depth={1} />}
    </div>
  );
}

function Row({ depth, onClick, children, active, expanded, title }: {
  depth: number;
  onClick: () => void;
  children: ReactNode;
  active?: boolean;
  expanded?: boolean;
  title?: string;
}) {
  return (
    <button
      type="button"
      role="treeitem"
      aria-expanded={expanded}
      aria-selected={active}
      title={title}
      onClick={onClick}
      className={cn("flex w-full min-w-0 items-center gap-1.5 py-[3px] pr-2 text-left hover:bg-surface-2", active && "bg-surface-2 font-medium text-text")}
      style={{ paddingLeft: 8 + depth * 12 }}
    >
      {children}
    </button>
  );
}

const isText = (name: string) => /\.(md|markdown|txt|rst|adoc)$/i.test(name);

function Dir({ root, path, depth }: { root: number; path: string; depth: number }) {
  const key = keyOf(root, path);
  const listing = useFiles((s) => s.listings[key]);
  const error = useFiles((s) => s.listErrors[key]);
  const open = useFiles((s) => s.open);
  const active = useFiles((s) => s.active);
  const docs = useFiles((s) => s.docs);
  const dirty = new Set(docs.filter(isDirty).map((d) => d.key));
  if (error) return <Note className="py-1">{error}</Note>;
  if (!listing) return <div className="py-[3px] text-text-3" style={{ paddingLeft: 8 + depth * 12 }}>Loading…</div>;
  if (!listing.entries.length) return <div className="py-[3px] text-text-3" style={{ paddingLeft: 26 + depth * 12 }}>Empty</div>;
  return (
    <div role="group">
      {listing.entries.map((e) => {
        const p = path ? `${path}/${e.name}` : e.name;
        const k = keyOf(root, p);
        if (e.kind === "dir") {
          const o = !!open[k];
          return (
            <div key={e.name}>
              <Row depth={depth} onClick={() => void toggleDir(root, p)} expanded={o} title={p}>
                {o ? <ChevronDown className="size-3.5 shrink-0 text-text-3" /> : <ChevronRight className="size-3.5 shrink-0 text-text-3" />}
                {o ? <FolderOpen className="size-3.5 shrink-0 text-text-3" /> : <Folder className="size-3.5 shrink-0 text-text-3" />}
                <span className="truncate">{e.name}</span>
                {e.link && <Link2 className="size-3 shrink-0 text-text-3" aria-label="link" />}
              </Row>
              {o && <Dir root={root} path={p} depth={depth + 1} />}
            </div>
          );
        }
        return (
          <Row key={e.name} depth={depth} active={active === k} onClick={() => (e.kind === "file" ? void openFile(root, p) : undefined)} title={p}>
            <span className="w-3.5 shrink-0" />
            {isText(e.name) ? <FileText className="size-3.5 shrink-0 text-text-3" /> : <File className="size-3.5 shrink-0 text-text-3" />}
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
              void openFile(f.root, f.path);
              setQuery("");
            }}
            title={f.path}
          >
            <File className="size-3.5 shrink-0 text-text-3" />
            <span className="shrink-0">{name}</span>
            <span className="tail-cut min-w-0 text-[11.5px] text-text-3">
              <bdi>{[r, dir].filter(Boolean).join("/")}</bdi>
            </span>
          </Row>
        );
      })}
      {more && <Note>Big folders (such as node_modules and target) are skipped, and only part of the rest was searched.</Note>}
    </div>
  );
}

// ---- the open file --------------------------------------------------------------------------------------------------

function Tabs() {
  const docs = useFiles((s) => s.docs);
  const active = useFiles((s) => s.active);
  if (docs.length < 2) return null;
  return (
    <div className="flex shrink-0 overflow-x-auto border-b border-border bg-side" role="tablist" aria-label="Open files">
      {docs.map((d) => {
        const name = d.path.split("/").pop();
        const on = d.key === active;
        return (
          <div
            key={d.key}
            role="tab"
            aria-selected={on}
            className={cn("group/tab flex shrink-0 items-center gap-1 border-r border-border py-1 pl-2.5 pr-1 text-[12px] text-text-2", on && "bg-bg text-text")}
            title={d.path}
          >
            <button type="button" className="max-w-[160px] truncate" onClick={() => useFiles.setState({ active: d.key })}>
              {name}
            </button>
            <button
              type="button"
              aria-label={`Close ${name}`}
              className="grid size-4 place-items-center rounded-sm text-text-3 hover:bg-surface-2 hover:text-text"
              onClick={() => void closeDoc(d.key)}
            >
              {isDirty(d) ? <span className="size-1.5 rounded-full bg-text group-hover/tab:hidden" /> : null}
              <X className={cn("size-3", isDirty(d) && "hidden group-hover/tab:block")} />
            </button>
          </div>
        );
      })}
    </div>
  );
}

const WHY: Record<string, string> = {
  binary: "This file isn't text, so it can't be shown here.",
  too_large: "This file is over 4 MB, which is more than the editor opens.",
  not_utf8: "This file isn't UTF-8 text, so it can't be edited here.",
};

// An open file. `onFiles` puts a Show the files button before its name (the file has the panel to itself);
// `onHideFiles` puts a Hide the files button there (the tree is beside it).
function DocPane({ doc, onFiles, onHideFiles }: { doc: Doc; onFiles?: () => void; onHideFiles?: () => void }) {
  const roots = useFiles((s) => s.roots) || [];
  const preview = useFiles((s) => !!s.preview[doc.key]);
  const root = roots.find((r) => r.id === doc.root);
  const dirty = isDirty(doc);
  const name = doc.path.split("/").pop() || doc.path;
  const md = /\.(md|markdown|mdx)$/i.test(name);
  const parent = doc.path.includes("/") ? doc.path.slice(0, doc.path.lastIndexOf("/")) : "";
  const local = root?.host === "local";
  const folder = root ? (parent ? `${root.label.replace(/[\\/]$/, "")}/${parent}` : root.label) : "";
  const status = doc.saving ? "Saving…" : dirty ? "Unsaved" : null;
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <Tabs />
      <div className="flex min-h-[38px] items-center gap-1 border-b border-border px-2 py-1">
        {onFiles && (
          <Tip label="Show the files">
            <Button variant="ghost" size="act" aria-label="Show the files" onClick={onFiles}>
              <ArrowLeft />
            </Button>
          </Tip>
        )}
        {onHideFiles && (
          <Tip label="Hide the files">
            <Button variant="ghost" size="act" aria-label="Hide the files" onClick={onHideFiles}>
              <PanelLeftClose />
            </Button>
          </Tip>
        )}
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
          <Tip label={`Save (${/Mac/.test(navigator.platform) ? "⌘" : "Ctrl+"}S)`}>
            <Button size="sm" variant={dirty ? "primary" : "outline"} disabled={!dirty || doc.saving} onClick={() => void save(doc.key)}>
              Save
            </Button>
          </Tip>
        )}
        {md && doc.text != null && (
          <Tip label={preview ? "Edit" : "Preview"}>
            <Button variant="ghost" size="act" aria-label={preview ? "Edit the Markdown" : "Preview the Markdown"} onClick={() => togglePreview(doc.key)}>
              {preview ? <Pencil /> : <Eye />}
            </Button>
          </Tip>
        )}
        {local && folder && <OpenFolderButton path={folder} label="Open the folder it's in" />}
        <Tip label="Close">
          <Button variant="ghost" size="act" aria-label={`Close ${name}`} onClick={() => void closeDoc(doc.key)}>
            <X />
          </Button>
        </Tip>
        {onFiles && <WidenButton />}
      </div>
      {doc.changedOnDisk && (
        <div className="flex flex-wrap items-center gap-2 border-b border-border bg-surface px-3 py-1.5 text-[12px] text-text-2">
          <span className="min-w-0 flex-1">This file changed on disk while you were editing it.</span>
          <Button size="sm" onClick={() => void reload(doc.key, true)}>
            Load the new version
          </Button>
          <Button size="sm" variant="ghost" onClick={() => useFiles.setState((s) => ({ docs: s.docs.map((d) => (d.key === doc.key ? { ...d, changedOnDisk: false } : d)) }))}>
            Keep mine
          </Button>
        </div>
      )}
      {doc.error && !doc.saving && <Note className="border-b border-border">{doc.error}</Note>}
      <div className="min-h-0 flex-1">
        {doc.text == null ? (
          <Note className="p-4">{WHY[doc.reason || ""] || "This file can't be shown here."}</Note>
        ) : md && preview ? (
          <div className="h-full overflow-auto px-4 py-3 text-[13px]">
            <Markdown text={doc.draft} />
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
