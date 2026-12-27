import { Maximize2, Minimize2, X } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { ResizeHandle } from "@/components/ui/resize-handle";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { LIGHTS_PAD, ownWindowButtons, useLightsBesideRail, WindowButtons } from "@/components/shell/WindowButtons";
import { setRightPanel, togglePanelMaximized, useApp } from "@/store/app";
import { usePanelWidth } from "@/store/panelWidth";
import { WorkbenchPanel } from "./Workbench";

// Whether the panel on the right is showing: it is a session's side panel, so it waits for a session (every session
// has one, with or without a workbench), and it doesn't show over a page.
export function usePanelShown() {
  const right = useApp((s) => s.right);
  const page = useApp((s) => !!s.page);
  const open = useApp((s) => !!s.worker);
  return !page && right === "workbench" && open;
}

// The panel on the right of a session: the app's Files and Terminal, and its workbench's views. (The session's
// activity is a drawer over the chat, see Activity.tsx.)
export function RightPanel() {
  return <WorkbenchPanel />;
}

// The side panel's frame. Its bar is the right-hand piece of the window's title bar, level with the bar over the
// chat: `bar` (the open views' tabs), its own tools (New view, Refresh), the close button and, on Windows and Linux,
// the window's buttons. Under it, the body, which the panel's content fills and scrolls itself. Its left edge can be
// dragged to trade width with the chat (double-click puts it back). Its maximise button makes it fill the window and
// hides the chat, for every workbench; the same button, or closing the panel, brings the chat back.
export function PanelFrame({
  label,
  bar,
  tools,
  closeLabel,
  children,
}: {
  label: string;
  bar?: ReactNode;
  tools?: ReactNode;
  closeLabel: string;
  children: ReactNode;
}) {
  const sidebarOpen = useApp((s) => s.sidebarOpen);
  const width = usePanelWidth((s) => s.widths[label]);
  const maximized = useApp((s) => s.panelMaximized);
  const maxLabel = maximized ? "Show the chat" : "Maximise";
  // Maximised with the conversations list closed, the panel sits beside the rail, so on a Mac its bar starts past the
  // traffic lights' corner.
  const lights = useLightsBesideRail() && maximized && !sidebarOpen;
  return (
    <aside
      aria-label={label}
      className={cn(
        "appearance-pane relative flex h-full flex-col border-l border-border bg-side",
        maximized ? "w-full" : "w-[340px]",
        !maximized && sidebarOpen && !width && "max-[1100px]:w-[290px]",
        !maximized && "max-[900px]:shadow-[0_0_24px_var(--backdrop)]",
      )}
      style={width && !maximized ? { width } : undefined}
    >
      {maximized ? null : <ResizeHandle panel={label} edge="left" label="Resize the side panel" />}
      <div
        data-tauri-drag-region="deep"
        className={cn(
          "flex h-11 shrink-0 select-none items-center gap-1 border-b border-border pr-1.5",
          lights ? LIGHTS_PAD : "pl-1.5",
        )}
      >
        <div className="flex min-w-0 flex-1 items-center">{bar}</div>
        {tools}
        <Tip label={maxLabel}>
          <Button
            variant="ghost"
            size="icon"
            aria-label={maxLabel}
            aria-pressed={maximized}
            onClick={togglePanelMaximized}
          >
            {maximized ? <Minimize2 /> : <Maximize2 />}
          </Button>
        </Tip>
        <Tip label={closeLabel}>
          <Button variant="ghost" size="icon" aria-label={closeLabel} onClick={() => setRightPanel(null)}>
            <X />
          </Button>
        </Tip>
        {ownWindowButtons() ? <WindowButtons /> : null}
      </div>
      <div className="min-h-0 flex-1 overflow-hidden text-[13px]">{children}</div>
    </aside>
  );
}
