import {
  Bot,
  CalendarClock,
  Contrast,
  FolderKanban,
  MessagesSquare,
  Moon,
  PanelLeftClose,
  PanelLeftOpen,
  SlidersHorizontal,
  Sun,
} from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { shortcutLabel } from "@/lib/shortcuts";
import { IS_MAC } from "@/lib/transport";
import { useUi } from "@/store/ui";
import { cycleTheme, openSettings, railConversations, railPage, useApp } from "@/store/app";
import { Mark } from "./Mark";
import { RAIL_TIP_DELAY, railButtonClass, RailName, railTip, useRailExpanded } from "./railParts";
import { NotificationsRailButton } from "./Notifications";
import { WaitingRailButton } from "./Threads";
import { LightsPlate, useClassicMacLights, useGlassMacLights } from "./WindowButtons";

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

// Global navigation only. Workbench views belong to the session's right-side ViewStrip and Open a view menu.
// Narrow, each icon names itself on hover; expanded, each shows its name beside it.
export function Rail() {
  const [expanded, setExpanded] = useRailExpanded();
  const sidebarOpen = useApp((s) => s.sidebarOpen);
  const classicLights = useClassicMacLights();
  const glassLights = useGlassMacLights();
  const page = useApp((s) => s.page?.kind);
  const theme = useUi((s) => s.look.theme);
  const themeWord = theme === "system" ? "System" : theme === "light" ? "Light" : "Dark";
  const onChat = !page;
  return (
    <div
      className={cn(
        "appearance-pane flex shrink-0 flex-col border-r border-border bg-side transition-[width] duration-150",
        expanded ? "w-[184px]" : glassLights ? "w-[84px]" : "w-[52px]",
        // AppKit controls end around x=78; the rail starts at x=6 in Glass. Reserve this footprint immediately
        // on leaving fullscreen, even while the ordinary rail-width transition is running.
        glassLights && "min-w-[84px]",
      )}
    >
      {/* Native macOS traffic lights share this existing title row. Glass reserves their footprint within the
          rail itself; narrow Classic keeps its original shared corner plate. Neither adds a second title row. */}
      <div
        data-tauri-drag-region="deep"
        className={cn("flex h-11 shrink-0 items-center border-b border-border", expanded ? "px-4" : "justify-center")}
      >
        {glassLights ? null : classicLights ? expanded ? null : <LightsPlate /> : <Mark />}
      </div>
      <nav
        aria-label="Leeway"
        className={cn(
          "flex min-h-0 flex-1 flex-col gap-1 overflow-y-auto overflow-x-hidden py-2",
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
          name="Spaces"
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
          name="Scheduled"
          expanded={expanded}
          active={page === "scheduled" || page === "schedule"}
          onClick={() => railPage("scheduled")}
        >
          <CalendarClock />
        </RailButton>
        <div className="flex-1" />
        <WaitingRailButton expanded={expanded} />
        <NotificationsRailButton expanded={expanded} />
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
