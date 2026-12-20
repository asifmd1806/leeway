import { Activity as ActivityIcon, ChevronRight, Info, X } from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import { useEffect, useState, type ReactNode } from "react";
import { CopyButton, OpenFolderButton, Tag } from "@/components/ui/misc";
import { ResizeHandle } from "@/components/ui/resize-handle";
import { Reveal } from "@/components/ui/reveal";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { shortcutLabel } from "@/lib/shortcuts";
import { IS_MAC } from "@/lib/transport";
import { ago, baseName, parentDir, pct, tokens, when } from "@/lib/format";
import type { Activity as ActivityInfo, Piece } from "@/lib/types";
import { closeActivity, useApp } from "@/store/app";
import { usePanelWidth } from "@/store/panelWidth";
import { Button } from "@/components/ui/button";
import { FileDialog, type OpenFile } from "./FileDialog";

// The activity drawer, which slides over the chat from the session's Activity button: how the context is spent, the
// session's id and folders, its source folders, the instruction files sent (AGENTS.md), and the memory files with
// what this session changed in them. Each memory and instruction
// file opens in a dialog that shows it as Markdown and lets the user edit it. The backend works the report out
// (leeway_core::activity) when a session opens and after every turn, undo and compaction. The window shows the drawer
// only once the session exists (after its first message).

// Sections shown expanded; kept while the window is open. The panel opens with every section folded, so it shows only
// their headers until one is opened.
const openParts = new Set<string>();

// The categories, darkest first, as the bar draws them.
const SHADES: Record<string, number> = {
  system_prompt: 1,
  system_tools: 0.82,
  mcp_tools: 0.66,
  mcp_instructions: 0.54,
  memory_files: 0.42,
  skills: 0.32,
  environment: 0.22,
  messages: 0.6,
};

const Empty = ({ children }: { children: ReactNode }) => <p className="my-0.5 text-[12.5px] text-text-3">{children}</p>;
const Foot = ({ children }: { children: ReactNode }) => <p className="mb-0 mt-1 text-[12px] text-text-3">{children}</p>;
const Num = ({ children, className }: { children: ReactNode; className?: string }) => (
  <span className={cn("ml-auto whitespace-nowrap font-code text-[11.5px] text-text-2", className)}>{children}</span>
);
// A row's buttons: out of sight until the row is hovered or a button has keyboard focus, so a list reads as names.
const Actions = ({ children }: { children: ReactNode }) => (
  <span className="inline-flex shrink-0 items-center opacity-0 transition-opacity duration-100 group-hover/row:opacity-100 group-focus-within/row:opacity-100 [&_button]:opacity-100">
    {children}
  </span>
);

export function ActivityDrawer() {
  const open = useApp((s) => s.activityOpen && !!s.sessionId && !s.page);
  const [file, setFile] = useState<OpenFile | null>(null);
  const width = usePanelWidth((s) => s.widths.activity);
  // Escape puts the drawer away, unless a file is open over it (the file's dialog takes that Escape).
  useEffect(() => {
    if (!open || file) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented && !document.querySelector("[role=dialog],[role=menu]"))
        closeActivity();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, file]);
  return (
    <>
      <AnimatePresence initial={false}>
        {open && (
          // As tall as what it shows, up to the chat's height; past that (or past its width) it scrolls inside, with no scroll bar drawn.
          <motion.aside
            key="activity"
            aria-label="Activity"
            initial={{ x: "100%" }}
            animate={{ x: 0 }}
            exit={{ x: "100%" }}
            className="absolute right-0 top-0 z-20 flex max-h-full w-[360px] max-w-full flex-col rounded-bl-lg border-b border-l border-border bg-side shadow-[0_0_24px_var(--backdrop)]"
            style={width ? { width } : undefined}
          >
            <ResizeHandle panel="activity" edge="left" label="Resize the activity" />
            <div className="flex h-10 shrink-0 items-center gap-2 border-b border-border pl-4 pr-1.5">
              <ActivityIcon className="size-3.5 text-text-2" />
              <h2 className="m-0 text-[13px] font-semibold">Activity</h2>
              <span className="flex-1" />
              <Tip label={`Hide the activity (${shortcutLabel("activity", IS_MAC)} or Esc)`}>
                <Button variant="ghost" size="icon" aria-label="Hide the activity" onClick={closeActivity}>
                  <X />
                </Button>
              </Tip>
            </div>
            <div className="scroll-hidden min-h-0 shrink overflow-auto text-[13px]">
              <Report open={setFile} />
            </div>
          </motion.aside>
        )}
      </AnimatePresence>
      <FileDialog file={file} onClose={() => setFile(null)} />
    </>
  );
}

function Report({ open }: { open: (f: OpenFile) => void }) {
  const a = useApp((s) => s.activity);
  const worker = useApp((s) => s.worker);
  if (!a)
    return (
      <div className="px-4 py-3">
        <Empty>{worker ? "Loading…" : "Open a session to see its folders, instructions, memory and context."}</Empty>
      </div>
    );
  return (
    <div className="pt-1">
      {a.note && <Note>{a.note}</Note>}
      {/* What changes turn by turn first (how full the context is), then what the session is and where it works, then
          what it was told at the start, and last the notes it keeps for later sessions. */}
      <Section id="context" title="Context">
        <Context a={a} />
      </Section>
      <Section id="session" title="Session">
        <SessionPart a={a} />
      </Section>
      <Section id="sources" title="Sources" count={a.source_dirs.length || null}>
        <Sources a={a} />
      </Section>
      <Section id="instructions" title="Instructions" count={a.instructions.length || null}>
        <Instructions a={a} open={open} />
      </Section>
      <Section id="memory" title="Memory files" count={(a.memory.files || []).length || null}>
        <Memory a={a} open={open} />
      </Section>
    </div>
  );
}

const Note = ({ children }: { children: ReactNode }) => (
  <p className="mx-4 mb-1 mt-2 rounded-sm bg-surface px-2.5 py-2 text-[12.5px] text-text-2">{children}</p>
);

function Section({
  id,
  title,
  count,
  children,
}: {
  id: string;
  title: string;
  count?: number | null;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(openParts.has(id));
  return (
    <section className="border-b border-border last:border-b-0">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => {
          const next = !open;
          setOpen(next);
          if (next) openParts.add(id);
          else openParts.delete(id);
        }}
        className="flex w-full select-none items-center gap-1.5 py-[11px] pl-3 pr-4 text-left font-semibold hover:bg-surface"
      >
        <ChevronRight className={cn("size-3 text-text-3 transition-transform duration-100", open && "rotate-90")} />
        <span className="flex-1">{title}</span>
        {count != null && <span className="font-code text-[11.5px] font-normal text-text-3">{count}</span>}
      </button>
      <Reveal open={open}>
        <div className="flex flex-col px-4 pb-3">{children}</div>
      </Reveal>
    </section>
  );
}

// One fact: a short label on the left, the value beside it, and its buttons on hover.
function Fact({
  label,
  value,
  tip,
  mono,
  muted,
  actions,
}: {
  label: string;
  value: string;
  tip?: string;
  mono?: boolean;
  muted?: boolean;
  actions?: ReactNode;
}) {
  return (
    <div className="group/row grid min-h-[28px] grid-cols-[72px_minmax(0,1fr)_auto] items-center gap-2">
      <span className="text-[12px] text-text-3">{label}</span>
      <span
        className={cn("truncate text-[12.5px]", mono && "font-code text-[11.5px]", muted && "text-text-3")}
        title={tip || value}
      >
        {value}
      </span>
      {actions ? <Actions>{actions}</Actions> : <span />}
    </div>
  );
}

const FolderActions = ({ path }: { path: string }) => (
  <>
    <OpenFolderButton path={path} />
    <CopyButton value={path} />
  </>
);

function SessionPart({ a }: { a: ActivityInfo }) {
  const s = a.session || {};
  return (
    <div className="flex flex-col">
      {s.id ? <Fact label="ID" value={s.id} mono actions={<CopyButton value={s.id} what="session ID" />} /> : null}
      <Fact label="Folder" value={baseName(a.workdir)} tip={a.workdir} actions={<FolderActions path={a.workdir} />} />
      {s.created ? <Fact label="Started" value={ago(s.created)} tip={when(s.created)} /> : null}
    </div>
  );
}

// A folder by its name, with where it is in a quieter line-end, and its buttons on hover.
function FolderRow({ path }: { path: string }) {
  return (
    <div className="group/row flex min-h-[28px] min-w-0 items-center gap-2" title={path}>
      <span className="shrink-0 text-[12.5px] font-medium">{baseName(path)}</span>
      <span className="tail-cut min-w-0 flex-1 font-code text-[11px] text-text-3">
        <bdi>{parentDir(path)}</bdi>
      </span>
      <Actions>
        <FolderActions path={path} />
      </Actions>
    </div>
  );
}

function Sources({ a }: { a: ActivityInfo }) {
  if (!a.source_dirs.length)
    return <Empty>No source folders. A project can add folders the agent reads besides its working folder.</Empty>;
  return (
    <div className="flex flex-col">
      {a.source_dirs.map((d) => (
        <FolderRow key={d} path={d} />
      ))}
    </div>
  );
}

// A file's size, as a quiet tag: "~190 tokens".
const SizeTag = ({ n }: { n: number }) => (
  <Tag className="font-code font-normal normal-case tracking-normal">~{tokens(n)} tokens</Tag>
);

// A file in a list: its name, an info icon whose tip says what the file is, a tag, its size; the whole row opens it.
function FileRow({
  name,
  info,
  tag,
  size,
  onOpen,
  gone,
  path,
}: {
  name: string;
  info?: string;
  tag?: string | null;
  size?: number | null;
  onOpen?: () => void;
  gone?: boolean;
  path?: boolean;
}) {
  const body = (
    <>
      <span
        className={cn(
          "min-w-0 truncate text-[12.5px] font-medium",
          path && "tail-cut",
          gone && "text-text-3 line-through",
        )}
      >
        {path ? <bdi>{name}</bdi> : name}
      </span>
      {info && (
        <Tip label={info}>
          <span className="inline-flex shrink-0 text-text-3 hover:text-text">
            <Info className="size-[13px]" aria-hidden />
          </span>
        </Tip>
      )}
      <span className="flex-1" />
      {tag && <Tag>{tag}</Tag>}
      {size != null && <SizeTag n={size} />}
    </>
  );
  if (!onOpen)
    return (
      <div className="flex min-h-[28px] min-w-0 items-center gap-1.5 px-2" title={info}>
        {body}
      </div>
    );
  return (
    <button
      type="button"
      onClick={onOpen}
      aria-label={info ? `${name}. ${info}` : name}
      className="flex min-h-[28px] w-full min-w-0 items-center gap-1.5 rounded-sm px-2 text-left hover:bg-surface-2 focus-visible:bg-surface-2"
    >
      {body}
    </button>
  );
}

// What each kind of instruction file is, for its info tip and the dialog.
const KIND_FACTS: Record<string, string> = {
  user: "Your instructions",
  project: "Project instructions",
  workbench: "Workbench instructions",
};

function Instructions({ a, open }: { a: ActivityInfo; open: (f: OpenFile) => void }) {
  if (!a.instructions.length)
    return (
      <Empty>
        No AGENTS.md was sent. One in the working folder, a source folder or ~/.leeway gives the agent standing
        instructions.
      </Empty>
    );
  return (
    <div className="-mx-2 flex flex-col">
      {a.instructions.map((f) => {
        // A workbench's file goes by what it is, not by its file name (INSTRUCTIONS.md); AGENTS.md files keep theirs.
        const name = f.kind === "workbench" ? "Workbench instructions" : baseName(f.path);
        const what =
          f.kind === "workbench"
            ? `${baseName(f.path)}, sent with the first message`
            : `${KIND_FACTS[f.kind] || `${cap1(f.kind)} instructions`}, sent with the first message`;
        return (
          <FileRow
            key={f.path}
            name={name}
            info={what}
            size={f.tokens}
            onOpen={() =>
              open({ name, path: f.path, text: f.text, facts: `${what} · about ${tokens(f.tokens)} tokens` })
            }
          />
        );
      })}
    </div>
  );
}

const cap1 = (w: string) => (w ? w[0].toUpperCase() + w.slice(1) : w);
const ACTIONS: Record<string, string> = { created: "new", updated: "changed", deleted: "removed" };

// A file inside the memory folder, as a full path.
function memoryPath(dir: string | null | undefined, rel: string) {
  if (!dir) return rel;
  const sep = /\\/.test(dir) && !/\//.test(dir) ? "\\" : "/";
  return `${dir.replace(/[\\/]+$/, "")}${sep}${String(rel).split("/").join(sep)}`;
}

// Every file in the memory folder, MEMORY.md first, with its size; a file the agent created or changed in this session
// is tagged, and one it removed is listed too, struck through. Click a file to read or edit all of it.
function Memory({ a, open }: { a: ActivityInfo; open: (f: OpenFile) => void }) {
  const m = a.memory;
  if (!m.enabled) return <Empty>Memory is off. Remove "memory": false from config.json to turn it on.</Empty>;
  const changed = new Map(m.changes.map((c) => [c.path, c]));
  const files = m.files || [];
  const gone = m.changes.filter((c) => c.action === "deleted");
  if (!files.length && !gone.length) return <Empty>The agent keeps notes here that later sessions read.</Empty>;
  return (
    <div className="-mx-2 flex flex-col">
      {files.map((f) => {
        const c = changed.get(f.path);
        const did = c ? `${c.action === "created" ? "created" : "changed"} in turn ${c.turn}` : null;
        const what =
          f.path === "MEMORY.md"
            ? "The memory index, read at the start of each session"
            : "A note the agent keeps for later sessions";
        return (
          <FileRow
            key={f.path}
            name={f.path}
            path
            info={did ? `${what}. ${cap1(did)}.` : what}
            tag={c ? ACTIONS[c.action] || c.action : null}
            size={f.tokens}
            onOpen={() =>
              open({
                name: f.path,
                path: memoryPath(m.dir, f.path),
                text: f.text,
                memory: f.path,
                facts: ["Memory file", `about ${tokens(f.tokens)} tokens`, did ? cap1(did) : null]
                  .filter(Boolean)
                  .join(" · "),
              })
            }
          />
        );
      })}
      {gone.map((c) => (
        <FileRow key={`gone-${c.path}`} name={c.path} path gone tag="removed" info={`Removed in turn ${c.turn}`} />
      ))}
    </div>
  );
}

function Swatch({ shade, kind }: { shade?: number; kind?: "striped" | "buffer" | "free" }) {
  return (
    <span
      className={cn(
        "size-2.5 shrink-0 rounded-[3px] bg-text",
        kind === "striped" && "seg-striped",
        kind === "buffer" && "seg-buffer",
        kind === "free" && "border border-border-strong !bg-surface-2",
      )}
      style={shade != null ? { opacity: shade } : undefined}
    />
  );
}

function Legend({
  label,
  n,
  of,
  shade,
  kind,
  zero,
}: {
  label: string;
  n: number;
  of: number;
  shade?: number;
  kind?: "striped" | "buffer" | "free";
  zero?: boolean;
}) {
  return (
    <div className={cn("flex items-center gap-2 py-px text-[12.5px]", zero && "text-text-3")}>
      <Swatch shade={shade} kind={kind} />
      <span className="flex-1">{label}</span>
      <Num className="ml-0">{tokens(n)}</Num>
      <span className="w-10 text-right font-code text-[11px] text-text-3">{pct(n, of)}</span>
    </div>
  );
}

function PieceList({ title, items, none }: { title: string; items: Piece[]; none: string }) {
  const [open, setOpen] = useState(false);
  const total = items.reduce((n, i) => n + i.tokens, 0);
  return (
    <div className="border-b border-border">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="flex w-full select-none items-center gap-1.5 px-0.5 py-2 text-left text-[12.5px] font-medium hover:bg-surface"
      >
        <ChevronRight className={cn("size-3 text-text-3 transition-transform duration-100", open && "rotate-90")} />
        <span className="flex-1">{title}</span>
        <Num>{items.length ? `${items.length} · ${tokens(total)}` : "none"}</Num>
      </button>
      <Reveal open={open}>
        <div className="pb-2 pl-[18px] pr-0.5">
          {!items.length && <Empty>{none}</Empty>}
          {[...items]
            .sort((x, y) => y.tokens - x.tokens)
            .map((i, k) => (
              <div
                key={`${i.name}-${k}`}
                className="group/row flex min-h-[26px] min-w-0 items-center gap-2"
                title={i.detail ? `${i.name}\n${i.detail}` : i.name}
              >
                <span className="min-w-0 flex-1 truncate font-code text-[11.5px]">{i.name}</span>
                <Num className="ml-0">{tokens(i.tokens)}</Num>
                {i.detail && /[\\/]/.test(i.detail) ? (
                  <Actions>
                    <CopyButton value={i.detail} />
                  </Actions>
                ) : null}
              </div>
            ))}
        </div>
      </Reveal>
    </div>
  );
}

function Context({ a }: { a: ActivityInfo }) {
  const c = a.context;
  const window = c.window || 0;
  const whole = window || c.used || 1;
  const label = c.categories
    .filter((k) => k.tokens)
    .map((k) => `${k.label} ${tokens(k.tokens)}`)
    .join(", ");
  return (
    <>
      <div className="text-[13px] text-text-2">
        <strong className="text-[15px] text-text">{tokens(c.used)}</strong>
        {window ? ` of ${tokens(window)} tokens (${pct(c.used, window)})` : " tokens"}
      </div>
      {/* The bar: each category, then the compaction buffer, then free space. Without a window it shows the shares. */}
      <div
        role="img"
        aria-label={label}
        className="mb-1.5 mt-1 flex h-2.5 gap-px overflow-hidden rounded-full bg-surface-2"
      >
        {c.categories
          .filter((k) => k.tokens)
          .map((k) => (
            <span
              key={k.key}
              title={`${k.label}: ${tokens(k.tokens)}`}
              className={cn("block min-w-0.5 bg-text", k.key === "messages" && "seg-striped")}
              style={{ flexGrow: k.tokens / whole, opacity: SHADES[k.key] ?? 0.5 }}
            />
          ))}
        {window && c.autocompact_buffer ? (
          <span
            title={`Auto-compact buffer: ${tokens(c.autocompact_buffer)}`}
            className="seg-buffer block min-w-0.5"
            style={{ flexGrow: c.autocompact_buffer / whole }}
          />
        ) : null}
        {window && c.free ? (
          <span
            title={`Free: ${tokens(c.free)}`}
            className="block bg-transparent"
            style={{ flexGrow: c.free / whole }}
          />
        ) : null}
      </div>
      <div className="flex flex-col gap-0.5">
        {c.categories.map((k) => (
          <Legend
            key={k.key}
            label={k.label}
            n={k.tokens}
            of={window || c.used}
            shade={SHADES[k.key] ?? 0.5}
            kind={k.key === "messages" ? "striped" : undefined}
            zero={!k.tokens}
          />
        ))}
        {window ? (
          <>
            {c.compaction && (
              <Legend label="Auto-compact buffer" n={c.autocompact_buffer || 0} of={window} kind="buffer" />
            )}
            <Legend label="Free space" n={c.free || 0} of={window} kind="free" />
          </>
        ) : null}
      </div>
      {!window ? (
        <Foot>Set "context_window" in config.json to see free space.</Foot>
      ) : !c.compaction ? (
        <Foot>Automatic compaction is off, so no buffer is kept.</Foot>
      ) : null}
      {c.last_request != null && (
        <Foot>The last request was {tokens(c.last_request)} tokens, as the provider counted it.</Foot>
      )}
      <div className="mt-2 flex flex-col border-t border-border">
        <PieceList title="MCP tools" items={c.mcp_tools} none="No MCP tools are offered as tools." />
        <PieceList title="Skills" items={c.skills} none="No skills loaded yet." />
        <PieceList title="Agents" items={c.custom_agents} none="No agents." />
      </div>
      <Foot>Sizes are estimates, at about four characters a token.</Foot>
    </>
  );
}
