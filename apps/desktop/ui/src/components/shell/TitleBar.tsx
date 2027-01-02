import {
  Activity,
  Archive,
  ArchiveRestore,
  BookmarkCheck,
  Bookmark as BookmarkIcon,
  Brain,
  CalendarClock,
  Ellipsis,
  GitBranch,
  GitFork,
  Images,
  ListChecks,
  PanelRight,
  Pencil,
  Pin,
  PinOff,
  Trash2,
} from "lucide-react";
import { DropdownMenu } from "radix-ui";
import { useEffect, useRef, type ReactNode } from "react";
import { ownWindowButtons, useMacLights, WindowButtons } from "@/components/shell/WindowButtons";
import { Mark } from "./Mark";
import { UpdateIndicator } from "./UpdateIndicator";
import { useSched } from "@/store/schedules";
import { SpendMeter } from "@/components/shell/SpendMeter";
import { ThreadOf, ThreadsButton, WaitingPill } from "@/components/shell/Threads";
import { usePanelShown } from "@/components/side/SidePanel";
import { Button } from "@/components/ui/button";
import { VoiceCallButton } from "@/components/talk/VoiceCallButton";
import { TalkPanel } from "@/components/talk/TalkPanel";
import { Menu, MenuCheck, MenuContent, MenuHeading, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { DETAILS } from "@/lib/appearance";
import { cn } from "@/lib/cn";
import { shortcutLabel } from "@/lib/shortcuts";
import { IS_MAC } from "@/lib/transport";
import { ago, cap, markdownToText } from "@/lib/format";
import {
  chooseSessionView,
  deleteOpenSession,
  forkCopy,
  loadBookmarks,
  openBookmark,
  rename,
  resume,
  showPage,
  toggleActivity,
  toggleArchive,
  togglePin,
  toggleWorkbench,
  useApp,
  useDefaultDetail,
  useDetail,
} from "@/store/app";
import { showBotTab, showBotView, usePanelTabs } from "@/store/workbench";

// The window owns native chrome and app-wide attention only. Session actions live on their own pane.
export function WindowTitleBar() {
  const lights = useMacLights();
  return (
    <header
      aria-label="Window controls"
      data-tauri-drag-region="deep"
      className={cn(
        // Glass lets the wallpaper through the strip; its actual controls retain readable surfaces.
        "appearance-chrome flex h-8 min-w-0 shrink-0 select-none items-center gap-2 bg-side pr-1.5",
        lights ? "pl-[96px]" : "pl-3",
      )}
    >
      <div data-window-brand className="appearance-pane flex h-7 shrink-0 items-center gap-2 rounded-md px-2">
        <Mark />
        <span className="text-xs font-medium text-text-2">Leeway</span>
      </div>
      <div className="flex min-w-0 flex-1 items-center justify-center">
        <TalkPanel />
      </div>
      <UpdateIndicator />
      <WaitingPill />
      {ownWindowButtons() ? (
        <div className="appearance-pane flex h-8 shrink-0 items-center rounded-md pr-1">
          <WindowButtons />
        </div>
      ) : null}
    </header>
  );
}

// The title, task/voice/spend controls and drawer belong to the currently visible main pane.
export function TitleBar() {
  const worker = useApp((s) => s.worker);
  const title = useApp((s) => s.title);
  const pinned = useApp((s) => s.pinned);
  const renaming = useApp((s) => s.renaming);
  const page = useApp((s) => s.page);
  const session = worker && !page;
  const space = useApp((s) => (!s.page ? s.spaces.find((p) => p.id === s.spaceId) : undefined));
  const primary = useApp((s) => !!space?.primary_session_id && s.sessionId === space.primary_session_id);
  // Voice mode is for the local bot's own chat, not its background tasks or unrelated project chats.
  const voiceBot = useApp((s) =>
    s.worker && !s.page && !s.threadOf && s.sessionId
      ? s.bots.find((b) => b.chat === s.sessionId && b.workdir.kind === "local")?.id
      : undefined,
  );
  return (
    <header
      aria-label="Session toolbar"
      className="appearance-chrome flex min-h-9 min-w-0 shrink-0 select-none flex-wrap items-center gap-x-2 border-b border-border bg-side px-3"
    >
      <div className="flex min-h-[35px] min-w-0 flex-[1_1_12rem] items-center gap-1">
        {session ? (
          <>
            {space && (
              <>
                <button
                  type="button"
                  title={space.name}
                  onClick={() => showPage({ kind: "all" })}
                  className="max-w-[32%] truncate rounded-sm px-1 py-0.5 text-[12px] text-text-2 hover:bg-surface-2"
                >
                  {space.name}
                </button>
                <span aria-hidden className="text-text-3">
                  /
                </span>
              </>
            )}
            {pinned ? <Pin aria-label="Pinned" className="size-[13px] shrink-0 text-text-3" /> : null}
            {renaming ? (
              <TitleEdit initial={title || ""} />
            ) : (
              <h1 className="m-0 min-w-0 cursor-default truncate text-[13.5px] font-semibold" title={title || ""}>
                {primary ? "Primary conversation" : title || "New session"}
              </h1>
            )}
            {space && (
              <span
                title={space.offline ? "Host offline" : "Host online"}
                className="flex shrink-0 items-center gap-1 rounded-full border border-border px-1.5 text-[10px] text-text-3"
              >
                <span className={cn("size-1.5 rounded-full", space.offline ? "bg-text-3" : "bg-emerald-500")} />
                {space.offline ? "Offline" : "Online"}
              </span>
            )}
            <SessionMenu primary={primary} />
            <SessionBookmarks />
            <ThreadsButton />
            <Branch />
            <ForkedFrom />
            <ThreadOf />
          </>
        ) : (
          <PageName />
        )}
      </div>
      {session && (
        <div className="flex min-h-[35px] max-w-full shrink-0 flex-wrap items-center gap-1">
          {voiceBot && <VoiceCallButton bot={voiceBot} />}
          <BotViewButtons />
          <SpendMeter />
          <PanelButtons />
        </div>
      )}
    </header>
  );
}

// The page on screen, named in the bar over it.
function PageName() {
  const scheduleId = useApp((s) => (s.page?.kind === "schedule" ? s.page.id : undefined));
  const scheduleName = useSched((s) => s.list.find((item) => item.id === scheduleId)?.name);
  const name = useApp((s) => {
    const p = s.page;
    if (!p) return "Chats";
    if (p.kind === "project") return s.projects.find((x) => x.id === p.id)?.name || "Project";
    if (p.kind === "space") return s.spaces.find((x) => x.id === p.id)?.name || "Space";
    if (p.kind === "bot") return s.bots.find((x) => x.id === p.id)?.name || "Bot";
    if (p.kind === "schedule") return scheduleName || "Schedule";
    return (
      (
        {
          chats: "Chats",
          all: "Spaces",
          bots: "Bots",
          bookmarks: "Bookmarks",
          review: "Review",
          scheduled: "Schedules",
        } as Record<string, string>
      )[p.kind] || ""
    );
  });
  return <span className="truncate text-[13px] font-semibold text-text-2">{name}</span>;
}

// The branch of the session's own git worktree, when it works in one.
function Branch() {
  const branch = useApp((s) => s.branch);
  if (!branch) return null;
  return (
    <span className="ml-1 flex min-w-0 max-w-[220px] shrink items-center gap-1 text-[12px] text-text-3" title={branch}>
      <GitBranch className="size-[13px] shrink-0" />
      <span className="truncate font-code">{branch}</span>
    </span>
  );
}

// For a fork, the session it came from: a quiet link back to it (that session is unchanged by the fork).
function ForkedFrom() {
  const parent = useApp((s) => s.parent);
  if (!parent) return null;
  const name = parent.title || parent.id;
  if (!parent.exists)
    return (
      <span className="ml-1 flex min-w-0 shrink items-center gap-1 text-[12px] text-text-3">
        <GitFork className="size-[13px] shrink-0" />
        <span className="truncate">Forked from a deleted chat</span>
      </span>
    );
  return (
    <Tip label={`Open the chat this one was forked from: ${name}`}>
      <button
        type="button"
        onClick={() => void resume(parent.id).catch(() => {})}
        className="ml-1 flex min-w-0 max-w-[260px] shrink items-center gap-1 rounded-sm px-1.5 py-[3px] text-[12px] text-text-3 hover:bg-surface-2 hover:text-text"
      >
        <GitFork className="size-[13px] shrink-0" />
        <span className="shrink-0">Forked from</span>
        <span className="truncate font-medium text-text-2">{name}</span>
      </button>
    </Tip>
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
            {sessionId
              ? "None yet. Bookmark a reply from the buttons under it."
              : "Send a message first: bookmarks belong to a saved session."}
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

// In a bot's chat: its routines, memory and artifacts, one button each. A button shows that view's tab in the side
// panel, opening the tab only when it isn't open yet; the chat stays as it is.
const BOT_VIEWS: { view: string; label: string; icon: ReactNode }[] = [
  { view: "bot-routines", label: "Routines", icon: <CalendarClock /> },
  { view: "bot-memory", label: "Memory", icon: <Brain /> },
  { view: "bot-artifacts", label: "Artifacts", icon: <Images /> },
];
function BotViewButtons() {
  const bot = useApp((s) => s.bots.some((b) => b.id === s.projectId));
  const mainBot = useApp(
    (s) => !s.threadOf && !!s.sessionId && s.bots.some((b) => b.id === s.projectId && b.chat === s.sessionId),
  );
  const panel = usePanelShown();
  const right = useApp((s) => s.right);
  const { active } = usePanelTabs();
  if (!bot) return null;
  if (mainBot)
    return (
      <Tip label="Tasks">
        <Button variant="ghost" size="icon" aria-label="Tasks" onClick={() => showBotTab()}>
          <ListChecks />
        </Button>
      </Tip>
    );
  return (
    <div className="flex items-center gap-0.5">
      {BOT_VIEWS.map((v) => {
        const on = panel && right === "workbench" && active?.id === `p:/${v.view}`;
        return (
          <Tip key={v.view} label={v.label}>
            <Button
              variant="ghost"
              size="icon"
              aria-label={v.label}
              aria-pressed={on}
              onClick={() => showBotView(v.view)}
              className={cn(on && "bg-surface-2 text-text")}
            >
              {v.icon}
            </Button>
          </Tip>
        );
      })}
    </div>
  );
}

// The session's Activity drawer, and the side panel's button while that panel isn't open (its tabs take over
// then).
function PanelButtons() {
  const right = useApp((s) => s.right);
  const worker = useApp((s) => s.worker);
  const panel = usePanelShown();
  const session = useApp((s) => !!s.sessionId);
  const activity = useApp((s) => s.activityOpen);
  const bench = right === "workbench";
  const benchLabel = !worker
    ? "Open a session to see its files and terminals"
    : `${bench ? "Hide" : "Show"} the side panel`;
  return (
    <div className="flex items-center gap-0.5">
      <Tip
        label={
          session
            ? `${activity ? "Hide" : "Show"} the activity panel (${shortcutLabel("activity", IS_MAC)})`
            : "The activity panel opens once the session starts, with its first message"
        }
      >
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
      {bench && panel ? null : (
        <Tip label={benchLabel}>
          {/* A disabled button gets no hover, so the tip sits on a wrapper. */}
          <span className="inline-flex">
            <Button
              variant="ghost"
              size="icon"
              aria-label="Side panel"
              aria-pressed={bench}
              disabled={!worker}
              onClick={toggleWorkbench}
              className={cn(bench && "bg-surface-2 text-text")}
            >
              <PanelRight />
            </Button>
          </span>
        </Tip>
      )}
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
      className="field -my-[3px] w-full min-w-0 max-w-[520px] px-1.5 py-0.5 text-[13.5px] font-semibold"
      onKeyDown={(e) => {
        if (e.key === "Enter") finish(true);
        else if (e.key === "Escape") finish(false);
      }}
      onBlur={() => finish(true)}
    />
  );
}

function SessionMenu({ primary = false }: { primary?: boolean }) {
  const saved = useApp((s) => !!s.sessionId);
  const busy = useApp((s) => s.busy);
  const pinned = useApp((s) => s.pinned);
  const archived = useApp((s) => s.archived);
  const def = useDefaultDetail();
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
        <MenuItem
          disabled={!saved || primary}
          onSelect={() => setTimeout(() => useApp.setState({ renaming: true }), 0)}
        >
          <Pencil />
          Rename
        </MenuItem>
        <MenuItem disabled={!saved || primary} onSelect={() => void togglePin()}>
          {pinned ? <PinOff /> : <Pin />}
          {pinned ? "Unpin" : "Pin"}
        </MenuItem>
        <MenuItem disabled={!saved || busy} onSelect={() => void forkCopy().catch(() => {})}>
          <GitFork />
          Fork into a new session
        </MenuItem>
        <MenuSep />
        <MenuHeading>Transcript view</MenuHeading>
        {DETAILS.map((d) => (
          <MenuCheck key={d} checked={detail === d} onSelect={() => void chooseSessionView(d)}>
            {d === def ? `${cap(d)} (default)` : cap(d)}
          </MenuCheck>
        ))}
        <MenuSep />
        <MenuItem disabled={!saved || primary} onSelect={() => void toggleArchive()}>
          {archived ? <ArchiveRestore /> : <Archive />}
          {archived ? "Bring back" : "Archive"}
        </MenuItem>
        <MenuItem danger disabled={!saved || primary} onSelect={() => void deleteOpenSession()}>
          <Trash2 />
          Delete…
        </MenuItem>
      </MenuContent>
    </Menu>
  );
}
