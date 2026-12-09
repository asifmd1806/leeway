import { Bookmark, Command, Contrast, FolderKanban, Moon, PanelLeft, Plus, SlidersHorizontal, Sun } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { lookOf } from "@/lib/appearance";
import { cycleTheme, openSettings, railNew, railPage, toggleSidebar, useApp } from "@/store/app";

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

// The strip of icons on the left that is always there.
export function Rail() {
  const sidebarOpen = useApp((s) => s.sidebarOpen);
  const page = useApp((s) => s.page?.kind);
  const theme = lookOf(useApp((s) => s.info?.settings?.appearance)).theme;
  const themeWord = theme === "system" ? "follow the system" : theme;
  return (
    <nav aria-label="Leeway" className="flex w-[52px] shrink-0 flex-col items-center gap-1 border-r border-border bg-side py-3">
      <div className="mb-1.5">
        <RailButton label={`${sidebarOpen ? "Hide" : "Show"} sessions (${mod}B)`} active={sidebarOpen} onClick={toggleSidebar}>
          <PanelLeft />
        </RailButton>
      </div>
      <RailButton label="New chat" onClick={() => void railNew()}>
        <Plus />
      </RailButton>
      <RailButton label="Projects" active={page === "all" || page === "project"} onClick={() => railPage("all")}>
        <FolderKanban />
      </RailButton>
      <RailButton label="Bookmarks" active={page === "bookmarks"} onClick={() => railPage("bookmarks")}>
        <Bookmark />
      </RailButton>
      <RailButton label={`Commands (${mod}K)`} onClick={() => useApp.setState({ palette: true })}>
        <Command />
      </RailButton>
      <div className="flex-1" />
      <RailButton label={`Theme: ${themeWord} (click to change)`} onClick={cycleTheme}>
        {theme === "light" ? <Sun /> : theme === "dark" ? <Moon /> : <Contrast />}
      </RailButton>
      <RailButton label={`Settings (${mod},)`} onClick={() => void openSettings()}>
        <SlidersHorizontal />
      </RailButton>
    </nav>
  );
}
