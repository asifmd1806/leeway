import { X } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { ResizeHandle } from "@/components/ui/resize-handle";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { ownWindowButtons, WindowButtons } from "@/components/shell/WindowButtons";
import { setRightPanel, useApp } from "@/store/app";
import { useWb } from "@/store/workbench";
import { usePanelWidth } from "@/store/panelWidth";
import { WorkbenchPanel } from "./Workbench";

// Whether the panel on the right is showing: it is the workbench panel, so it waits for a workbench, and it doesn't
// show over a page.
export function usePanelShown() {
  const right = useApp((s) => s.right);
  const page = useApp((s) => !!s.page);
  const benches = useWb((s) => s.session.length);
  return !page && right === "workbench" && benches > 0;
}

// The panel on the right of a session: the views of its workbenches. (The session's activity is a drawer over the
// chat, see Activity.tsx.)
export function RightPanel() {
  return <WorkbenchPanel />;
}

// The workbench panel's frame. Its bar is the right-hand piece of the window's title bar, level with the bar over the
// chat: `lead` (the workbench switcher), a tab for each of the workbench's panels, its own tools (Refresh), the close
// button and, on Windows and Linux, the window's buttons. Under it, a body that scrolls, or with `fill` one that the
// view fills and scrolls itself (Files, Terminal). Its left edge can be dragged to trade width with the chat
// (double-click puts it back).
export function PanelFrame({ label, lead, tabs, tools, closeLabel, fill, children }: {
  label: string;
  lead?: ReactNode;
  tabs: PanelTab[];
  tools?: ReactNode;
  closeLabel: string;
  fill?: boolean;
  children: ReactNode;
}) {
  const sidebarOpen = useApp((s) => s.sidebarOpen);
  const width = usePanelWidth((s) => s.widths[label]);
  return (
    <aside
      aria-label={label}
      className={cn(
        "relative flex h-full w-[340px] flex-col border-l border-border bg-side",
        sidebarOpen && !width && "max-[1100px]:w-[290px]",
        "max-[900px]:shadow-[0_0_24px_var(--backdrop)]",
      )}
      style={width ? { width } : undefined}
    >
      <ResizeHandle panel={label} edge="left" label="Resize the workbench panel" />
      <div data-tauri-drag-region="deep" className="@container/bar flex h-11 shrink-0 select-none items-center gap-1 border-b border-border pl-2 pr-1.5">
        {lead}
        {tabs.length ? <PanelTabs label={label} tabs={tabs} /> : null}
        <span className="flex-1" />
        {tools}
        <Tip label={closeLabel}>
          <Button variant="ghost" size="icon" aria-label={closeLabel} onClick={() => setRightPanel(null)}>
            <X />
          </Button>
        </Tip>
        {ownWindowButtons() ? <WindowButtons /> : null}
      </div>
      <div className={cn("min-h-0 flex-1 text-[13px]", fill ? "overflow-hidden" : "overflow-y-auto")}>{children}</div>
    </aside>
  );
}

export type PanelTab = { id: string; label: string; icon: ReactNode; tip?: string; selected: boolean; onSelect: () => void };

// A panel's tabs, in the bar above it. With many, or in a narrow panel (Windows and Linux put the window's buttons in
// this bar too), the tabs show their icons alone, named by their tips, and the row scrolls sideways.
function PanelTabs({ label, tabs }: { label: string; tabs: PanelTab[] }) {
  const words = tabs.length > 3 ? "hidden" : ownWindowButtons() ? "@max-[400px]/bar:hidden" : "@max-[250px]/bar:hidden";
  return (
    <div role="tablist" aria-label={label} className="flex min-w-0 items-center gap-0.5 overflow-x-auto rounded-md bg-surface-2 p-[3px] [scrollbar-width:none]">
      {tabs.map((t) => (
        <Tip key={t.id} label={t.tip || t.label}>
          <button
            type="button"
            role="tab"
            aria-selected={t.selected}
            aria-label={t.label}
            onClick={t.onSelect}
            className={cn(
              "flex shrink-0 items-center gap-1.5 whitespace-nowrap rounded-[5px] px-2 py-[3px] text-[12.5px] font-medium text-text-2 [&_svg]:size-3.5 [&_svg]:shrink-0",
              t.selected ? "bg-bg text-text shadow-sm" : "hover:text-text",
            )}
          >
            {t.icon}
            <span className={cn("max-w-[140px] truncate", !t.selected && words)}>{t.label}</span>
          </button>
        </Tip>
      ))}
    </div>
  );
}
