// One review thread under the lines it is about, and the box comments are written in. A diff view places these; see
// store/review.ts and docs/review-comments.md.

import { Check, ChevronRight, Pencil, RotateCcw, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { Reveal } from "@/components/ui/reveal";
import { cn } from "@/lib/cn";
import { ago, plural } from "@/lib/format";
import { Markdown } from "@/lib/markdown";
import { shortcutLabel } from "@/lib/shortcuts";
import { IS_MAC } from "@/lib/transport";
import {
  deleteComment,
  editComment,
  hasUnsent,
  replyTo,
  resolveThread,
  type Placed,
  type ReviewComment,
} from "@/store/review";

// A text box for a comment: Ctrl/Cmd+Enter saves, Escape cancels. It grows with its text.
export function CommentBox({
  initial = "",
  placeholder,
  submitLabel,
  onSubmit,
  onCancel,
  autoFocus = true,
}: {
  initial?: string;
  placeholder: string;
  submitLabel: string;
  onSubmit: (body: string) => Promise<unknown> | undefined;
  onCancel: () => void;
  autoFocus?: boolean;
}) {
  const [text, setText] = useState(initial);
  const [busy, setBusy] = useState(false);
  const ref = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 240)}px`;
  }, [text]);
  const submit = async () => {
    if (!text.trim() || busy) return;
    setBusy(true);
    try {
      await onSubmit(text);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="flex flex-col gap-1.5">
      <textarea
        ref={ref}
        rows={2}
        autoFocus={autoFocus}
        value={text}
        placeholder={placeholder}
        aria-label={placeholder}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
            e.preventDefault();
            void submit();
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            onCancel();
          }
        }}
        className="field min-h-[52px] resize-none py-1.5 font-ui text-[12.5px] leading-normal"
      />
      <div className="flex items-center justify-end gap-1.5">
        <span className="mr-auto text-[11px] text-text-3">
          Markdown. {shortcutLabel("commentSave", IS_MAC)} to save.
        </span>
        <Button size="sm" variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
        <Button size="sm" variant="primary" disabled={!text.trim() || busy} onClick={() => void submit()}>
          {submitLabel}
        </Button>
      </div>
    </div>
  );
}

const who = (c: ReviewComment) => (c.author === "user" ? "You" : "Agent");

function CommentRow({ threadId, c }: { threadId: string; c: ReviewComment }) {
  const [editing, setEditing] = useState(false);
  const mine = c.author === "user";
  return (
    <div className="group/comment flex flex-col gap-0.5">
      <div className="flex min-w-0 items-center gap-1.5 text-[11.5px]">
        <span className={cn("font-semibold", mine ? "text-text" : "text-text-2")}>{who(c)}</span>
        <span className="text-text-3" title={new Date(c.created * 1000).toLocaleString()}>
          {ago(c.created)}
          {c.edited ? " · edited" : ""}
        </span>
        {mine && !editing && (
          <span className="ml-auto inline-flex opacity-0 transition-opacity group-hover/comment:opacity-100 group-focus-within/comment:opacity-100">
            <Tip label="Edit">
              <Button variant="ghost" size="act" aria-label="Edit the comment" onClick={() => setEditing(true)}>
                <Pencil />
              </Button>
            </Tip>
            <Tip label="Delete">
              <Button
                variant="ghost"
                size="act"
                aria-label="Delete the comment"
                onClick={() => void deleteComment(threadId, c.id)}
              >
                <Trash2 />
              </Button>
            </Tip>
          </span>
        )}
      </div>
      {editing ? (
        <CommentBox
          initial={c.body}
          placeholder="Edit the comment"
          submitLabel="Save"
          onCancel={() => setEditing(false)}
          onSubmit={async (body) => {
            if (await editComment(threadId, c.id, body)) setEditing(false);
          }}
        />
      ) : (
        <div className="min-w-0 text-[12.5px] leading-normal [overflow-wrap:anywhere]">
          <Markdown text={c.body} />
        </div>
      )}
    </div>
  );
}

// A thread: its comments, a reply box and Resolve. A resolved thread folds to one line until opened.
export function Thread({ p, className }: { p: Placed; className?: string }) {
  const t = p.thread;
  const resolved = t.status === "resolved";
  const [open, setOpen] = useState(!resolved);
  const [replying, setReplying] = useState(false);
  useEffect(() => setOpen(!resolved), [resolved]);
  const by = t.resolved?.by === "agent" ? "the agent" : "you";
  return (
    <div
      className={cn(
        "flex min-w-0 flex-col gap-2 rounded-sm border border-border bg-bg px-2.5 py-2 font-ui",
        resolved && "bg-surface",
        className,
      )}
      data-thread={t.id}
    >
      {resolved && (
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
          className="flex items-center gap-1 text-left text-[11.5px] text-text-3 hover:text-text-2"
        >
          <ChevronRight className={cn("size-3.5 transition-transform", open && "rotate-90")} />
          Resolved by {by} · {plural(t.comments.length, "comment", "comments")}
        </button>
      )}
      {/* Under the folded line, -mt-2 and pt-2 move the gap above inside, so it closes with the fold. */}
      <Reveal open={open} className={cn("flex flex-col gap-2", resolved && "-mt-2 pt-2")}>
        {p.place.state === "moved" && (
          <div className="text-[11px] text-text-3">Moved here from line {t.anchor.start}</div>
        )}
        {t.comments.map((c) => (
          <CommentRow key={c.id} threadId={t.id} c={c} />
        ))}
        {replying ? (
          <CommentBox
            placeholder="Reply"
            submitLabel="Reply"
            onCancel={() => setReplying(false)}
            onSubmit={async (body) => {
              if (await replyTo(t.id, body)) setReplying(false);
            }}
          />
        ) : (
          <div className="flex items-center gap-1.5">
            <Button size="sm" variant="outline" onClick={() => setReplying(true)}>
              Reply
            </Button>
            {resolved ? (
              <Button size="sm" variant="ghost" onClick={() => void resolveThread(t.id, false)}>
                <RotateCcw />
                Reopen
              </Button>
            ) : (
              <Button size="sm" variant="ghost" onClick={() => void resolveThread(t.id, true)}>
                <Check />
                Resolve
              </Button>
            )}
            {hasUnsent(t) && <span className="ml-auto text-[11px] text-text-3">Not sent to the agent yet</span>}
          </div>
        )}
      </Reveal>
    </div>
  );
}

// An outdated thread, with the code it was written on, for lists apart from the diff.
export function OutdatedThread({ p }: { p: Placed }) {
  const a = p.thread.anchor;
  const where = a.start === a.end ? `line ${a.start}` : `lines ${a.start}–${a.end}`;
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <div className="text-[11.5px] text-text-3">
        <span className="font-code text-text-2">{a.path}</span>, {where} ({a.side}): these lines have changed since
      </div>
      <pre className="m-0 max-h-24 overflow-auto rounded-sm bg-surface px-2 py-1 font-code text-[11px] leading-normal text-text-2">
        {a.lines.join("\n")}
      </pre>
      <Thread p={p} />
    </div>
  );
}
