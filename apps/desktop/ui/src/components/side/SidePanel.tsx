import { X } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { setRightPanel, useApp } from "@/store/app";
import { setPanelWidth, usePanelWidth } from "@/store/panelWidth";
import { Activity } from "./Activity";
import { WorkbenchPanel } from "./Workbench";

// The panel on the right of a session: the activity panel (Ctrl/Cmd+Alt+B) or the workbench panel, one at a time.
// The header's two buttons pick which.
export function RightPanel() {
  const right = useApp((s) => s.right);
  return right === "workbench" ? <WorkbenchPanel /> : <Activity />;
}

// The frame both panels share: a header with the panel's title (or a workbench switcher) and a close button, and a
// body that scrolls. Its left edge can be dragged to make it wider (double-click puts it back).
export function PanelFrame({ label, title, tools, closeLabel, children }: {
  label: string;
  title: ReactNode;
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
      <div className="flex min-h-[48px] items-center gap-1.5 border-b border-border py-1.5 pl-4 pr-2.5">
        <div className="min-w-0 flex-1">{title}</div>
        {tools}
        <Tip label={closeLabel}>
          <Button variant="ghost" size="icon" aria-label={closeLabel} onClick={() => setRightPanel(null)}>
            <X />
          </Button>
        </Tip>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto text-[13px]">{children}</div>
    </aside>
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

export const PanelTitle = ({ children }: { children: ReactNode }) => <h2 className="m-0 truncate text-[14px] font-semibold">{children}</h2>;
