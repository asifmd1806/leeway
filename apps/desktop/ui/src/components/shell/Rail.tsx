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
  LayoutPanelLeft,
  Library,
  ListChecks,
  MessagesSquare,
  Moon,
  Plus,
  Puzzle,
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
import { useUi } from "@/store/ui";
import type { PanelInfo } from "@/lib/types";
import { cycleTheme, openSettings, railConversations, railNew, railPage, setRightPanel, useApp } from "@/store/app";
import { openView, usePanelTabs, useWb, viewKinds, viewTip, type ViewKind } from "@/store/workbench";
import { Mark } from "./Mark";
import { WaitingRailButton } from "./Threads";
import { useMacLights } from "./WindowButtons";

const mod = /Mac|iPhone|iPad/.test(navigator.platform) ? "⌘" : "Ctrl+";

function RailButton({ label, active, onClick, children }: { label: string; active?: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <Tip label={label} side="right">
      <Button
        variant="ghost"
        size="rail"
        aria-label={label}
        aria-pressed={active}
        onClick={onClick}
        className={cn("rounded-sm", active && "bg-surface-2 text-text")}
      >
        {children}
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
// chat) and a new one, Projects, Scheduled, Plugins and skills, what waits on you, then the open session's workbench
// panels (the app's own Files, Artifacts and Terminal, and Dev's Changes and Tests, are only in the side panel); theme
// and Settings at the foot.
export function Rail() {
  const sidebarOpen = useApp((s) => s.sidebarOpen);
  const lights = useMacLights();
  const page = useApp((s) => s.page?.kind);
  const right = useApp((s) => s.right);
  const worker = useApp((s) => s.worker);
  const benches = useWb((s) => s.session);
  const { active: tab } = usePanelTabs();
  const theme = useUi((s) => s.look.theme);
  const themeWord = theme === "system" ? "follow the system" : theme;
  const onChat = !page;
  const items: ViewKind[] = worker ? viewKinds(benches).filter((k) => k.workbench.name && k.workbench.name !== "dev") : [];
  return (
    <div className="flex w-[52px] shrink-0 flex-col border-r border-border bg-side">
      {/* The rail's piece of the title bar: the mark, or on a Mac the room for the traffic lights. */}
      <div data-tauri-drag-region="deep" className="flex h-11 shrink-0 items-center justify-center border-b border-border">
        {lights ? null : <Mark />}
      </div>
      <nav aria-label="Leeway" className="flex min-h-0 flex-1 flex-col items-center gap-1 overflow-y-auto py-2.5">
        <RailButton label={onChat ? `${sidebarOpen ? "Hide" : "Show"} conversations (${mod}B)` : "Conversations"} active={onChat} onClick={railConversations}>
          <MessagesSquare />
        </RailButton>
        <RailButton label="New conversation" onClick={() => void railNew()}>
          <Plus />
        </RailButton>
        <RailButton label="Projects" active={page === "all" || page === "project"} onClick={() => railPage("all")}>
          <FolderKanban />
        </RailButton>
        <RailButton label="Bots" active={page === "bots" || page === "bot"} onClick={() => railPage("bots")}>
          <Bot />
        </RailButton>
        <RailButton label="Scheduled" active={page === "scheduled" || page === "schedule"} onClick={() => railPage("scheduled")}>
          <CalendarClock />
        </RailButton>
        <RailButton label="Plugins and skills" active={page === "extensions"} onClick={() => railPage("extensions")}>
          <Puzzle />
        </RailButton>
        <WaitingRailButton />
        {!!items.length && <div aria-hidden className="my-1.5 w-[22px] shrink-0 border-t border-border" />}
        {items.map((k) => {
          const Icon = k.panel ? panelIcon(k.panel) : LayoutPanelLeft;
          const active = onChat && right === "workbench" && !!tab && (tab.id === k.id || (tab.kind === "terminal" && k.view === "terminal"));
          return (
            <RailButton key={k.id} label={viewTip(k, k.view === "terminal" ? "Terminal" : k.title)} active={active} onClick={() => (active ? setRightPanel(null) : void openView(k))}>
              <Icon />
            </RailButton>
          );
        })}
        <div className="flex-1" />
        <RailButton label={`Theme: ${themeWord} (click to change)`} onClick={cycleTheme}>
          {theme === "light" ? <Sun /> : theme === "dark" ? <Moon /> : <Contrast />}
        </RailButton>
        <RailButton label={`Settings (${mod},)`} onClick={() => void openSettings()}>
          <SlidersHorizontal />
        </RailButton>
      </nav>
    </div>
  );
}
