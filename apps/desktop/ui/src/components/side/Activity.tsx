import { ChevronRight, Clock, Folder, FolderGit2, Hash } from "lucide-react";
import { useState, type ReactNode } from "react";
import { CopyButton, OpenFolderButton, Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { ago, baseName, parentDir, pct, tokens, when } from "@/lib/format";
import type { Activity as Report, Piece } from "@/lib/types";
import { useApp } from "@/store/app";

// The activity panel: the session's id and folders, the instruction files sent (AGENTS.md), the memory files and what
// this session changed in them, and how the context is spent. The backend works the report out (leeway_core::activity)
// when a session opens and after every turn, undo and compaction.

// Sections shown expanded; kept while the window is open.
const openParts = new Set(["session", "sources", "instructions", "memory", "context"]);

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
const Actions = ({ children }: { children: ReactNode }) => (
  <span className="inline-flex shrink-0 items-center [&_button]:opacity-55 group-hover/row:[&_button]:opacity-100 group-focus-within/row:[&_button]:opacity-100">
    {children}
  </span>
);

export function Activity() {
  const a = useApp((s) => s.activity);
  const worker = useApp((s) => s.worker);
  if (!a) return <div className="px-4 py-2"><Empty>{worker ? "Loading…" : "Open a session to see its instructions, memory and context."}</Empty></div>;
  return (
    <div className="pb-[18px] pt-1.5">
      {a.note && <Note>{a.note}</Note>}
      {!a.session_id && <Note>Nothing has been sent yet: this is what the first message will hold.</Note>}
      <Section id="session" title="Session">
        <SessionPart a={a} />
      </Section>
      <Section id="sources" title="Sources" count={a.source_dirs.length || null}>
        <Sources a={a} />
      </Section>
      <Section id="instructions" title="Instructions" count={a.instructions.length || null}>
        <Instructions a={a} />
      </Section>
      <Section id="memory" title="Memory" count={(a.memory.files || []).length || null}>
        <Memory a={a} />
      </Section>
      <Section id="context" title="Context">
        <Context a={a} />
      </Section>
    </div>
  );
}

const Note = ({ children }: { children: ReactNode }) => (
  <p className="mx-4 mb-1 mt-2 rounded-sm bg-surface px-2.5 py-2 text-[12.5px] text-text-2">{children}</p>
);

function Section({ id, title, count, children }: { id: string; title: string; count?: number | null; children: ReactNode }) {
  const [open, setOpen] = useState(openParts.has(id));
  return (
    <section className="border-b border-border">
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
        {count != null && <span className="rounded-full border border-border-strong px-[7px] text-[11px] font-semibold text-text-3">{count}</span>}
      </button>
      {open && <div className="flex flex-col gap-1.5 px-4 pb-3.5">{children}</div>}
    </section>
  );
}

// One line of the Session part: an icon that says what the value is (its name is the tooltip, and read out), the
// value cut to fit, and its actions.
function Kv({ icon, label, value, path, mono, muted, tip, actions }: {
  icon: ReactNode;
  label: string;
  value: string;
  path?: boolean;
  mono?: boolean;
  muted?: boolean;
  tip?: string;
  actions?: ReactNode;
}) {
  return (
    <div className="group/row flex min-h-[26px] min-w-0 items-center gap-2 rounded-sm pl-0.5 hover:bg-surface">
      <span className="inline-flex shrink-0 cursor-default text-text-3 [&_svg]:size-3.5" title={label}>
        {icon}
      </span>
      <span className="sr-only">{label}: </span>
      {path ? (
        <code className="tail-cut min-w-0 flex-1 font-code text-[11.5px]" title={`${label}: ${tip || value}`}>
          <bdi>{value}</bdi>
        </code>
      ) : (
        <span
          className={cn("min-w-0 flex-1 truncate text-[12.5px]", mono && "font-code text-[11.5px]", muted && "text-text-3")}
          title={`${label}: ${tip || value}`}
        >
          {value}
        </span>
      )}
      {actions && <Actions>{actions}</Actions>}
    </div>
  );
}

function SessionPart({ a }: { a: Report }) {
  const s = a.session || {};
  return (
    <div className="flex flex-col gap-px">
      {s.id ? (
        <Kv icon={<Hash />} label="Session ID" value={s.id} mono actions={<CopyButton value={s.id} what="session ID" />} />
      ) : (
        <Kv icon={<Hash />} label="Session ID" value="Given with the first message" muted />
      )}
      <Kv
        icon={<Folder />}
        label="Working folder"
        value={a.workdir}
        path
        actions={
          <>
            <OpenFolderButton path={a.workdir} />
            <CopyButton value={a.workdir} />
          </>
        }
      />
      {s.created ? <Kv icon={<Clock />} label="Started" value={ago(s.created)} tip={when(s.created)} /> : null}
    </div>
  );
}

function Sources({ a }: { a: Report }) {
  if (!a.source_dirs.length) return <Empty>No source folders. A project can add folders the agent reads besides its working folder.</Empty>;
  return (
    <div className="flex flex-col gap-px">
      {a.source_dirs.map((d) => (
        <Kv
          key={d}
          icon={<FolderGit2 />}
          label="Source folder"
          value={d}
          path
          actions={
            <>
              <OpenFolderButton path={d} />
              <CopyButton value={d} />
            </>
          }
        />
      ))}
    </div>
  );
}

// One line of a list: a name (cut to fit, its full text and `tip` on hover), a tag, a figure on the right and icon
// buttons after it. Paths are cut from the start, so the file's own name stays in view.
function Row({ name, tip, sub, tag, right, actions, path, mono }: {
  name: string;
  tip?: string;
  sub?: string;
  tag?: string | null;
  right?: string;
  actions?: ReactNode;
  path?: boolean;
  mono?: boolean;
}) {
  const title = tip ? `${name}\n${tip}` : name;
  return (
    <div className="group/row flex min-h-[26px] min-w-0 items-center gap-2 py-[3px]">
      {path ? (
        <span className="tail-cut min-w-0 flex-1 font-medium" title={title}>
          <bdi>{name}</bdi>
        </span>
      ) : (
        <span className={cn("min-w-0 flex-1 truncate font-medium", mono && "font-code text-[11.5px] font-normal")} title={title}>
          {name}
          {sub && <span className="ml-1.5 font-code text-[11px] font-normal text-text-3">{sub}</span>}
        </span>
      )}
      {tag && <Tag>{tag}</Tag>}
      {right != null && <Num className="ml-0">{right}</Num>}
      {actions && <Actions>{actions}</Actions>}
    </div>
  );
}

// A file that opens to show its text.
function FileBox({ head, text, gone }: { head: ReactNode; text?: string | null; gone?: boolean }) {
  const [open, setOpen] = useState(false);
  return (
    <div className={cn("rounded-sm border border-border bg-bg", gone && "[&_.font-medium]:text-text-3 [&_.font-medium]:line-through")}>
      {text != null ? (
        <div
          role="button"
          tabIndex={0}
          aria-expanded={open}
          onClick={() => setOpen(!open)}
          onKeyDown={(e) => {
            if ((e.key === "Enter" || e.key === " ") && e.target === e.currentTarget) {
              e.preventDefault();
              setOpen(!open);
            }
          }}
          className="cursor-pointer rounded-sm py-px pl-2.5 pr-1 hover:bg-surface"
        >
          {head}
        </div>
      ) : (
        <div className="py-1 pl-2.5 pr-1">{head}</div>
      )}
      {open && text != null && (
        <pre className="m-0 max-h-[260px] overflow-y-auto whitespace-pre-wrap border-t border-border p-2.5 font-code text-[11.5px] leading-normal text-text-2 [overflow-wrap:anywhere]">
          {text}
        </pre>
      )}
    </div>
  );
}

const stop = (n: ReactNode) => <span onClick={(e) => e.stopPropagation()} className="contents">{n}</span>;

function Instructions({ a }: { a: Report }) {
  if (!a.instructions.length)
    return <Empty>No AGENTS.md was sent. One in the working folder, a source folder or ~/.leeway gives the agent standing instructions.</Empty>;
  return (
    <>
      {a.instructions.map((f) => (
        <FileBox
          key={f.path}
          text={f.text}
          head={
            <Row
              name={baseName(f.path)}
              tip={`${f.path}\nAbout ${tokens(f.tokens)} tokens`}
              sub={baseName(parentDir(f.path))}
              tag={f.kind === "user" ? "yours" : "project"}
              right={tokens(f.tokens)}
              actions={stop(
                <>
                  <OpenFolderButton path={parentDir(f.path)} label="Open the folder it's in" />
                  <CopyButton value={f.path} />
                </>,
              )}
            />
          }
        />
      ))}
    </>
  );
}

const ACTIONS: Record<string, string> = { created: "new", updated: "changed", deleted: "removed" };

// A file inside the memory folder, as a full path.
function memoryPath(dir: string | null | undefined, rel: string) {
  if (!dir) return rel;
  const sep = /\\/.test(dir) && !/\//.test(dir) ? "\\" : "/";
  return `${dir.replace(/[\\/]+$/, "")}${sep}${String(rel).split("/").join(sep)}`;
}

// Every file in the memory folder, MEMORY.md first, with its size; a file the agent created or changed in this session
// is tagged, and one it removed is listed too. Open one to read it.
function Memory({ a }: { a: Report }) {
  const m = a.memory;
  if (!m.enabled) return <Empty>Memory is off. Remove "memory": false from config.json to turn it on.</Empty>;
  const changed = new Map(m.changes.map((c) => [c.path, c]));
  const files = m.files || [];
  const dir = m.dir || "~/.leeway/memory";
  return (
    <>
      {files.map((f) => {
        const c = changed.get(f.path);
        const full = memoryPath(m.dir, f.path);
        const tip = `${full}\nAbout ${tokens(f.tokens)} tokens${c ? `\n${c.action === "created" ? "Created" : "Changed"} in turn ${c.turn}` : ""}`;
        return (
          <FileBox
            key={f.path}
            text={f.text}
            head={
              <Row
                name={f.path}
                tip={tip}
                tag={c ? ACTIONS[c.action] || c.action : null}
                right={tokens(f.tokens)}
                path
                actions={stop(
                  <>
                    <OpenFolderButton path={parentDir(full)} label="Open the folder it's in" />
                    <CopyButton value={full} />
                  </>,
                )}
              />
            }
          />
        );
      })}
      {m.changes
        .filter((c) => c.action === "deleted")
        .map((c) => (
          <FileBox key={`gone-${c.path}`} gone head={<Row name={c.path} tip={`Removed in turn ${c.turn}`} tag="removed" path />} />
        ))}
      {!files.length && !m.changes.length && <Empty>No memory files yet. The agent keeps notes here that later sessions read.</Empty>}
      <div className="mt-1">
        <Kv
          icon={<Folder />}
          label="Memory folder"
          value={dir}
          path
          actions={
            m.dir ? (
              <>
                <OpenFolderButton path={m.dir} />
                <CopyButton value={m.dir} />
              </>
            ) : undefined
          }
        />
      </div>
      <Foot>{m.index ? "Its MEMORY.md was read at the start of this session." : "A MEMORY.md there is read at the start of each session."}</Foot>
    </>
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

function Legend({ label, n, of, shade, kind, zero }: { label: string; n: number; of: number; shade?: number; kind?: "striped" | "buffer" | "free"; zero?: boolean }) {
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
      {open && (
        <div className="pb-2 pl-[18px] pr-0.5">
          {!items.length && <Empty>{none}</Empty>}
          {[...items]
            .sort((x, y) => y.tokens - x.tokens)
            .map((i, k) => (
              <Row
                key={`${i.name}-${k}`}
                name={i.name}
                tip={i.detail}
                right={tokens(i.tokens)}
                mono
                actions={i.detail && /[\\/]/.test(i.detail) ? <CopyButton value={i.detail} /> : undefined}
              />
            ))}
        </div>
      )}
    </div>
  );
}

function Context({ a }: { a: Report }) {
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
      <div role="img" aria-label={label} className="mb-1.5 mt-1 flex h-2.5 gap-px overflow-hidden rounded-full bg-surface-2">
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
          <span title={`Auto-compact buffer: ${tokens(c.autocompact_buffer)}`} className="seg-buffer block min-w-0.5" style={{ flexGrow: c.autocompact_buffer / whole }} />
        ) : null}
        {window && c.free ? <span title={`Free: ${tokens(c.free)}`} className="block bg-transparent" style={{ flexGrow: c.free / whole }} /> : null}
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
            {c.compaction && <Legend label="Auto-compact buffer" n={c.autocompact_buffer || 0} of={window} kind="buffer" />}
            <Legend label="Free space" n={c.free || 0} of={window} kind="free" />
          </>
        ) : null}
      </div>
      {!window ? (
        <Foot>Set "context_window" in config.json to see free space.</Foot>
      ) : !c.compaction ? (
        <Foot>Automatic compaction is off, so no buffer is kept.</Foot>
      ) : null}
      {c.last_request != null && <Foot>The last request was {tokens(c.last_request)} tokens, as the provider counted it.</Foot>}
      <div className="mt-2 flex flex-col border-t border-border">
        <PieceList title="MCP tools" items={c.mcp_tools} none="No MCP tools are offered as tools." />
        <PieceList title="Memory files" items={c.memory_files} none="No AGENTS.md or MEMORY.md was sent." />
        <PieceList title="Skills" items={c.skills} none="No skills were listed." />
        <PieceList title="System tools" items={c.system_tools} none="No tools." />
        <PieceList title="Custom agents" items={c.custom_agents} none="Leeway has no custom agents yet." />
      </div>
      <Foot>Sizes are estimates, at about four characters a token.</Foot>
    </>
  );
}
