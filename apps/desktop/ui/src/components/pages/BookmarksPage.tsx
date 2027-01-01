import { ChevronRight, Copy, Trash2 } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { ago, copyText, plural } from "@/lib/format";
import { Markdown } from "@/lib/markdown";
import type { Bookmark } from "@/lib/types";
import { openBookmark, projectName, removeBookmark, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { PageHead, PageWrap, SearchBox } from "./common";

// Saved replies, newest first.
export function BookmarksPage() {
  const rows = useApp((s) => s.bookmarks);
  const loaded = useApp((s) => s.bookmarksLoaded);
  const projects = useApp((s) => s.projects);
  const spaces = useApp((s) => s.spaces);
  const [query, setQuery] = useState("");
  const q = query.trim().toLowerCase();
  const shown = rows.filter(
    (b) =>
      !q ||
      [
        b.text,
        b.message,
        b.title,
        b.space ? spaces.find((sp) => sp.id === b.space)?.name : b.project && projectName(b.project, projects),
      ].some((s) => (s || "").toLowerCase().includes(q)),
  );
  return (
    <PageWrap>
      <PageHead
        title="Bookmarks"
        sub={
          <p className="m-0 text-[12.5px] text-text-3">
            {loaded ? plural(rows.length, "saved reply", "saved replies") : ""}
          </p>
        }
      />
      <div className="flex flex-wrap items-center gap-2.5">
        <SearchBox value={query} onChange={setQuery} label="Search bookmarks" />
      </div>
      {loaded && (
        <div className="flex flex-col gap-3">
          {shown.length ? (
            shown.map((b) => <BookmarkCard key={b.id} b={b} />)
          ) : (
            <p className="m-0 p-1.5 text-text-3">
              {rows.length
                ? "No bookmarks match."
                : "No bookmarks yet. Bookmark a reply with the bookmark button under it."}
            </p>
          )}
        </div>
      )}
    </PageWrap>
  );
}

function BookmarkCard({ b }: { b: Bookmark }) {
  const projects = useApp((s) => s.projects);
  const spaces = useApp((s) => s.spaces);
  const body = useRef<HTMLDivElement>(null);
  const [long, setLong] = useState(false);
  const [open, setOpen] = useState(false);
  useLayoutEffect(() => {
    const el = body.current;
    if (el && !open) setLong(el.scrollHeight > el.clientHeight + 4);
  }, [b.text, open]);
  const meta = [
    b.space ? spaces.find((sp) => sp.id === b.space)?.name : b.project ? projectName(b.project, projects) : null,
    `saved ${ago(b.created)}`,
  ]
    .filter(Boolean)
    .join("  ·  ");
  return (
    <article className="flex min-w-0 flex-col gap-2 rounded-md border border-border bg-bg px-3.5 py-3">
      <div className="flex min-w-0 items-center gap-1">
        <div className="flex min-w-0 flex-1 flex-col gap-px">
          <span className="truncate text-[14px] font-semibold">
            {b.exists
              ? b.title || b.session_id
              : b.waiting_for
                ? `Shows when ${b.waiting_for} connects`
                : "A removed session"}
          </span>
          <span className="text-[12px] text-text-3">{meta}</span>
        </div>
        <Tip
          label={
            b.exists
              ? "Open the session at this reply"
              : b.waiting_for
                ? `${b.waiting_for} isn't connected`
                : "The session was removed"
          }
        >
          <span>
            <Button variant="ghost" className="gap-1" disabled={!b.exists} onClick={() => void openBookmark(b)}>
              <ChevronRight />
              Open
            </Button>
          </span>
        </Tip>
        <Tip label="Copy the reply">
          <Button
            variant="ghost"
            size="icon"
            aria-label="Copy the reply"
            onClick={() => void copyText(b.text).then(() => toast("Copied the reply as Markdown.", 2000))}
          >
            <Copy />
          </Button>
        </Tip>
        <Tip label="Remove the bookmark">
          <Button
            variant="ghost"
            size="icon"
            aria-label="Remove the bookmark"
            onClick={() => void removeBookmark(b.id).catch(() => {})}
          >
            <Trash2 />
          </Button>
        </Tip>
      </div>
      {b.message && (
        <p className="m-0 truncate text-[13px] text-text-2">
          <span className="font-semibold text-text-3">You </span> {b.message}
        </p>
      )}
      <div
        ref={body}
        className={cn(
          "overflow-hidden font-chat text-chat [overflow-wrap:break-word]",
          !open && "max-h-[9.5em]",
          long && !open && "fade-out",
        )}
      >
        <Markdown text={b.text} />
      </div>
      {long && (
        <Button variant="ghost" size="sm" className="-ml-1.5 self-start px-1.5 py-[3px]" onClick={() => setOpen(!open)}>
          {open ? "Show less" : "Show all"}
        </Button>
      )}
    </article>
  );
}
