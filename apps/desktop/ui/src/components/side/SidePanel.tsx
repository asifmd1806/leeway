import { X } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { ownWindowButtons, WindowButtons } from "@/components/shell/WindowButtons";
import { setRightPanel, useApp } from "@/store/app";
import { useWb } from "@/store/workbench";
import { setPanelWidth, usePanelWidth } from "@/store/panelWidth";
import { Activity } from "./Activity";
import { WorkbenchPanel } from "./Workbench";

// Whether the panel on the right is showing: the activity panel waits for the session itself (a new chat has none
// until its first message), the workbench panel for a workbench, and neither shows over a page.
export function usePanelShown() {
  const right = useApp((s) => s.right);
  const session = useApp((s) => !!s.sessionId);
  const page = useApp((s) => !!s.page);
  const benches = useWb((s) => s.session.length);
  return !page && ((right === "activity" && session) || (right === "workbench" && benches > 0));
}

// The panel on the right of a session: the activity panel (Ctrl/Cmd+Alt+B) or the workbench panel, one at a time.
// The tabs in its bar pick which.
export function RightPanel() {
  const right = useApp((s) => s.right);
  return right === "workbench" ? <WorkbenchPanel /> : <Activity />;
}

// The frame both panels share. Its bar is the right-hand piece of the window's title bar, level with the bar over the
// chat: the panel's tabs (the session's views, for now just Activity, or the session's workbenches), its own tools
// (Refresh), the close button and, on Windows and Linux, the window's buttons. Under it, a body that scrolls. Its left
// edge can be dragged to make it wider (double-click puts it back).
export function PanelFrame({ label, tabs, tools, closeLabel, children }: {
  label: string;
  tabs: PanelTab[];
  tools?: ReactNode;
  closeLabel: string;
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
      <EdgeHandle panel={label} />
      <div data-tauri-drag-region="deep" className="@container/bar flex h-11 shrink-0 select-none items-center gap-1 border-b border-border pl-2 pr-1.5">
        <PanelTabs label={label} tabs={tabs} />
        <span className="flex-1" />
        {tools}
        <Tip label={closeLabel}>
          <Button variant="ghost" size="icon" aria-label={closeLabel} onClick={() => setRightPanel(null)}>
            <X />
          </Button>
        </Tip>
        {ownWindowButtons() ? <WindowButtons /> : null}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto text-[13px]">{children}</div>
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

// The panel's left edge: drag it to resize the panel, double-click it to put the width back.
function EdgeHandle({ panel }: { panel: string }) {
  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label="Drag to resize the panel"
      title="Drag to resize; double-click to reset"
      className="absolute -left-[3px] top-0 z-10 h-full w-[6px] cursor-col-resize hover:bg-border-strong/60"
      onDoubleClick={() => setPanelWidth(panel, null)}
      onPointerDown={(e) => {
        const aside = e.currentTarget.parentElement;
        if (!aside) return;
        e.preventDefault();
        const x0 = e.clientX;
        const w0 = aside.getBoundingClientRect().width;
        const el = e.currentTarget;
        el.setPointerCapture(e.pointerId);
        const move = (ev: PointerEvent) => setPanelWidth(panel, w0 + (x0 - ev.clientX));
        const up = () => {
          el.removeEventListener("pointermove", move);
          el.removeEventListener("pointerup", up);
          el.removeEventListener("pointercancel", up);
        };
        el.addEventListener("pointermove", move);
        el.addEventListener("pointerup", up);
        el.addEventListener("pointercancel", up);
      }}
    />
  );
}

