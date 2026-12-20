import {
  Bookmark,
  BookmarkCheck,
  ChevronDown,
  Copy,
  FileText,
  Gauge,
  GitFork,
  MessagesSquare,
  PencilLine,
  Type,
} from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { Dialog } from "@/components/ui/dialog";
import { Menu, MenuContent, MenuItem, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { ago, copyText, markdownToText, ms, plural, replyKey } from "@/lib/format";
import type { HookRun, HookStats as Stats } from "@/lib/types";
import { bookmarkId, call, forkAt, toggleBookmark, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { useScoped, useSideScope } from "./scope";

const btn =
  "inline-flex items-center justify-center rounded-sm p-[5px] text-text-3 hover:bg-surface-2 hover:text-text [&_svg]:size-4";

function Act({
  label,
  onClick,
  on,
  pressed,
  expanded,
  children,
  className,
}: {
  label: string;
  onClick: () => void;
  on?: boolean;
  pressed?: boolean;
  expanded?: boolean;
  children: ReactNode;
  className?: string;
}) {
  return (
    <Tip label={label}>
      <button
        type="button"
        aria-label={label}
        aria-pressed={pressed}
        aria-expanded={expanded}
        onClick={(e) => {
          e.stopPropagation();
          onClick();
        }}
        className={cn(btn, (on || pressed) && "text-text", on && "bg-surface-2", className)}
      >
        {children}
      </button>
    </Tip>
  );
}

// Under each of the person's messages, shown on hover: copy it, or fork the session just before it to send it again,
// changed (the original session keeps the message and everything after it). Hidden while a turn runs.
export function MessageActions({ text, onEdit }: { text: string; onEdit: () => void }) {
  const busy = useScoped(
    (c) => c.busy,
    (s) => s.busy,
  );
  const saved = useScoped(
    () => true,
    (s) => !!s.sessionId,
  );
  if (busy || !saved) return null;
  return (
    <div
      role="toolbar"
      aria-label="Message actions"
      className="-mr-[5px] mt-1 flex items-center gap-0.5 font-ui text-text-3 opacity-0 transition-opacity focus-within:opacity-100 group-hover/m:opacity-100"
    >
      <Act label="Copy the message" onClick={() => void copyText(text).then(() => toast("Copied the message.", 2000))}>
        <Copy />
      </Act>
      <Act label="Edit the message" onClick={onEdit}>
        <PencilLine />
      </Act>
    </div>
  );
}

// Under the last reply of each finished turn: copy it, see the turn's hook stats (in a dialog), fork the session
// there, bookmark it.
export function ReplyActions({ text, turn, message }: { text: string; turn: number; message: string }) {
  const side = useSideScope();
  const sessionId = useScoped(
    (c) => c.sessionId,
    (s) => s.sessionId,
  );
  const marked = !!bookmarkId(
    useApp((s) => s.bookmarks),
    sessionId,
    replyKey(text),
  );
  const [stats, setStats] = useState(false);
  const done = (what: string) => toast(what, 2000);
  return (
    <>
      <div
        role="toolbar"
        aria-label="Reply actions"
        className="-ml-[7px] mt-1.5 flex items-center gap-0.5 font-ui text-text-3"
      >
        <span className="inline-flex">
          <Act
            label="Copy the reply (Markdown)"
            onClick={() => void copyText(text).then(() => done("Copied the reply as Markdown."))}
          >
            <Copy />
          </Act>
          <Menu>
            <Tip label="More ways to copy">
              <MenuTrigger asChild>
                <button
                  type="button"
                  aria-label="More ways to copy"
                  className={cn(btn, "-ml-0.5 px-0.5 [&_svg]:size-[11px]")}
                >
                  <ChevronDown />
                </button>
              </MenuTrigger>
            </Tip>
            <MenuContent align="start">
              <MenuItem onSelect={() => void copyText(text).then(() => done("Copied the reply as Markdown."))}>
                <FileText />
                Copy as Markdown
              </MenuItem>
              <MenuItem
                onSelect={() => void copyText(markdownToText(text)).then(() => done("Copied the reply as plain text."))}
              >
                <Type />
                Copy as plain text
              </MenuItem>
              <MenuItem
                disabled={!message}
                onSelect={() =>
                  void copyText(`You:\n${message}\n\nAgent:\n${text}`).then(() =>
                    done("Copied your message and the reply."),
                  )
                }
              >
                <MessagesSquare />
                Copy message and reply
              </MenuItem>
            </MenuContent>
          </Menu>
        </span>
        <Act label="Hook stats for this turn" on={stats} onClick={() => setStats(true)}>
          <Gauge />
        </Act>
        <Act
          label="Fork the session from here"
          onClick={() =>
            void forkAt(text, turn, side ? { session: side.sessionId, busy: side.busy } : undefined).catch(() => {})
          }
        >
          <GitFork />
        </Act>
        <Act
          label={marked ? "Remove the bookmark" : "Bookmark this reply"}
          pressed={marked}
          onClick={() => void toggleBookmark(text, turn, message, sessionId).catch(() => {})}
        >
          {marked ? <BookmarkCheck /> : <Bookmark />}
        </Act>
      </div>
      <Dialog
        open={stats && !!sessionId}
        onClose={() => setStats(false)}
        title="Hooks in this turn"
        className="w-[min(680px,calc(100vw-32px))]"
      >
        {stats && sessionId && <HookStats sessionId={sessionId} text={text} />}
      </Dialog>
    </>
  );
}

const EVENT_NAMES: Record<string, string> = {
  on_session_start: "session start",
  on_user_prompt: "your message",
  pre_tool: "before a tool",
  post_tool: "after a tool",
  post_turn: "after a model call",
  on_session_end: "session end",
};

const OUTCOMES: Record<string, string> = {
  ok: "OK",
  blocked: "Blocked",
  failed: "Failed",
  timeout: "Timed out",
  cancelled: "Cancelled",
};

function HookRuns({ runs }: { runs: HookRun[] }) {
  return (
    <table className="mt-1 w-full table-fixed border-collapse [&_td]:border-b [&_td]:border-border [&_td]:py-1 [&_td]:pr-2.5 [&_td]:align-top [&_th]:border-b [&_th]:border-border [&_th]:py-1 [&_th]:pr-2.5 [&_th]:text-left [&_th]:text-[11.5px] [&_th]:font-[550] [&_th]:text-text-3 [&_tr:last-child_td]:border-b-0">
      <colgroup>
        <col className="w-[34%]" />
        <col />
        <col className="w-[64px]" />
        <col className="w-[64px]" />
        <col className="w-[76px]" />
      </colgroup>
      <thead>
        <tr>
          {["Event", "Command", "Exit", "Time", "Result"].map((h) => (
            <th key={h}>{h}</th>
          ))}
        </tr>
      </thead>
      <tbody>
        {runs.map((run, i) => (
          <tr key={i}>
            <td className="break-words">
              {run.subject ? `${run.event}:${run.subject}` : run.event}
              <div className="text-text-3">{run.background ? `${run.source}, in the background` : run.source}</div>
            </td>
            <td className="break-all font-mono text-[11.5px]">
              {run.command}
              {run.outcome !== "ok" && run.stderr ? (
                <div className="font-ui text-text-3 [word-break:normal] [overflow-wrap:anywhere]">
                  {run.stderr.split("\n")[0]}
                </div>
              ) : null}
            </td>
            <td className="text-right tabular-nums">{run.exit_code ?? "–"}</td>
            <td className="text-right tabular-nums">{ms(run.duration_ms)}</td>
            <td className={run.outcome === "ok" ? "text-text-3" : "font-[550]"}>
              {OUTCOMES[run.outcome] || run.outcome}
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function HookStats({ sessionId, text }: { sessionId: string; text: string }) {
  const [r, setR] = useState<Stats | null>(null);
  useEffect(() => {
    let live = true;
    call<Stats>("hook_stats", { session_id: sessionId, reply_key: replyKey(text) }).then(
      (v) => live && setR(v),
      () => live && setR({ found: false, rows: [] }),
    );
    return () => {
      live = false;
    };
  }, [sessionId, text]);
  const total = r?.rows.reduce((n, row) => n + row.total_ms, 0) || 0;
  const runs = r?.rows.reduce((n, row) => n + row.runs, 0) || 0;
  return (
    <div className="flex flex-col gap-2 font-ui text-[12.5px]">
      {!r ? (
        <p className="m-0 text-text-3">Loading hook stats…</p>
      ) : (
        <>
          {r.recorded ? <span className="text-text-3">{ago(r.recorded)}</span> : null}
          {!r.found ? (
            <p className="m-0 text-text-3">
              No hook stats were kept for this reply. Leeway keeps them for turns from this version on.
            </p>
          ) : !r.rows.length ? (
            <p className="m-0 text-text-3">No hooks ran in this turn.</p>
          ) : (
            <>
              <table className="w-full border-collapse [&_td]:border-b [&_td]:border-border [&_td]:py-1 [&_td]:pr-2.5 [&_td]:whitespace-nowrap [&_th]:border-b [&_th]:border-border [&_th]:py-1 [&_th]:pr-2.5 [&_th]:text-left [&_th]:text-[11.5px] [&_th]:font-[550] [&_th]:text-text-3 [&_tr:last-child_td]:border-b-0">
                <thead>
                  <tr>
                    {["Hook", "When", "Runs", "Time", "Longest", "Blocked"].map((h) => (
                      <th key={h}>{h}</th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {r.rows.map((row, i) => (
                    <tr key={i}>
                      <td className="!whitespace-normal">{row.hook}</td>
                      <td>{EVENT_NAMES[row.event] || row.event}</td>
                      <td className="text-right tabular-nums">{row.runs}</td>
                      <td className="text-right tabular-nums">{ms(row.total_ms)}</td>
                      <td className="text-right tabular-nums">{ms(row.max_ms)}</td>
                      <td className="text-right tabular-nums">{row.blocked ? row.blocked : "–"}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
              <p className="m-0 text-text-3">
                {plural(runs, "run", "runs")}, {ms(total)} in all.
              </p>
              {r.runs?.length ? <HookRuns runs={r.runs} /> : null}
            </>
          )}
        </>
      )}
    </div>
  );
}
