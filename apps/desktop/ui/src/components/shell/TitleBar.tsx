import { Activity, Archive, ArchiveRestore, BookmarkCheck, Bookmark as BookmarkIcon, Copy, Ellipsis, Minus, PanelRight, Pencil, Pin, PinOff, Square, Trash2, X } from "lucide-react";
import { DropdownMenu } from "radix-ui";
import { useEffect, useRef, useState } from "react";
import { Mark } from "@/components/shell/Mark";
import { Button } from "@/components/ui/button";
import { Menu, MenuCheck, MenuContent, MenuHeading, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { DETAILS, sessionOf } from "@/lib/appearance";
import { cn } from "@/lib/cn";
import { ago, cap, markdownToText } from "@/lib/format";
import { IS_MAC, appWindow, type AppWindow } from "@/lib/transport";
import { useWb } from "@/store/workbench";
import {
  chooseSessionView,
  deleteOpenSession,
  loadBookmarks,
  openBookmark,
  rename,
  toggleActivity,
  toggleArchive,
  togglePin,
  toggleWorkbench,
  useApp,
  useDetail,
} from "@/store/app";

const mod = /Mac|iPhone|iPad/.test(navigator.platform) ? "⌘" : "Ctrl+";

// The window's own title bar, in place of the system's: the open session's title with its ⋯ menu (rename, pin,
// transcript view, archive, delete), the buttons for the two panels on the right, and, on Windows and Linux, the
// window's minimise, maximise and close buttons. The empty parts of the bar move the window and a double-click
// maximises it. On a Mac the system's traffic lights sit over the bar's left end. The web app has no window, so the
// same bar is the top of its page.
export function TitleBar() {
  const worker = useApp((s) => s.worker);
  const title = useApp((s) => s.title);
  const pinned = useApp((s) => s.pinned);
  const renaming = useApp((s) => s.renaming);
  const page = useApp((s) => s.page);
  const win = appWindow();
  const session = worker && !page;
  return (
    <header
      data-tauri-drag-region="deep"
      className={cn(
        "flex h-11 shrink-0 select-none items-center gap-2 border-b border-border bg-side pr-1.5",
        win && IS_MAC ? "pl-[84px]" : "pl-3",
        !win && "pr-3",
      )}
    >
      <Mark />
      <div className="flex min-w-0 flex-1 items-center gap-1">
        {session ? (
          <>
            {pinned ? <Pin aria-label="Pinned" className="size-[13px] shrink-0 text-text-3" /> : null}
            {renaming ? (
              <TitleEdit initial={title || ""} />
            ) : (
              <h1 className="m-0 min-w-0 cursor-default truncate text-[13.5px] font-semibold" title={title || ""}>
                {title || "New session"}
              </h1>
            )}
            <SessionMenu />
            <SessionBookmarks />
          </>
        ) : (
          <span className="truncate text-[13px] font-semibold text-text-2">Leeway</span>
        )}
      </div>
      {session ? <PanelButtons /> : null}
      {win && !IS_MAC ? <WindowButtons /> : null}
    </header>
  );
}

// This session's bookmarked replies: pick one to bring it into view.
function SessionBookmarks() {
  const sessionId = useApp((s) => s.sessionId);
  const all = useApp((s) => s.bookmarks);
  const loaded = useApp((s) => s.bookmarksLoaded);
  const mine = all.filter((b) => b.session_id === sessionId).sort((a, b) => a.turn - b.turn);
  return (
    <Menu onOpenChange={(o) => o && !loaded && void loadBookmarks()}>
      <Tip label={mine.length ? `Bookmarks in this session (${mine.length})` : "Bookmarks in this session"}>
        <MenuTrigger asChild>
          <Button variant="ghost" size="icon" aria-label="Bookmarks in this session" className="relative">
            {mine.length ? <BookmarkCheck /> : <BookmarkIcon />}
          </Button>
        </MenuTrigger>
      </Tip>
      <MenuContent align="start" className="w-[min(380px,calc(100vw-24px))]">
        <MenuHeading>Bookmarks in this session</MenuHeading>
        {!mine.length && (
          <p className="m-0 px-2.5 pb-2 pt-0.5 text-[12.5px] text-text-3">
            {sessionId ? "None yet. Bookmark a reply from the buttons under it." : "Send a message first: bookmarks belong to a saved session."}
          </p>
        )}
        {mine.map((b) => (
          <DropdownMenu.Item
            key={b.id}
            onSelect={() => void openBookmark(b)}
            className="flex cursor-pointer select-none flex-col gap-0.5 rounded-sm px-2.5 py-[7px] outline-none data-[highlighted]:bg-surface-2"
          >
            <span className="line-clamp-2 text-[13px] leading-snug">{snippet(b.text)}</span>
            <span className="truncate text-[11.5px] text-text-3">
              {b.message ? `Reply to “${snippet(b.message, 60)}”` : `Turn ${b.turn + 1}`} · {ago(b.created)}
            </span>
          </DropdownMenu.Item>
        ))}
      </MenuContent>
    </Menu>
  );
}

const snippet = (t: string, n = 160) => {
  const one = markdownToText(t).replace(/\s+/g, " ").trim();
  return one.length > n ? `${one.slice(0, n - 1)}…` : one;
};

// The minimise, maximise (or restore) and close buttons of Windows and Linux.
function WindowButtons() {
  const [max, setMax] = useState(false);
  useEffect(() => {
    const w = appWindow();
    if (!w) return;
    let off: (() => void) | undefined;
    let live = true;
    const check = () => void w.isMaximized().then((m) => live && setMax(m)).catch(() => {});
    check();
    void w.onResized(check).then((f) => (live ? (off = f) : f()));
    return () => {
      live = false;
      off?.();
    };
  }, []);
  const act = (f: (w: AppWindow) => Promise<void>) => () => {
    const w = appWindow();
    if (w) void f(w).catch(() => {});
  };
  const base = "flex h-8 w-10 items-center justify-center rounded-sm text-text-2 hover:bg-surface-2 hover:text-text [&_svg]:size-4";
  return (
    <div className="ml-1 flex items-center border-l border-border pl-1.5">
      <button type="button" aria-label="Minimise" title="Minimise" className={base} onClick={act((w) => w.minimize())}>
        <Minus />
      </button>
      <button type="button" aria-label={max ? "Restore" : "Maximise"} title={max ? "Restore" : "Maximise"} className={base} onClick={act((w) => w.toggleMaximize())}>
        {max ? <Copy className="!size-3.5" /> : <Square className="!size-3.5" />}
      </button>
      <button
        type="button"
        aria-label="Close"
        title="Close"
        className={cn(base, "hover:bg-[#c42b1c] hover:text-white")}
        onClick={act((w) => w.close())}
      >
        <X />
      </button>
    </div>
  );
}

// The two panels on the right: the session's activity, and its workbenches. Opening one closes the other.
function PanelButtons() {
  const right = useApp((s) => s.right);
  const benches = useWb((s) => s.session);
  const worker = useApp((s) => s.worker);
  const session = useApp((s) => !!s.sessionId);
  const activity = right === "activity";
  const bench = right === "workbench";
  const one = benches.length === 1 ? benches[0].title : null;
  const benchLabel = !worker
    ? "Open a session to see its workbenches"
    : !benches.length
      ? "This session has no workbench. Add one in Settings, under Workbenches."
      : `${bench ? "Hide" : "Show"} the ${one ? `${one} workbench` : "workbenches"}`;
  return (
    <div className="flex items-center gap-0.5">
      <Tip label={session ? `${activity ? "Hide" : "Show"} the activity panel (${mod}Alt+B)` : "The activity panel opens once the session starts, with its first message"}>
        {/* A disabled button gets no hover, so the tip sits on a wrapper. */}
        <span className="inline-flex">
          <Button
            variant="ghost"
            size="icon"
            aria-label="Activity panel"
            aria-pressed={activity && session}
            disabled={!session}
            onClick={toggleActivity}
            className={cn(activity && session && "bg-surface-2 text-text")}
          >
            <Activity />
          </Button>
        </span>
      </Tip>
      <Tip label={benchLabel}>
        {/* A disabled button gets no hover, so the tip sits on a wrapper. */}
        <span className="inline-flex">
          <Button
            variant="ghost"
            size="icon"
            aria-label="Workbench panel"
            aria-pressed={bench}
            disabled={!worker || !benches.length}
            onClick={toggleWorkbench}
            className={cn(bench && "bg-surface-2 text-text")}
          >
            <PanelRight />
          </Button>
        </span>
      </Tip>
    </div>
  );
}

function TitleEdit({ initial }: { initial: string }) {
  const ref = useRef<HTMLInputElement>(null);
  const done = useRef(false);
  useEffect(() => {
    ref.current?.focus();
    ref.current?.select();
  }, []);
  const finish = (save: boolean) => {
    if (done.current) return;
    done.current = true;
    if (save) void rename(ref.current?.value || "");
    else useApp.setState({ renaming: false });
  };
  return (
    <input
      ref={ref}
      defaultValue={initial}
      maxLength={80}
      aria-label="Session title"
      spellCheck={false}
      className="field -my-[3px] w-[min(520px,50vw)] px-1.5 py-0.5 text-[13.5px] font-semibold"
      onKeyDown={(e) => {
        if (e.key === "Enter") finish(true);
        else if (e.key === "Escape") finish(false);
      }}
      onBlur={() => finish(true)}
    />
  );
}

function SessionMenu() {
  const saved = useApp((s) => !!s.sessionId);
  const pinned = useApp((s) => s.pinned);
  const archived = useApp((s) => s.archived);
  const def = sessionOf(useApp((s) => s.info?.settings?.session)).transcript;
  const detail = useDetail();
  return (
    <Menu>
      <Tip label="Session actions">
        <MenuTrigger asChild>
          <Button variant="ghost" size="icon" aria-label="Session actions">
            <Ellipsis />
          </Button>
        </MenuTrigger>
      </Tip>
      <MenuContent>
        <MenuItem disabled={!saved} onSelect={() => setTimeout(() => useApp.setState({ renaming: true }), 0)}>
          <Pencil />
          Rename
        </MenuItem>
        <MenuItem disabled={!saved} onSelect={() => void togglePin()}>
          {pinned ? <PinOff /> : <Pin />}
          {pinned ? "Unpin" : "Pin"}
        </MenuItem>
        <MenuSep />
        <MenuHeading>Transcript view</MenuHeading>
        {DETAILS.map((d) => (
          <MenuCheck key={d} checked={detail === d} onSelect={() => void chooseSessionView(d)}>
            {d === def ? `${cap(d)} (default)` : cap(d)}
          </MenuCheck>
        ))}
        <MenuSep />
        <MenuItem disabled={!saved} onSelect={() => void toggleArchive()}>
          {archived ? <ArchiveRestore /> : <Archive />}
          {archived ? "Bring back" : "Archive"}
        </MenuItem>
        <MenuItem danger disabled={!saved} onSelect={() => void deleteOpenSession()}>
          <Trash2 />
          Delete…
        </MenuItem>
      </MenuContent>
    </Menu>
  );
}
