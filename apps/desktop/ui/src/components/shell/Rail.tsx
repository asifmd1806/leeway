import {
  Activity as ActivityIcon,
  Atom,
  Beaker,
  BookOpen,
  Bot,
  CalendarClock,
  ClipboardCheck,
  Contrast,
  Crosshair,
  FileText,
  FlaskConical,
  FolderKanban,
  FolderTree,
  GitCompare,
  Hash,
  LayoutPanelLeft,
  Library,
  ListChecks,
  MessagesSquare,
  Moon,
  PanelLeftClose,
  PanelLeftOpen,
  ShieldAlert,
  SlidersHorizontal,
  Sun,
  SquareTerminal,
  type LucideIcon,
} from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { shortcutLabel } from "@/lib/shortcuts";
import { IS_MAC } from "@/lib/transport";
import { useUi } from "@/store/ui";
import type { PanelInfo } from "@/lib/types";
import { cycleTheme, openSettings, railConversations, railPage, setRightPanel, useApp } from "@/store/app";
import { openView, usePanelTabs, useWb, viewKinds, viewTip, type ViewKind } from "@/store/workbench";
import { Mark } from "./Mark";
import { RAIL_TIP_DELAY, railButtonClass, RailName, railTip, useRailExpanded } from "./railParts";
import { NotificationsRailButton } from "./Notifications";
import { WaitingRailButton } from "./Threads";
import { LightsPlate, useMacLights } from "./WindowButtons";

function RailButton({
  name,
  tip,
  extra,
  expanded,
  active,
  onClick,
  children,
}: {
  name: string;
  /** The tooltip while the rail is narrow; the name unless said. */
  tip?: ReactNode;
  /** Shown at the row's end while the rail is expanded. */
  extra?: ReactNode;
  expanded: boolean;
  active?: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <Tip label={expanded ? null : (tip ?? name)} side="right" delay={RAIL_TIP_DELAY}>
      <Button
        variant="ghost"
        size="rail"
        aria-label={name}
        aria-pressed={active}
        onClick={onClick}
        className={railButtonClass(expanded, active)}
      >
        {children}
        {expanded && <RailName name={name} extra={extra} />}
      </Button>
    </Tip>
  );
}

// An icon for a workbench panel, by the words in its id or title; panels of unknown kinds get a plain panel icon.
const PANEL_ICONS: [RegExp, LucideIcon][] = [
  [/change|diff|review|git/, GitCompare],
  [/experiment/, Beaker],
  [/test/, FlaskConical],
  [/struct|fold|molec/, Atom],
  [/job|task|queue/, ListChecks],
  [/file|tree|explor/, FolderTree],
  [/term|shell|console/, SquareTerminal],
  [/librar/, Library],
  [/paper/, BookOpen],
  [/report/, FileText],
  [/vuln|exploit|cve/, ShieldAlert],
  [/doc|note|read/, FileText],
  [/activ|log|event/, ActivityIcon],
  [/engagement|scope/, Crosshair],
  [/assess|finding/, ClipboardCheck],
];

export function panelIcon(p: PanelInfo): LucideIcon {
  const words = `${p.id} ${p.title}`.toLowerCase();
  return PANEL_ICONS.find(([re]) => re.test(words))?.[1] || LayoutPanelLeft;
}

// The strip of icons on the left that is always there: Conversations (with the list of conversations beside the
// chat), Projects, Bots, Scheduled, what waits on you, bots' notifications, then the open session's workbench panels (the app's own Files,
// Artifacts and Terminal, and Dev's Changes and Tests, are only in the side panel); expand, theme and Settings at the
// foot. Narrow, each icon names itself on hover; expanded, each shows its name beside it.
export function Rail() {
  const [expanded, setExpanded] = useRailExpanded();
  const sidebarOpen = useApp((s) => s.sidebarOpen);
  const lights = useMacLights();
  const page = useApp((s) => s.page?.kind);
  const right = useApp((s) => s.right);
  const worker = useApp((s) => s.worker);
  const benches = useWb((s) => s.session);
  const { active: tab } = usePanelTabs();
  const theme = useUi((s) => s.look.theme);
  const themeWord = theme === "system" ? "System" : theme === "light" ? "Light" : "Dark";
  const onChat = !page;
  const items: ViewKind[] = worker
    ? viewKinds(benches).filter((k) => k.workbench.name && k.workbench.name !== "dev")
    : [];
  return (
    <div
      className={cn(
        "appearance-pane flex shrink-0 flex-col border-r border-border bg-side transition-[width] duration-150",
        expanded ? "w-[184px]" : "w-[52px]",
      )}
    >
      {/* The rail's piece of the title bar: the mark, or on a Mac the traffic lights. Narrow, the rail is too slim for
          them, so they get their own corner of the bar; expanded, they fit in it. */}
      <div
        data-tauri-drag-region="deep"
        className={cn(
          "flex h-11 shrink-0 items-center border-b border-border",
          expanded ? "px-[17px]" : "justify-center",
        )}
      >
        {lights ? expanded ? null : <LightsPlate /> : <Mark />}
      </div>
      <nav
        aria-label="Leeway"
        className={cn(
          "flex min-h-0 flex-1 flex-col gap-1 overflow-y-auto overflow-x-hidden py-2.5",
          expanded ? "items-stretch px-2" : "items-center",
        )}
      >
        {/* Like the other icons, it is lit while what it shows is on screen: the chat with its list of conversations. */}
        <RailButton
          name="Conversations"
          tip={railTip("Conversations", shortcutLabel("sessions", IS_MAC))}
          expanded={expanded}
          active={onChat && sidebarOpen}
          onClick={railConversations}
        >
          <MessagesSquare />
        </RailButton>
        <RailButton
          name="Projects"
          expanded={expanded}
          active={page === "all" || page === "project"}
          onClick={() => railPage("all")}
        >
          <FolderKanban />
        </RailButton>
        <RailButton
          name="Bots"
          expanded={expanded}
          active={page === "bots" || page === "bot"}
          onClick={() => railPage("bots")}
        >
          <Bot />
        </RailButton>
        <RailButton
          name="Channels"
          expanded={expanded}
          active={page === "channels"}
          onClick={() => railPage("channels")}
        >
          <Hash />
        </RailButton>
        <RailButton
          name="Scheduled"
          expanded={expanded}
          active={page === "scheduled" || page === "schedule"}
          onClick={() => railPage("scheduled")}
        >
          <CalendarClock />
        </RailButton>
        <WaitingRailButton expanded={expanded} />
        <NotificationsRailButton expanded={expanded} />
        {!!items.length && (
          <div
            aria-hidden
            className={cn("my-1.5 shrink-0 border-t border-border", expanded ? "mx-[9px]" : "w-[22px]")}
          />
        )}
        {items.map((k) => {
          const Icon = k.panel ? panelIcon(k.panel) : LayoutPanelLeft;
          const active =
            onChat &&
            right === "workbench" &&
            !!tab &&
            (tab.id === k.id || (tab.kind === "terminal" && k.view === "terminal"));
          const title = k.view === "terminal" ? "Terminal" : k.title;
          return (
            <RailButton
              key={k.id}
              name={title}
              tip={viewTip(k, title)}
              expanded={expanded}
              active={active}
              onClick={() => (active ? setRightPanel(null) : void openView(k))}
            >
              <Icon />
            </RailButton>
          );
        })}
        <div className="flex-1" />
        <RailButton name={expanded ? "Collapse" : "Expand"} expanded={expanded} onClick={() => setExpanded((e) => !e)}>
          {expanded ? <PanelLeftClose /> : <PanelLeftOpen />}
        </RailButton>
        <RailButton name="Theme" tip={`Theme: ${themeWord}`} extra={themeWord} expanded={expanded} onClick={cycleTheme}>
          {theme === "light" ? <Sun /> : theme === "dark" ? <Moon /> : <Contrast />}
        </RailButton>
        <RailButton
          name="Settings"
          tip={railTip("Settings", shortcutLabel("settings", IS_MAC))}
          expanded={expanded}
          onClick={() => void openSettings()}
        >
          <SlidersHorizontal />
        </RailButton>
      </nav>
    </div>
  );
}
