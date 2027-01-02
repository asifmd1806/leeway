import { File, Folder, Sparkles, SquareSlash } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { cn } from "@/lib/cn";
import { invoke } from "@/lib/transport";
import type { Mention, SlashCommand } from "@/lib/types";
import { useApp } from "@/store/app";

// The message box's two menus. Typing `/` at the start of the message lists Leeway's own commands (undo, compact),
// then the session's skills and plugin commands; typing `@` lists the files and folders of the session's folders.
// Both filter as you type. Arrows move, Enter or Tab picks, Escape closes until the word changes.

// What the caret is in: the `/name` that starts the message, or an `@word`. `start` and `end` are the word's bounds
// in the text, so picking replaces the whole word wherever the caret is in it.
export interface Trigger {
  kind: "slash" | "at";
  start: number;
  end: number;
  query: string;
}

export function triggerAt(text: string, caret: number): Trigger | null {
  if (text.startsWith("/")) {
    const space = text.search(/\s/);
    const end = space < 0 ? text.length : space;
    if (caret >= 1 && caret <= end) return { kind: "slash", start: 0, end, query: text.slice(1, caret) };
  }
  let at = caret - 1;
  while (at >= 0 && !/\s/.test(text[at]) && text[at] !== "@") at--;
  if (at < 0 || text[at] !== "@" || (at > 0 && !/\s/.test(text[at - 1]))) return null;
  let end = caret;
  while (end < text.length && !/\s/.test(text[end])) end++;
  return { kind: "at", start: at, end, query: text.slice(at + 1, caret) };
}

// How well a command matches what was typed after `/`: its name first (from the start best), then its description.
function rank(c: SlashCommand, q: string): number {
  if (!q) return 1;
  const name = c.name.toLowerCase();
  if (name.startsWith(q)) return 6;
  if (name.split(/[:\-_ ]/).some((w) => w.startsWith(q))) return 5;
  if (name.includes(q)) return 4;
  let i = 0;
  for (const ch of name) if (ch === q[i]) i++;
  if (i === q.length) return 3;
  if (c.description.toLowerCase().includes(q)) return 2;
  return 0;
}

type Row = { key: string; kind: "slash"; cmd: SlashCommand } | { key: string; kind: "at"; m: Mention };

export interface Suggest {
  open: boolean;
  rows: Row[];
  active: number;
  setActive: (i: number) => void;
  // The key, handled when a menu is open; true when it was used.
  onKey: (e: React.KeyboardEvent<HTMLTextAreaElement>) => boolean;
  // The caret moved or the text changed.
  onCaret: (caret: number) => void;
  pick: (i: number) => void;
  // Puts `text` in the box with the caret at `caret`, so a menu opens if the caret is in a `/` or `@` word.
  put: (text: string, caret: number) => void;
  trigger: Trigger | null;
  loading: boolean;
  roots: string[];
}

// The menus' state for the message box `ref`, whose text is `draft`. `replace` puts new text in the box; the caret
// then goes after what was picked.
export function useSuggest(
  ref: React.RefObject<HTMLTextAreaElement | null>,
  draft: string,
  replace: (text: string) => void,
): Suggest {
  const worker = useApp((s) => s.worker);
  const spaceRevision = useApp((s) => {
    const space = s.spaces.find((p) => p.id === s.spaceId);
    return space ? JSON.stringify([space.id, space.resource_version, space.skills, space.plugins]) : "";
  });
  const commandKey = JSON.stringify([worker, spaceRevision]);
  const [caret, setCaret] = useState(0);
  const [active, setActive] = useState(0);
  const [closed, setClosed] = useState<string | null>(null); // the word Escape closed the menu on
  const [commands, setCommands] = useState<{ key: string; at: number; list: SlashCommand[] } | null>(null);
  const [files, setFiles] = useState<{ query: string; list: Mention[]; roots: string[] } | null>(null);
  const [loading, setLoading] = useState(false);
  const seq = useRef(0);
  const commandsSeq = useRef(0);
  const place = useRef<number | null>(null); // where the caret goes once a pick is in the box

  const trigger = useMemo(() => triggerAt(draft, Math.min(caret, draft.length)), [draft, caret]);
  const wordKey = trigger ? `${trigger.kind}:${trigger.start}` : null;
  const open = !!trigger && !!worker && closed !== wordKey;

  useEffect(() => {
    if (closed && closed !== wordKey) setClosed(null);
  }, [closed, wordKey]);

  // The slash menu's list, per session, read again when the menu opens after a while (a plugin may have come).
  const loadCommands = useCallback(() => {
    if (!worker) return;
    const n = ++commandsSeq.current;
    invoke<SlashCommand[]>("slash_commands")
      .then((list) => { if (n === commandsSeq.current) setCommands({ key: commandKey, at: Date.now(), list }); })
      .catch(() => { if (n === commandsSeq.current) setCommands({ key: commandKey, at: Date.now(), list: [] }); });
  }, [worker, commandKey]);
  useEffect(() => {
    setCommands(null);
    loadCommands();
    return () => { commandsSeq.current += 1; };
  }, [loadCommands]);
  useEffect(() => { setFiles(null); }, [worker]);
  const slashOpen = open && trigger?.kind === "slash";
  useEffect(() => {
    if (slashOpen && commands && Date.now() - commands.at > 15000) loadCommands();
  }, [slashOpen]);

  // The @ menu asks the backend as you type, a moment after the last key; an older answer never replaces a newer one.
  const atQuery = open && trigger?.kind === "at" ? trigger.query : null;
  useEffect(() => {
    if (atQuery === null) return;
    const n = ++seq.current;
    setLoading(true);
    const t = setTimeout(() => {
      invoke<{ found: Mention[]; roots: { name: string }[] }>("files", { action: "mention", args: { query: atQuery } })
        .then((r) => {
          if (n === seq.current) setFiles({ query: atQuery, list: r.found, roots: r.roots.map((x) => x.name) });
        })
        .catch(() => {
          if (n === seq.current) setFiles({ query: atQuery, list: [], roots: [] });
        })
        .finally(() => {
          if (n === seq.current) setLoading(false);
        });
    }, 70);
    return () => clearTimeout(t);
  }, [atQuery]);

  const rows: Row[] = useMemo(() => {
    if (!open || !trigger) return [];
    if (trigger.kind === "slash") {
      const q = trigger.query.toLowerCase();
      const list = commands?.key === commandKey ? commands.list : [];
      return list
        .map((cmd, i) => ({ cmd, i, r: rank(cmd, q) }))
        .filter((x) => x.r > 0)
        .sort((a, b) => b.r - a.r || a.i - b.i)
        .slice(0, 60)
        .map(({ cmd }) => ({ key: `/${cmd.name}`, kind: "slash" as const, cmd }));
    }
    return (files?.list || []).map((m) => ({ key: `${m.root}:${m.path}`, kind: "at" as const, m }));
  }, [open, trigger, commands, commandKey, files]);

  // A new list starts at its first row.
  const listKey = rows.map((r) => r.key).join("\n");
  useEffect(() => setActive(0), [listKey]);

  const pick = (i: number) => {
    const row = rows[i];
    if (!row || !trigger) return;
    const before = draft.slice(0, trigger.start);
    let after = draft.slice(trigger.end);
    let word: string;
    if (row.kind === "slash") {
      word = `/${row.cmd.name}`;
    } else {
      word = `@${row.m.insert}`;
    }
    // A folder keeps the menu open on what's inside it; anything else ends the word with a space.
    const keepGoing = row.kind === "at" && row.m.kind === "dir";
    if (!keepGoing && !/^\s/.test(after)) after = ` ${after}`;
    const next = before + word + after;
    const at = before.length + word.length + (keepGoing ? 0 : 1);
    place.current = at;
    replace(next);
  };

  const onKey = (e: React.KeyboardEvent<HTMLTextAreaElement>): boolean => {
    if (!open || e.nativeEvent.isComposing) return false;
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      setClosed(wordKey);
      return true;
    }
    if (!rows.length) return false;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const d = e.key === "ArrowDown" ? 1 : -1;
      setActive((a) => (a + d + rows.length) % rows.length);
      return true;
    }
    if ((e.key === "Enter" && !e.shiftKey) || (e.key === "Tab" && !e.shiftKey)) {
      e.preventDefault();
      pick(active);
      return true;
    }
    return false;
  };

  const put = (text: string, at: number) => {
    place.current = at;
    setClosed(null);
    if (text === draft) {
      const t = ref.current;
      t?.focus();
      t?.setSelectionRange(at, at);
      setCaret(at);
      place.current = null;
    } else replace(text);
  };

  // Typing moves the caret too; select, click and keys that only move it are caught by onSelect.
  const onCaret = (c: number) => setCaret(c);

  useLayoutEffect(() => {
    const t = ref.current;
    if (!t) return;
    if (place.current !== null) {
      t.focus();
      t.setSelectionRange(place.current, place.current);
      setCaret(place.current);
      place.current = null;
    } else if (document.activeElement === t) {
      setCaret(t.selectionStart ?? draft.length);
    }
  }, [draft, ref]);

  return {
    open,
    rows,
    active,
    setActive,
    onKey,
    onCaret,
    pick,
    put,
    trigger,
    loading: trigger?.kind === "at" && (loading || files === null),
    roots: files?.roots || [],
  };
}

// Where a row comes from, shown on its right; Leeway's own commands show nothing there.
const KIND: Record<SlashCommand["kind"], string> = {
  command: "",
  builtin: "Built-in skill",
  yours: "Your skill",
  workbench: "Workbench",
  plugin: "Plugin",
  project: "This project",
  other: "Skill",
};

// The menu above the message box.
export function SuggestList({ s }: { s: Suggest }) {
  const list = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    list.current?.querySelector<HTMLElement>(`[data-index="${s.active}"]`)?.scrollIntoView({ block: "nearest" });
  }, [s.active, s.rows]);
  if (!s.open || !s.trigger) return null;
  const slash = s.trigger.kind === "slash";
  const empty = !s.rows.length;
  if (empty && !slash && s.loading) return <Panel>{<Note>Looking for files…</Note>}</Panel>;
  return (
    <Panel>
      <div className="px-2.5 pb-1 pt-1.5 text-[11px] font-semibold uppercase tracking-[.04em] text-text-3">
        {slash
          ? "Commands and skills"
          : s.roots.length > 1
            ? "Files in this session's folders"
            : "Files in the working folder"}
      </div>
      {empty ? (
        <Note>{slash ? `No command or skill matches /${s.trigger.query}` : `No file matches ${s.trigger.query}`}</Note>
      ) : (
        <div
          ref={list}
          role="listbox"
          id="composer-suggest"
          aria-label={slash ? "Commands and skills" : "Files"}
          className="overflow-y-auto"
        >
          {s.rows.map((r, i) => (
            <div
              key={r.key}
              id={`composer-suggest-${i}`}
              role="option"
              aria-selected={i === s.active}
              data-index={i}
              className={cn(
                "flex cursor-pointer select-none items-center gap-2.5 rounded-sm px-2.5 py-[6px] [&_svg]:size-3.5 [&_svg]:shrink-0",
                i === s.active && "bg-surface-2",
              )}
              onMouseDown={(e) => {
                e.preventDefault();
                s.pick(i);
              }}
              onMouseMove={() => i !== s.active && s.setActive(i)}
            >
              {r.kind === "slash" ? (
                <SlashRow c={r.cmd} />
              ) : (
                <FileRow m={r.m} root={s.roots.length > 1 ? s.roots[r.m.root] : null} />
              )}
            </div>
          ))}
        </div>
      )}
      <div className="mt-1 border-t border-border px-2.5 pt-1.5 text-[11px] text-text-3">
        ↑↓ to move, Enter or Tab to pick, Esc to close
      </div>
    </Panel>
  );
}

function SlashRow({ c }: { c: SlashCommand }) {
  return (
    <>
      <span className="text-text-3">{c.kind === "command" ? <SquareSlash /> : <Sparkles />}</span>
      <span className="shrink-0 font-mono text-[12.5px] font-medium text-text">/{c.name}</span>
      <span className="min-w-0 flex-1 truncate text-[12.5px] text-text-3">{c.description}</span>
      {c.kind !== "command" && (
        <span className="ml-2 shrink-0 text-[11px] text-text-3">
          {c.from ? `${KIND[c.kind]} · ${c.from}` : KIND[c.kind]}
        </span>
      )}
    </>
  );
}

function FileRow({ m, root }: { m: Mention; root: string | null }) {
  const trimmed = m.path.replace(/\/$/, "");
  const cut = trimmed.lastIndexOf("/");
  const name = trimmed.slice(cut + 1) + (m.kind === "dir" ? "/" : "");
  const dir = cut >= 0 ? trimmed.slice(0, cut + 1) : "";
  return (
    <>
      <span className="text-text-3">{m.kind === "dir" ? <Folder /> : <File />}</span>
      <span className="shrink-0 font-mono text-[12.5px] text-text">{name}</span>
      <span className="min-w-0 flex-1 truncate font-mono text-[12px] text-text-3" dir="rtl">
        <bdi>{dir}</bdi>
      </span>
      {root && <span className="ml-2 shrink-0 text-[11px] text-text-3">{root}</span>}
    </>
  );
}

const Panel = ({ children }: { children: React.ReactNode }) => (
  <div className="enter absolute inset-x-0 bottom-full z-30 mb-2 flex max-h-[min(340px,45vh)] flex-col rounded-[12px] border border-border-strong bg-bg p-[5px] text-[13px] shadow-pop">
    {children}
  </div>
);

const Note = ({ children }: { children: React.ReactNode }) => (
  <div className="px-2.5 py-2 text-[12.5px] text-text-3">{children}</div>
);
