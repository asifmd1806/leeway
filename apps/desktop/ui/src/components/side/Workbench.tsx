import {
  Atom,
  Brain,
  Clapperboard,
  Download,
  Beaker,
  MessageSquare,
  ClipboardCheck,
  CalendarClock,
  BookOpen,
  Crosshair,
  File,
  FileAudio,
  FileImage,
  FileVideoCamera,
  Images,
  FileDiff,
  FileText,
  FlaskConical,
  FolderTree,
  Globe,
  GitBranch,
  GitCompareArrows,
  LayoutPanelLeft,
  Library,
  List,
  ListChecks,
  Plus,
  RotateCw,
  ShieldAlert,
  SquareTerminal,
  X,
} from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { FileDiffTab } from "@/components/review/FileDiffTab";
import { ChangesView } from "@/components/review/ChangesView";
import { TERMINAL_KEY, TerminalsLayer } from "@/components/terminal/Terminals";
import { Menu, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Button } from "@/components/ui/button";
import { CopyButton, OpenFolderButton, Tag } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { Reveal } from "@/components/ui/reveal";
import { cn } from "@/lib/cn";
import { shortcutLabel } from "@/lib/shortcuts";
import { IS_MAC } from "@/lib/transport";
import { parentDir } from "@/lib/format";
import { Markdown } from "@/lib/markdown";
import { mediaKind } from "@/lib/media";
import type { PanelInfo } from "@/lib/types";
import { fillInput, useApp } from "@/store/app";
import { BotArtifacts, BotMemoryView, BotRoutines } from "@/components/bots/BotViews";
import { BotTasks } from "@/components/bots/BotTasks";
import { useUi } from "@/store/ui";
import { isDirty } from "@/store/files";
import { openReview } from "@/store/compare";
import { useTerm } from "@/store/terminal";
import { useBrowser } from "@/store/browser";
import { BrowserView, pageName } from "./browser/BrowserView";
import {
  APP_VIEWS,
  BOT_HEADER_VIEWS,
  closeTab,
  openView,
  panelKey,
  pickStructure,
  refreshPanels,
  showTab,
  useChatTitles,
  usePanelTabs,
  useWb,
  viewKinds,
  viewTip,
  type Tab,
  type ViewKind,
} from "@/store/workbench";
import { ReviewBar } from "@/components/review/ReviewBar";
import { ReviewDiff } from "@/components/review/ReviewDiff";
import type { DiffSpec } from "@/store/review";
import { FilesView, FileView } from "./files/FilesView";
import { ArtifactsView, ArtifactView, kindIcon } from "./Artifacts";
import { SchedulesView } from "./Schedules";
import { PanelFrame } from "./SidePanel";
import { ChatTab } from "./ChatTab";
import { ExperimentPage } from "@/components/research/ExperimentPage";
import { ExperimentsView } from "@/components/research/ExperimentsView";
import { AssessmentsView } from "@/components/security/AssessmentsView";
import { ReportsView } from "@/components/security/ReportsView";
import { EditView } from "@/components/studio/EditView";
import { ExportsView } from "@/components/studio/ExportsView";
import { MediaView } from "@/components/studio/MediaView";
import { VulnsView } from "@/components/security/VulnsView";
import { EngagementView } from "@/components/security/EngagementView";
import { LibraryView } from "@/components/research/LibraryView";
import { PaperView } from "@/components/research/PaperView";
import { Select } from "@/components/ui/select";

const Empty = ({ children }: { children: ReactNode }) => <p className="my-0.5 text-[12.5px] text-text-3">{children}</p>;

// Label and value pairs on a two-column grid (a structure's facts, a workbench's card in Settings).
export function Facts({ rows, mono }: { rows: [string, ReactNode][]; mono?: boolean }) {
  const shown = rows.filter(([, v]) => v != null && v !== "");
  if (!shown.length) return null;
  return (
    <div className="mb-1 mt-0.5 grid grid-cols-[auto_1fr] gap-x-2.5 gap-y-[3px] text-[12px]">
      {shown.map(([k, v]) => (
        <div key={k} className="contents">
          <span className="whitespace-nowrap text-text-3">{k}</span>
          <span
            className={cn("min-w-0 text-text [overflow-wrap:anywhere]", mono && "font-code text-[11.5px] text-text-2")}
          >
            {v}
          </span>
        </div>
      ))}
    </div>
  );
}

// A view's icon: by its kind, or for a list by what its id says it holds.
function viewIcon(view: string, p: PanelInfo | null): ReactNode {
  switch (view) {
    case "bot-tasks":
      return <ListChecks />;
    case "bot-routines":
      return <CalendarClock />;
    case "bot-memory":
      return <Brain />;
    case "bot-artifacts":
      return <Images />;
    case "files":
      return <FolderTree />;
    case "artifacts":
      return <Images />;
    case "schedules":
      return <CalendarClock />;
    case "review":
      return <GitBranch />;
    case "terminal":
      return <SquareTerminal />;
    case "browser":
      return <Globe />;
    case "structure":
      return <Atom />;
    case "markdown":
      return <FileText />;
    case "stack":
      return <LayoutPanelLeft />;
    case "library":
      return <Library />;
    case "experiments":
      return <Beaker />;
    case "engagement":
      return <Crosshair />;
    case "assessments":
      return <ClipboardCheck />;
    case "reports":
      return <FileText />;
    case "vulns":
      return <ShieldAlert />;
    case "edit":
      return <Clapperboard />;
    case "media":
      return <Images />;
    case "exports":
      return <Download />;
  }
  const id = p?.id || "";
  if (/change|diff/.test(id)) return <GitCompareArrows />;
  if (/experiment/.test(id)) return <Beaker />;
  if (/test/.test(id)) return <FlaskConical />;
  if (/librar/.test(id)) return <Library />;
  if (/paper/.test(id)) return <BookOpen />;
  if (/job|queue|run/.test(id)) return <ListChecks />;
  return <List />;
}

// What a tab shows in the bar: its icon, its name and a tip that says more.
function tabLook(t: Tab): { icon: ReactNode; label: string; tip: string; dirty?: boolean } {
  switch (t.kind) {
    case "panel":
      return { icon: viewIcon(t.view.view, t.view.panel), label: t.view.title, tip: viewTip(t.view) };
    case "file": {
      const name = t.doc.path.split("/").pop() || t.doc.path;
      const kind = mediaKind(name);
      const icon =
        kind === "image" ? (
          <FileImage />
        ) : kind === "audio" ? (
          <FileAudio />
        ) : kind === "video" ? (
          <FileVideoCamera />
        ) : /\.(md|markdown|txt)$/i.test(name) ? (
          <FileText />
        ) : (
          <File />
        );
      return { icon, label: name, tip: t.doc.path, dirty: isDirty(t.doc) };
    }
    case "terminal":
      return {
        icon: t.term.remote ? <Globe /> : <SquareTerminal />,
        label: t.term.remote ? `${t.term.title} · ${t.term.host}` : t.term.title,
        tip: `${t.term.folder}${t.term.remote ? " (over SSH)" : ""}${t.term.exited !== undefined ? ", ended" : ""}`,
      };
    case "diff": {
      const name = t.path.split("/").pop() || t.path;
      return { icon: <FileDiff />, label: name, tip: `Changes to ${t.path}` };
    }
    case "artifact":
      return { icon: kindIcon(t.art.kind), label: t.art.title, tip: t.art.title };
    case "browser":
      return { icon: <Globe />, label: t.tab ? pageName(t.tab) : "New tab", tip: t.tab?.url || "New tab" };
    case "paper":
      return { icon: <FileText />, label: t.paper.title, tip: t.paper.title };
    case "experiment":
      return { icon: <Beaker />, label: t.exp.title, tip: t.exp.title };
    case "chat": {
      const title = useChatTitles.getState().titles[t.session] || "Conversation";
      return { icon: <MessageSquare />, label: title, tip: title };
    }
  }
}

// The side panel: the views the person opened, as tabs in its bar. The + right after the tabs and the strip of icons
// down the right edge open more: the app's Files, Artifacts and Terminal, then the session's workbench's views (Git and
// Tests for Dev, the Library and Experiments for Research). Files opened from Files, artifacts opened from Artifacts, each terminal and each file diff opened from Git get tabs of their own.
export function WorkbenchPanel() {
  const session = useWb((s) => s.session);
  const { tabs, active } = usePanelTabs();
  const terms = useTerm((s) => s.list);
  useBrowser((s) => s.owner); // a project's chat has the browser
  useBrowser((s) => s.enabled); // unless it is turned off in Settings > Browser
  useApp((s) => s.projectId); // a bot's chat has the bot's own view
  useApp((s) => s.bots);
  // The bot's routines, memory and artifacts open from its chat's header, not from here.
  const kinds = viewKinds(session).filter((k) => !BOT_HEADER_VIEWS.includes(k.view));
  // A workbench's own panel reads its data again; a file's diff reads the repository again. (Changes has Refresh in
  // its own menu.)
  const refreshable = active?.kind === "diff" || (active?.kind === "panel" && !APP_VIEWS.includes(active.view.view));
  return (
    <PanelFrame
      label="Side panel"
      bar={<TabStrip tabs={tabs} active={active} add={<NewViewMenu kinds={kinds} />} />}
      tools={
        refreshable && (
          <Tip label="Refresh">
            <Button variant="ghost" size="icon" aria-label="Refresh the view" onClick={() => void refreshPanels()}>
              <RotateCw />
            </Button>
          </Tip>
        )
      }
      closeLabel="Hide the side panel"
    >
      <div className="flex h-full min-h-0">
        <div className="relative min-w-0 flex-1">
          <FadeOnChange id={active?.id || ""}>
            {active ? <TabBody tab={active} /> : <NoTab kinds={kinds} />}
          </FadeOnChange>
          <TerminalsLayer list={terms} shown={active?.kind === "terminal" ? active.term.id : null} />
        </div>
        <ViewStrip kinds={kinds} active={active} />
      </div>
    </PanelFrame>
  );
}

// The tab's view fades in when another tab is picked. The view isn't drawn again for it, so it keeps its state.
function FadeOnChange({ id, children }: { id: string; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null);
  const first = useRef(true);
  useEffect(() => {
    const el = box.current;
    if (first.current || !el) {
      first.current = false;
      return;
    }
    el.classList.remove("enter-fade");
    void el.offsetWidth;
    el.classList.add("enter-fade");
  }, [id]);
  return (
    <div ref={box} className="h-full">
      {children}
    </div>
  );
}

// The open views, one tab each, in the bar, and the + right after the last tab. When the names don't all fit, the tabs
// not shown keep only their icon (the name is in their tip) and the shown one keeps its name; the row scrolls sideways
// only when even that doesn't fit. Two tabs with the same name (two terminals in one folder) get a number after the
// second. Middle-click closes one.
function TabStrip({ tabs, active, add }: { tabs: Tab[]; active: Tab | null; add: ReactNode }) {
  const row = useRef<HTMLDivElement>(null);
  useChatTitles((s) => s.titles); // a conversation's tab takes its name once it is read
  // Bring the tab shown into view when it changes.
  useEffect(() => {
    if (!active) return;
    row.current
      ?.querySelector(`[data-tab="${CSS.escape(active.id)}"]`)
      ?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [active?.id]);
  return (
    <div className="relative flex min-w-0 flex-1 items-center gap-0.5">
      {!!tabs.length && <Tabs row={row} tabs={tabs} active={active} />}
      <div className="shrink-0">{add}</div>
    </div>
  );
}

// A tab's name as its tab shows it, with the number a second tab of the same name gets.
function tabName(t: Tab, i: number, tabs: Tab[]): string {
  const label = tabLook(t).label;
  const same = tabs.slice(0, i).filter((o) => o.kind === t.kind && tabLook(o).label === label).length;
  return same ? `${label} ${same + 1}` : label;
}

function Tabs({ row, tabs, active }: { row: RefObject<HTMLDivElement | null>; tabs: Tab[]; active: Tab | null }) {
  const names = useRef<HTMLDivElement>(null);
  const [compact, setCompact] = useState(false);
  const labels = tabs.map(tabName);
  // The tabs with every name whole are drawn out of sight; when they are wider than the room the bar leaves (all but
  // the + after them), the tabs not shown give up their names.
  useLayoutEffect(() => {
    const strip = row.current?.parentElement;
    const whole = names.current;
    if (!strip || !whole) return;
    const check = () => {
      const add = strip.lastElementChild as HTMLElement | null;
      setCompact(whole.offsetWidth > strip.clientWidth - (add?.offsetWidth ?? 0) - 2);
    };
    check();
    const seen = new ResizeObserver(check);
    seen.observe(strip);
    return () => seen.disconnect();
  }, [labels.join("\n"), active?.id]);
  return (
    <>
      <div aria-hidden className="pointer-events-none invisible absolute inset-0 overflow-hidden">
        <div ref={names} className="flex w-max gap-0.5">
          {tabs.map((t, i) => (
            <div
              key={t.id}
              className={cn(
                "flex h-7 items-center gap-1.5 whitespace-nowrap pl-2 text-[12.5px] font-medium [&>svg]:size-3.5",
                t.id === active?.id ? "pr-1" : "pr-2",
              )}
            >
              {tabLook(t).icon}
              <span>{labels[i]}</span>
              {t.id === active?.id && <span className="size-4" />}
            </div>
          ))}
        </div>
      </div>
      <div
        ref={row}
        role="tablist"
        aria-label="Open views"
        className="flex min-w-0 shrink items-center gap-0.5 overflow-x-auto [scrollbar-width:none]"
        // The row scrolls when the tabs don't fit even shortened; a mouse wheel scrolls it sideways.
        onWheel={(e) => {
          const el = e.currentTarget;
          if (Math.abs(e.deltaY) > Math.abs(e.deltaX) && el.scrollWidth > el.clientWidth) el.scrollLeft += e.deltaY;
        }}
      >
        {tabs.map((t, i) => {
          const look = tabLook(t);
          const same = tabs.slice(0, i).filter((o) => o.kind === t.kind && tabLook(o).label === look.label).length;
          const num = same ? ` ${same + 1}` : "";
          const on = t.id === active?.id;
          const iconOnly = compact && !on;
          // A bot's chat keeps its tasks: that tab has no close button.
          const fixed = t.kind === "panel" && t.view.view === "bot-tasks";
          return (
            <Tip key={t.id} label={look.tip}>
              <div
                data-tab={t.id}
                role="tab"
                aria-selected={on}
                aria-label={look.label + num}
                tabIndex={0}
                onClick={() => showTab(t.id)}
                onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && showTab(t.id)}
                onAuxClick={(e) => e.button === 1 && !fixed && void closeTab(t.id)}
                className={cn(
                  "group/tab relative flex h-7 max-w-[160px] cursor-pointer select-none items-center gap-1.5 rounded-sm pl-2 text-[12.5px] font-medium text-text-2 hover:bg-surface-2 [&>svg]:size-3.5 [&>svg]:shrink-0",
                  // The shown tab keeps its name whole; the others give way first, down to a few letters and an
                  // ellipsis, before the row has to scroll.
                  on
                    ? cn("shrink-0 bg-surface-2 text-text", fixed ? "pr-2" : "pr-1")
                    : iconOnly
                      ? cn("shrink-0", look.dirty ? "pr-1" : "pr-2")
                      : cn("min-w-[84px] shrink", look.dirty ? "pr-1" : "pr-2"),
                )}
              >
                {look.icon}
                <span
                  className={cn(
                    "flex min-w-0",
                    iconOnly && "hidden",
                    t.kind === "terminal" &&
                      t.term.exited !== undefined &&
                      "text-text-3 line-through decoration-text-3/60",
                  )}
                >
                  <span className="truncate">{look.label}</span>
                  {num && <span className="shrink-0 whitespace-pre">{num}</span>}
                </span>
                {fixed ? null : (
                  <button
                    type="button"
                    aria-label={`Close ${look.label}${num}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      void closeTab(t.id);
                    }}
                    // A tab that isn't shown keeps no room for its close button: it shows over the name's end on hover.
                    className={cn(
                      "size-4 shrink-0 place-items-center rounded-sm text-text-3 hover:bg-surface hover:text-text [&_svg]:size-3",
                      on || look.dirty
                        ? "grid"
                        : iconOnly
                          ? "hidden"
                          : "absolute right-1 hidden bg-surface-2 group-hover/tab:grid group-focus-visible/tab:grid",
                    )}
                  >
                    {look.dirty ? (
                      <span className="size-1.5 rounded-full bg-text group-hover/tab:hidden" aria-label="unsaved" />
                    ) : null}
                    <X
                      className={cn(
                        look.dirty
                          ? "hidden group-hover/tab:block"
                          : "opacity-0 group-hover/tab:opacity-100 group-aria-selected/tab:opacity-100",
                      )}
                    />
                  </button>
                )}
              </div>
            </Tip>
          );
        })}
      </div>
    </>
  );
}

// The + after the tabs: what can be opened, the app's views first, then the workbench's after a line. A terminal opens
// a new one each time.
function NewViewMenu({ kinds }: { kinds: ViewKind[] }) {
  return (
    <Menu>
      <Tip label="Open a view">
        <MenuTrigger asChild>
          <Button variant="ghost" size="icon" aria-label="Open a view">
            <Plus />
          </Button>
        </MenuTrigger>
      </Tip>
      <MenuContent align="start" className="min-w-[200px]">
        {kinds.map((k, i) => (
          <div key={k.id}>
            {i > 0 && kinds[i - 1].workbench.name !== k.workbench.name && <MenuSep />}
            <MenuItem onSelect={() => void openView(k, true)}>
              {viewIcon(k.view, k.panel)}
              <span className="flex-1">
                {k.view === "terminal" ? "New terminal" : k.view === "browser" ? "New browser tab" : k.title}
              </span>
              {k.view === "terminal" && <span className="text-[11.5px] text-text-3">{TERMINAL_KEY}</span>}
            </MenuItem>
          </div>
        ))}
      </MenuContent>
    </Menu>
  );
}

// A view's tip with its key, for the views that have one: "Files (Ctrl+Shift+E)".
function keyed(tip: string, view: string): string {
  return view === "files" || view === "browser" || view === "terminal"
    ? `${tip} (${shortcutLabel(view, IS_MAC)})`
    : tip;
}

// The strip of icons down the panel's right edge: one per view, each opening its tab (or showing it when it is
// open). The terminal icon shows the last terminal, or opens one.
function ViewStrip({ kinds, active }: { kinds: ViewKind[]; active: Tab | null }) {
  if (!kinds.length) return null;
  return (
    <nav
      aria-label="Views"
      className="flex w-10 shrink-0 flex-col items-center gap-1 overflow-y-auto border-l border-border py-2"
    >
      {kinds.map((k, i) => {
        const on =
          !!active &&
          (active.kind === "panel"
            ? active.id === k.id
            : active.kind === "terminal"
              ? k.view === "terminal"
              : active.kind === "browser"
                ? k.view === "browser"
                : active.kind === "diff"
                  ? k.view === "review"
                  : active.kind === "artifact"
                    ? k.view === "artifacts"
                    : active.kind === "paper"
                      ? k.view === "library"
                      : active.kind === "experiment"
                        ? k.view === "experiments"
                        : active.kind === "chat"
                          ? false
                          : k.view === "files");
        const newBench = i > 0 && kinds[i - 1].workbench.name !== k.workbench.name;
        const label = k.view === "terminal" ? "Terminal" : k.title;
        return (
          <div key={k.id} className="contents">
            {newBench && <div aria-hidden className="my-1 w-5 shrink-0 border-t border-border" />}
            <Tip label={keyed(viewTip(k, label), k.view)} side="left">
              <Button
                variant="ghost"
                size="icon"
                aria-label={`Open ${label}`}
                aria-pressed={on}
                onClick={() => void openView(k)}
                className={cn("[&_svg]:size-4", on && "bg-surface-2 text-text")}
              >
                {viewIcon(k.view, k.panel)}
              </Button>
            </Tip>
          </div>
        );
      })}
    </nav>
  );
}

// No tab open: the views to start with, one under another, as the + menu lists them.
function NoTab({ kinds }: { kinds: ViewKind[] }) {
  return (
    <nav aria-label="Open a view" className="flex flex-col gap-0.5 p-2">
      {kinds.map((k, i) => (
        <div key={k.id} className="contents">
          {i > 0 && kinds[i - 1].workbench.name !== k.workbench.name && (
            <div aria-hidden className="mx-2 my-1 border-t border-border" />
          )}
          <button
            type="button"
            onClick={() => void openView(k, k.view === "terminal" || k.view === "browser")}
            className="flex h-8 items-center gap-2.5 rounded-sm px-2.5 text-left text-[13px] text-text-2 outline-none hover:bg-surface-2 hover:text-text focus-visible:ring-2 focus-visible:ring-text [&>svg]:size-4 [&>svg]:shrink-0"
          >
            {viewIcon(k.view, k.panel)}
            <span className="truncate">
              {k.view === "terminal" ? "New terminal" : k.view === "browser" ? "New browser tab" : k.title}
            </span>
          </button>
        </div>
      ))}
    </nav>
  );
}

function TabBody({ tab }: { tab: Tab }) {
  switch (tab.kind) {
    case "file":
      return (
        <div className="flex h-full min-h-0 flex-col">
          <FileView doc={tab.doc} />
        </div>
      );
    case "diff":
      return <FileDiffTab path={tab.path} />;
    case "terminal":
      return null; // drawn by the terminals layer, so each terminal keeps its screen
    case "artifact":
      return <ArtifactView a={tab.art} />;
    case "browser":
      return <BrowserView tab={tab.tab} />;
    case "paper":
      return <PaperView paper={tab.paper} />;
    case "experiment":
      return <ExperimentPage x={tab.exp} />;
    case "chat":
      return <ChatTab key={tab.session} id={tab.session} />;
    case "panel":
      return <ViewBody kind={tab.view} />;
  }
}

function ViewBody({ kind }: { kind: ViewKind }) {
  const w = kind.workbench;
  const missing = (w.requires || []).filter((r) => !r.found).map((r) => r.program);
  const note = !!missing.length && (
    <p className="m-0 mx-3 mt-2 rounded-sm bg-surface px-2.5 py-2 text-[12.5px] text-text-2">
      {w.title} needs {missing.join(", ")}, which is not on this computer's PATH, so its panels may fail.
    </p>
  );
  if (kind.view.startsWith("bot-")) return <BotViewBody view={kind.view} />;
  if (
    kind.view === "files" ||
    kind.view === "review" ||
    kind.view === "artifacts" ||
    kind.view === "schedules" ||
    kind.view === "library" ||
    kind.view === "experiments" ||
    kind.view === "engagement" ||
    kind.view === "assessments" ||
    kind.view === "reports" ||
    kind.view === "vulns" ||
    kind.view === "edit" ||
    kind.view === "media" ||
    kind.view === "exports"
  ) {
    return (
      <div className="flex h-full min-h-0 flex-col">
        {note}
        <div className="min-h-0 flex-1">
          {kind.view === "files" ? (
            <FilesView />
          ) : kind.view === "artifacts" ? (
            <ArtifactsView />
          ) : kind.view === "schedules" ? (
            <SchedulesView />
          ) : kind.view === "library" ? (
            <LibraryView />
          ) : kind.view === "experiments" ? (
            <ExperimentsView />
          ) : kind.view === "engagement" ? (
            <EngagementView />
          ) : kind.view === "assessments" ? (
            <AssessmentsView />
          ) : kind.view === "reports" ? (
            <ReportsView />
          ) : kind.view === "vulns" ? (
            <VulnsView />
          ) : kind.view === "edit" ? (
            <EditView />
          ) : kind.view === "media" ? (
            <MediaView />
          ) : kind.view === "exports" ? (
            <ExportsView />
          ) : (
            <ChangesView />
          )}
        </div>
      </div>
    );
  }
  return (
    <div className="h-full overflow-y-auto">
      <div className="flex flex-col gap-3 px-4 pb-[18px] pt-3">
        {note}
        {kind.panel ? (
          <CommandPanel workbench={w.name} panel={kind.panel.id} view={kind.panel.view} />
        ) : (
          w.panels.map((p) => (
            <section key={p.id} className="flex flex-col gap-1.5">
              <h3 className="m-0 text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">{p.title}</h3>
              {APP_VIEWS.includes(p.view) ? (
                <Empty>Open {p.title} from the + menu.</Empty>
              ) : (
                <CommandPanel workbench={w.name} panel={p.id} view={p.view} />
              )}
            </section>
          ))
        )}
      </div>
    </div>
  );
}

// One of the open bot chat's bot's views: its tasks, routines, memory or artifacts.
function BotViewBody({ view }: { view: string }) {
  const bot = useApp((s) => s.bots.find((b) => (!!s.sessionId && b.chat === s.sessionId) || b.id === s.projectId));
  if (!bot) return null;
  if (view === "bot-tasks") return <BotTasks b={bot} />;
  if (view === "bot-routines") return <BotRoutines b={bot} />;
  if (view === "bot-memory") return <BotMemoryView b={bot} />;
  return <BotArtifacts />;
}

// A panel whose data comes from its command.
function CommandPanel({ workbench, panel, view }: { workbench: string; panel: string; view: string }) {
  const key = panelKey(workbench, panel);
  const data = useWb((s) => s.data[key]) as Record<string, unknown> | string | undefined;
  const error = useWb((s) => s.errors[key]);
  if (error)
    return (
      <p className="m-0 whitespace-pre-wrap rounded-sm border border-border-strong px-2.5 py-2 font-code text-[11.5px]">
        {error}
      </p>
    );
  if (data == null) return <Empty>Loading…</Empty>;
  if (view === "structure") return <StructureView data={data as StructureData} pkey={key} />;
  if (view === "markdown") return <MarkdownView data={data} />;
  return <ListView data={data as ListData} pkey={key} />;
}

// ---- view: list ----------------------------------------------------------------------------------------------------

interface ListItem {
  title?: string;
  detail?: string;
  badge?: string;
  status?: string;
  path?: string;
  body?: string;
  format?: string;
  review?: { path?: string; old_path?: string | null }; // a diff item with review comments (docs/review-comments.md)
}
interface ListData {
  review?: DiffSpec; // the diff the items show, when they take review comments
  note?: string;
  empty?: string;
  items?: ListItem[];
  // A button that puts `prompt` in the message box, or with `open: "review"` opens the review of the changes.
  actions?: { label?: string; prompt?: string; open?: string }[];
}

const openRows = new Set<string>();

function Diff({ text }: { text: string }) {
  return (
    <pre className="m-0 max-h-[260px] overflow-auto border-t border-border p-2.5 font-code text-[11.5px] leading-normal">
      {String(text)
        .split("\n")
        .map((line, i) => (
          <span
            key={i}
            className={cn(
              "block min-h-[1.5em] whitespace-pre-wrap",
              line.startsWith("@@")
                ? "italic text-text-3"
                : line.startsWith("+")
                  ? "bg-surface-2 text-text"
                  : line.startsWith("-")
                    ? "text-text-3 line-through decoration-border-strong"
                    : "text-text-2",
            )}
          >
            {line}
          </span>
        ))}
    </pre>
  );
}

function StatusDot({ status }: { status?: string }) {
  const s = status && ["ok", "fail", "running"].includes(status) ? status : null;
  return (
    <span className={cn("wb-dot", s)} title={s ? { ok: "Done", fail: "Failed", running: "Running" }[s] : undefined} />
  );
}

function ListRow({ it, pkey, review }: { it: ListItem; pkey: string; review?: DiffSpec }) {
  const id = `${pkey}/${it.title}`;
  const [open, setOpen] = useState(openRows.has(id));
  const head = (
    <div className="group/row flex min-w-0 items-start gap-2 py-1.5 pl-2.5 pr-1.5">
      {it.status && <StatusDot status={it.status} />}
      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 items-center gap-2">
          <span className="min-w-0 truncate font-code text-[12px] font-medium" title={String(it.title ?? "")}>
            {String(it.title ?? "")}
          </span>
          {it.badge && <Tag>{String(it.badge)}</Tag>}
        </div>
        {it.detail && <div className="mt-px text-[11.5px] text-text-3">{String(it.detail)}</div>}
      </div>
      {it.path && (
        <span
          className="inline-flex shrink-0 items-center opacity-0 transition-opacity duration-100 group-hover/row:opacity-100 group-focus-within/row:opacity-100 [&_button]:opacity-100"
          onClick={(e) => e.stopPropagation()}
        >
          <OpenFolderButton path={parentDir(it.path)} label="Open the folder it's in" />
          <CopyButton value={it.path} />
        </span>
      )}
    </div>
  );
  if (!it.body) return <div className="min-w-0 rounded-sm border border-border bg-bg">{head}</div>;
  const toggle = () => {
    const next = !open;
    setOpen(next);
    if (next) openRows.add(id);
    else openRows.delete(id);
  };
  return (
    <div className="min-w-0 rounded-sm border border-border bg-bg">
      <div
        role="button"
        tabIndex={0}
        aria-expanded={open}
        onClick={toggle}
        onKeyDown={(e) => {
          if ((e.key === "Enter" || e.key === " ") && e.target === e.currentTarget) {
            e.preventDefault();
            toggle();
          }
        }}
        className="cursor-pointer rounded-sm hover:bg-surface"
      >
        {head}
      </div>
      <Reveal open={open}>
        {it.format === "diff" && review && it.review?.path ? (
          <ReviewDiff
            path={it.review.path}
            oldPath={it.review.old_path}
            text={it.body}
            diff={review}
            className="border-t border-border"
          />
        ) : it.format === "diff" ? (
          <Diff text={it.body} />
        ) : (
          <pre className="m-0 max-h-[260px] overflow-y-auto whitespace-pre-wrap border-t border-border p-2.5 font-code text-[11.5px] leading-normal text-text-2 [overflow-wrap:anywhere]">
            {String(it.body)}
          </pre>
        )}
      </Reveal>
    </div>
  );
}

function ListView({ data, pkey }: { data: ListData; pkey: string }) {
  const items = Array.isArray(data.items) ? data.items : [];
  const actions = (Array.isArray(data.actions) ? data.actions : []).filter(
    (a) => a?.label && (a.prompt || a.open === "review"),
  );
  const review =
    data.review && typeof data.review.base === "string"
      ? { base: data.review.base, head: data.review.head ?? null }
      : undefined;
  return (
    <div className="flex flex-col gap-1.5">
      {data.note && <p className="m-0 font-code text-[12px] text-text-2">{String(data.note)}</p>}
      {review && <ReviewBar diff={review} files={items.map((it) => it.review?.path).filter((p): p is string => !!p)} />}
      {!items.length && <Empty>{String(data.empty || "Nothing to show yet.")}</Empty>}
      {items.map((it, i) => (
        <ListRow key={`${it.title}-${i}`} it={it} pkey={pkey} review={review} />
      ))}
      {!!actions.length && (
        <div className="mt-1 flex flex-wrap gap-1.5">
          {actions.map((a, i) =>
            a.open === "review" ? (
              <Button key={i} size="sm" onClick={openReview}>
                <GitCompareArrows />
                {String(a.label)}
              </Button>
            ) : (
              <Button key={i} size="sm" title="Put this in the message box" onClick={() => fillInput(String(a.prompt))}>
                {String(a.label)}
              </Button>
            ),
          )}
        </div>
      )}
    </div>
  );
}

// ---- view: markdown ------------------------------------------------------------------------------------------------

function MarkdownView({ data }: { data: unknown }) {
  const d = data as { markdown?: string; empty?: string } | string;
  const text = typeof d === "string" ? d : d.markdown;
  if (!text) return <Empty>{String((typeof d === "object" && d.empty) || "Nothing to show yet.")}</Empty>;
  return (
    <div className="font-chat text-chat leading-[var(--leading)]">
      <Markdown text={String(text)} />
    </div>
  );
}

// ---- view: structure -----------------------------------------------------------------------------------------------
// Alpha-carbon traces drawn on a canvas: drag to turn, scroll or pinch to zoom, double-click to reset. Predicted
// structures are coloured by pLDDT in the bands AlphaFold DB uses; experimental ones in grey by depth. Each
// structure is [[chain, residue number, residue name, x, y, z, pLDDT or B-factor], ...].

type AtomRow = [string, number, string, number, number, number, number];
interface Structure {
  name: string;
  title?: string;
  source?: string;
  path?: string;
  confidence?: string;
  atoms: AtomRow[];
  summary?: {
    residues?: number;
    chains?: string[];
    mean_plddt?: number;
    share_below_70?: number;
    low_confidence?: string[];
    radius_of_gyration?: number;
  };
}
interface StructureData {
  empty?: string;
  structures?: Structure[];
}

const PLDDT_BANDS = [
  { min: 90, color: "#0053d6", label: "Very high (≥ 90)" },
  { min: 70, color: "#65cbf3", label: "Confident (70–90)" },
  { min: 50, color: "#ffdb13", label: "Low (50–70)" },
  { min: -Infinity, color: "#ff7d45", label: "Very low (< 50)" },
];
const plddtColor = (b: number) => PLDDT_BANDS.find((x) => b >= x.min)!.color;

function StructureView({ data, pkey }: { data: StructureData; pkey: string }) {
  const picked = useWb((s) => s.picked[pkey]);
  const list = Array.isArray(data.structures)
    ? data.structures.filter((s) => Array.isArray(s.atoms) && s.atoms.length)
    : [];
  if (!list.length) return <Empty>{String(data.empty || "No structures yet.")}</Empty>;
  const name = list.some((s) => s.name === picked) ? picked : list[0].name;
  const s = list.find((x) => x.name === name)!;
  const sum = s.summary || {};
  return (
    <div className="flex flex-col gap-2">
      {list.length > 1 ? (
        <Select
          label="Structure"
          size="sm"
          value={name}
          onChange={(v) => pickStructure(pkey, v)}
          options={list.map((x) => ({
            value: x.name,
            label: x.title && x.title !== x.name ? `${x.title} (${x.name})` : x.name,
          }))}
        />
      ) : (
        <div className="text-[13px] font-semibold">{s.title || s.name}</div>
      )}
      <Viewer s={s} />
      <p className="m-0 text-[11.5px] text-text-3">Drag to turn, scroll to zoom, double-click to reset.</p>
      {s.confidence === "plddt" && (
        <div className="grid grid-cols-2 gap-x-2.5 gap-y-[3px] text-[11.5px] text-text-2">
          {PLDDT_BANDS.map((b) => (
            <span key={b.label} className="flex items-center gap-1.5">
              <span className="size-2.5 shrink-0 rounded-[2px]" style={{ background: b.color }} />
              {b.label}
            </span>
          ))}
        </div>
      )}
      <div>
        <Facts
          rows={[
            ["Source", s.source],
            ["Residues", sum.residues],
            ["Chains", (sum.chains || []).join(", ")],
            [
              "Mean pLDDT",
              sum.mean_plddt != null
                ? `${sum.mean_plddt} (${Math.round(100 * (sum.share_below_70 || 0))}% below 70)`
                : null,
            ],
            [
              "Low confidence",
              sum.low_confidence ? (sum.low_confidence.length ? sum.low_confidence.join(", ") : "none") : null,
            ],
            ["Radius of gyration", sum.radius_of_gyration != null ? `${sum.radius_of_gyration} Å` : null],
          ]}
        />
        {s.path && (
          <div className="group/row flex min-w-0 items-center gap-1">
            <code className="tail-cut min-w-0 flex-1 font-code text-[11.5px]" title={s.path}>
              <bdi>{s.path}</bdi>
            </code>
            <span className="inline-flex shrink-0 items-center opacity-0 transition-opacity duration-100 group-hover/row:opacity-100 group-focus-within/row:opacity-100 [&_button]:opacity-100">
              <OpenFolderButton path={parentDir(s.path)} label="Open the folder it's in" />
              <CopyButton value={s.path} />
            </span>
          </div>
        )}
      </div>
    </div>
  );
}

function Viewer({ s }: { s: Structure }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const tip = useRef<HTMLDivElement>(null);
  const theme = useUi((st) => st.look);
  useEffect(() => {
    const c = canvas.current;
    const t = tip.current;
    if (!c || !t) return;
    return drawStructure(c, t, s);
  }, [s, theme]);
  return (
    <div className="relative rounded-sm border border-border bg-bg">
      <canvas
        ref={canvas}
        role="img"
        aria-label={`${s.title || s.name}: alpha-carbon trace`}
        className="block h-[280px] w-full cursor-grab touch-none active:cursor-grabbing"
      />
      <div
        ref={tip}
        hidden
        className="pointer-events-none absolute whitespace-nowrap rounded bg-text px-1.5 py-0.5 font-code text-[11px] text-bg"
      />
    </div>
  );
}

// Draws the trace and wires its pointer handlers; returns a function that takes them off again.
function drawStructure(canvas: HTMLCanvasElement, tip: HTMLDivElement, s: Structure) {
  const atoms = s.atoms.map((a) => ({ chain: a[0], resi: a[1], resn: a[2], x: a[3], y: a[4], z: a[5], b: a[6] }));
  const n = atoms.length;
  const cx = atoms.reduce((t, a) => t + a.x, 0) / n;
  const cy = atoms.reduce((t, a) => t + a.y, 0) / n;
  const cz = atoms.reduce((t, a) => t + a.z, 0) / n;
  for (const a of atoms) {
    a.x -= cx;
    a.y -= cy;
    a.z -= cz;
  }
  // Fit the bulk of the structure, not a stray tail: the distance that 95% of residues are within.
  const dists = atoms.map((a) => Math.hypot(a.x, a.y, a.z)).sort((p, q) => p - q);
  const radius = Math.max(1, dists[Math.min(n - 1, Math.floor(0.95 * n))]);
  // Bonds between neighbouring residues of a chain; a gap in the model breaks the trace.
  const bonds: [number, number][] = [];
  for (let i = 1; i < n; i++) {
    const p = atoms[i - 1];
    const q = atoms[i];
    if (p.chain === q.chain && Math.hypot(p.x - q.x, p.y - q.y, p.z - q.z) < 4.6) bonds.push([i - 1, i]);
  }
  const chains = [...new Set(atoms.map((a) => a.chain))];
  const plddt = s.confidence === "plddt";
  const view = { yaw: 0.6, pitch: -0.35, zoom: 1 };
  let shown: { i: number; sx: number; sy: number; z: number }[] = [];

  function draw() {
    const dpr = window.devicePixelRatio || 1;
    const w = canvas.clientWidth || 280;
    const h = canvas.clientHeight || 280;
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
    }
    const g = canvas.getContext("2d");
    if (!g) return;
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.clearRect(0, 0, w, h);
    const text = getComputedStyle(document.documentElement).getPropertyValue("--text").trim() || "#111";
    const cyaw = Math.cos(view.yaw),
      syaw = Math.sin(view.yaw);
    const cp = Math.cos(view.pitch),
      sp = Math.sin(view.pitch);
    const scale = (0.46 * Math.min(w, h) * view.zoom) / radius;
    shown = atoms.map((a, i) => {
      const x1 = a.x * cyaw + a.z * syaw;
      const z1 = -a.x * syaw + a.z * cyaw;
      const y2 = a.y * cp - z1 * sp;
      const z2 = a.y * sp + z1 * cp;
      return { i, sx: w / 2 + x1 * scale, sy: h / 2 - y2 * scale, z: z2 };
    });
    const segs = bonds.map(([i, j]) => ({ i, j, z: (shown[i].z + shown[j].z) / 2 }));
    segs.sort((p, q) => p.z - q.z);
    g.lineCap = "round";
    for (const seg of segs) {
      const a = shown[seg.i];
      const b = shown[seg.j];
      const depth = (seg.z / radius + 1) / 2; // 0 far .. 1 near
      g.globalAlpha = 0.35 + 0.65 * Math.max(0, Math.min(1, depth));
      g.lineWidth = Math.max(1.2, (1.4 + 2.2 * depth) * Math.min(1.6, Math.sqrt(view.zoom)));
      if (plddt) {
        g.strokeStyle = plddtColor(Math.min(atoms[seg.i].b, atoms[seg.j].b));
      } else {
        // Chains in steps of grey; the theme's text colour for the first.
        const k = chains.indexOf(atoms[seg.i].chain);
        g.strokeStyle = text;
        g.globalAlpha *= 1 - 0.45 * ((k % 3) / 2);
      }
      g.beginPath();
      g.moveTo(a.sx, a.sy);
      g.lineTo(b.sx, b.sy);
      g.stroke();
    }
    g.globalAlpha = 1;
    // A lone residue (or a structure with no bonds) still shows as dots.
    if (!bonds.length) {
      g.fillStyle = text;
      for (const a of shown) {
        g.beginPath();
        g.arc(a.sx, a.sy, 2, 0, 2 * Math.PI);
        g.fill();
      }
    }
  }

  let drag: { x: number; y: number; yaw: number; pitch: number } | null = null;
  const down = (e: PointerEvent) => {
    drag = { x: e.clientX, y: e.clientY, yaw: view.yaw, pitch: view.pitch };
    canvas.setPointerCapture(e.pointerId);
    tip.hidden = true;
  };
  const move = (e: PointerEvent) => {
    if (drag) {
      view.yaw = drag.yaw + (e.clientX - drag.x) * 0.01;
      view.pitch = Math.max(-1.55, Math.min(1.55, drag.pitch + (e.clientY - drag.y) * 0.01));
      draw();
      return;
    }
    const r = canvas.getBoundingClientRect();
    const mx = e.clientX - r.left;
    const my = e.clientY - r.top;
    let best: (typeof shown)[number] | null = null;
    for (const p of shown) {
      const d = Math.hypot(p.sx - mx, p.sy - my);
      if (d < 7 && (!best || p.z > best.z)) best = p;
    }
    if (!best) {
      tip.hidden = true;
      return;
    }
    const a = atoms[best.i];
    tip.textContent = `${a.chain}:${a.resn} ${a.resi}  ·  ${plddt ? "pLDDT" : "B"} ${a.b}`;
    tip.style.left = `${Math.min(best.sx + 10, r.width - 140)}px`;
    tip.style.top = `${Math.max(best.sy - 26, 2)}px`;
    tip.hidden = false;
  };
  const end = () => (drag = null);
  const leave = () => (tip.hidden = true);
  const wheel = (e: WheelEvent) => {
    e.preventDefault();
    view.zoom = Math.max(0.3, Math.min(8, view.zoom * Math.exp(-e.deltaY * 0.0015)));
    draw();
  };
  const reset = () => {
    Object.assign(view, { yaw: 0.6, pitch: -0.35, zoom: 1 });
    draw();
  };
  canvas.addEventListener("pointerdown", down);
  canvas.addEventListener("pointermove", move);
  canvas.addEventListener("pointerup", end);
  canvas.addEventListener("pointercancel", end);
  canvas.addEventListener("pointerleave", leave);
  canvas.addEventListener("wheel", wheel, { passive: false });
  canvas.addEventListener("dblclick", reset);
  const ro = typeof ResizeObserver === "function" ? new ResizeObserver(draw) : null;
  ro?.observe(canvas);
  draw();
  return () => {
    canvas.removeEventListener("pointerdown", down);
    canvas.removeEventListener("pointermove", move);
    canvas.removeEventListener("pointerup", end);
    canvas.removeEventListener("pointercancel", end);
    canvas.removeEventListener("pointerleave", leave);
    canvas.removeEventListener("wheel", wheel);
    canvas.removeEventListener("dblclick", reset);
    ro?.disconnect();
  };
}
