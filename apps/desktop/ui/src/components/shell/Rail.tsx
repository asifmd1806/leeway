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
import { navigationIconClass } from "@/lib/navigationIcons";
import { shortcutLabel } from "@/lib/shortcuts";
import { IS_MAC } from "@/lib/transport";
import { useUi } from "@/store/ui";
import { cycleTheme, openSettings, railConversations, railPage, useApp } from "@/store/app";
import { RAIL_TIP_DELAY, railButtonClass, RailName, railTip, useRailExpanded } from "./railParts";
import { NotificationsRailButton } from "./Notifications";
import { WaitingRailButton } from "./Threads";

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
  const page = useApp((s) => s.page?.kind);
  const theme = useUi((s) => s.look.theme);
  const themeWord = theme === "system" ? "System" : theme === "light" ? "Light" : "Dark";
  const onChat = !page;
  const navigation = useApp((s) => s.navigation);
  return (
    <div
      className={cn(
        "appearance-pane flex shrink-0 flex-col border-r border-border bg-side transition-[width] duration-150",
        expanded ? "w-[184px]" : "w-[52px]",
      )}
    >
      <nav
        aria-label="Leeway"
        className={cn(
          "flex min-h-0 flex-1 flex-col gap-1 overflow-y-auto overflow-x-hidden py-2",
          expanded ? "items-stretch px-2" : "items-center",
        )}
      >
        {/* Like the other icons, it is lit while what it shows is on screen: the chat with its list of conversations. */}
        <RailButton
          name="Chats"
          tip={railTip("Chats", shortcutLabel("sessions", IS_MAC))}
          expanded={expanded}
          active={sidebarOpen && (page === "chats" || (onChat && navigation === "conversations"))}
          onClick={railConversations}
        >
          <MessagesSquare className={navigationIconClass("blue")} />
        </RailButton>
        <RailButton
          name="Spaces"
          expanded={expanded}
          active={page === "all" || page === "space" || (onChat && navigation === "spaces")}
          onClick={() => railPage("all")}
        >
          <FolderKanban className={navigationIconClass("green")} />
        </RailButton>
        <RailButton
          name="Bots"
          expanded={expanded}
          active={page === "bots" || page === "bot" || (onChat && navigation === "bots")}
          onClick={() => railPage("bots")}
        >
          <Bot className={navigationIconClass("violet")} />
        </RailButton>
        <RailButton
          name="Scheduled"
          expanded={expanded}
          active={page === "scheduled" || page === "schedule"}
          onClick={() => railPage("scheduled")}
        >
          <CalendarClock className={navigationIconClass("orange")} />
        </RailButton>
        <WaitingRailButton expanded={expanded} />
        <NotificationsRailButton expanded={expanded} />
        <div className="flex-1" />
        <RailButton name={expanded ? "Collapse" : "Expand"} expanded={expanded} onClick={() => setExpanded((e) => !e)}>
          {expanded ? (
            <PanelLeftClose className={navigationIconClass("slate")} />
          ) : (
            <PanelLeftOpen className={navigationIconClass("slate")} />
          )}
        </RailButton>
        <RailButton name="Theme" tip={`Theme: ${themeWord}`} extra={themeWord} expanded={expanded} onClick={cycleTheme}>
          {theme === "light" ? (
            <Sun className={navigationIconClass("amber")} />
          ) : theme === "dark" ? (
            <Moon className={navigationIconClass("violet")} />
          ) : (
            <Contrast className={navigationIconClass("teal")} />
          )}
        </RailButton>
        <RailButton
          name="Settings"
          tip={railTip("Settings", shortcutLabel("settings", IS_MAC))}
          expanded={expanded}
          onClick={() => void openSettings()}
        >
          <SlidersHorizontal className={navigationIconClass("blue")} />
        </RailButton>
      </nav>
    </div>
  );
}
