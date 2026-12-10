import {
  Activity as ActivityIcon,
  Atom,
  CalendarClock,
  Contrast,
  FileText,
  FlaskConical,
  FolderKanban,
  FolderTree,
  GitCompare,
  LayoutPanelLeft,
  ListChecks,
  MessagesSquare,
  Moon,
  Plus,
  Puzzle,
  SlidersHorizontal,
  Sun,
  SquareTerminal,
  type LucideIcon,
} from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { lookOf } from "@/lib/appearance";
import type { PanelInfo, WorkbenchInfo } from "@/lib/types";
import { cycleTheme, openSettings, railConversations, railNew, railPage, setRightPanel, showPage, useApp } from "@/store/app";
import { choosePanel, showWorkbench, useWb } from "@/store/workbench";
import { Mark } from "./Mark";
import { macLights } from "./WindowButtons";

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
  [/change|diff|review/, GitCompare],
  [/test/, FlaskConical],
  [/struct|protein|fold|molec/, Atom],
  [/job|task|queue/, ListChecks],
  [/file|tree|explor/, FolderTree],
  [/term|shell|console/, SquareTerminal],
  [/doc|note|read/, FileText],
  [/activ|log|event/, ActivityIcon],
];

export function panelIcon(p: PanelInfo): LucideIcon {
  const words = `${p.id} ${p.title}`.toLowerCase();
  return PANEL_ICONS.find(([re]) => re.test(words))?.[1] || LayoutPanelLeft;
}

// A workbench panel from the rail: the workbench panel on the right, showing that panel, beside the chat.
function openPanel(w: WorkbenchInfo, p: PanelInfo) {
  const s = useApp.getState();
  if (s.page) showPage(null);
  showWorkbench(w.name);
  choosePanel(w.name, p.id);
  setRightPanel("workbench");
}

// The strip of icons on the left that is always there: Conversations (with the list of conversations beside the
// chat) and a new one, Projects, Scheduled, Plugins and skills, then the panels of the open session's workbenches; theme and
// Settings at the foot.
export function Rail() {
  const sidebarOpen = useApp((s) => s.sidebarOpen);
  const page = useApp((s) => s.page?.kind);
  const right = useApp((s) => s.right);
  const worker = useApp((s) => s.worker);
  const benches = useWb((s) => s.session);
  const current = useWb((s) => s.current);
  const shownPanel = useWb((s) => s.panel);
  const theme = lookOf(useApp((s) => s.info?.settings?.appearance)).theme;
  const themeWord = theme === "system" ? "follow the system" : theme;
  const onChat = !page;
  const currentBench = benches.find((w) => w.name === current) || benches[0];
  const items = worker ? benches.flatMap((w) => w.panels.map((p) => ({ w, p }))) : [];
  return (
    <div className="flex w-[52px] shrink-0 flex-col border-r border-border bg-side">
      {/* The rail's piece of the title bar: the mark, or on a Mac the room for the traffic lights. */}
      <div data-tauri-drag-region="deep" className="flex h-11 shrink-0 items-center justify-center border-b border-border">
        {macLights() ? null : <Mark />}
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
        <RailButton label="Scheduled" active={page === "scheduled" || page === "schedule"} onClick={() => railPage("scheduled")}>
          <CalendarClock />
        </RailButton>
        <RailButton label="Plugins and skills" active={page === "extensions"} onClick={() => railPage("extensions")}>
          <Puzzle />
        </RailButton>
        {!!items.length && <div aria-hidden className="my-1.5 w-[22px] shrink-0 border-t border-border" />}
        {items.map(({ w, p }) => {
          const Icon = panelIcon(p);
          const picked = shownPanel[w.name] || w.panels[0]?.id;
          const active = onChat && right === "workbench" && currentBench?.name === w.name && (w.layout === "stack" || picked === p.id);
          return (
            <RailButton key={`${w.name}/${p.id}`} label={`${w.title}: ${p.title}`} active={active} onClick={() => (active ? setRightPanel(null) : openPanel(w, p))}>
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
