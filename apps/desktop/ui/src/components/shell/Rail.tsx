import { CalendarClock, Contrast, FolderKanban, MessagesSquare, Moon, Plus, Puzzle, SlidersHorizontal, Sun } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { lookOf } from "@/lib/appearance";
import { cycleTheme, openSettings, railConversations, railNew, railPage, useApp } from "@/store/app";
import { Mark } from "./Mark";
import { WaitingRailButton } from "./Threads";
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

// The strip of icons on the left that is always there: Conversations (with the list of conversations beside the
// chat) and a new one, Projects, Scheduled, Plugins and skills, what waits on you, theme and Settings at the foot. The session's
// views (Files, Artifacts, Terminal and its workbench's) are in the side panel on the right.
export function Rail() {
  const sidebarOpen = useApp((s) => s.sidebarOpen);
  const page = useApp((s) => s.page?.kind);
  const theme = lookOf(useApp((s) => s.info?.settings?.appearance)).theme;
  const themeWord = theme === "system" ? "follow the system" : theme;
  const onChat = !page;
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
        <WaitingRailButton />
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
