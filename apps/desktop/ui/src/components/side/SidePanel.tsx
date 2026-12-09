import { X } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { setRightPanel, useApp } from "@/store/app";
import { Activity } from "./Activity";
import { WorkbenchPanel } from "./Workbench";

// The panel on the right of a session: the activity panel (Ctrl/Cmd+Alt+B) or the workbench panel, one at a time.
// The header's two buttons pick which.
export function RightPanel() {
  const right = useApp((s) => s.right);
  return right === "workbench" ? <WorkbenchPanel /> : <Activity />;
}

// The frame both panels share: a header with the panel's title (or a workbench switcher) and a close button, and a
// body that scrolls.
export function PanelFrame({ label, title, tools, closeLabel, children }: {
  label: string;
  title: ReactNode;
  tools?: ReactNode;
  closeLabel: string;
  children: ReactNode;
}) {
  const sidebarOpen = useApp((s) => s.sidebarOpen);
  return (
    <aside
      aria-label={label}
      className={cn(
        "flex h-full w-[340px] flex-col border-l border-border bg-side",
        sidebarOpen && "max-[1100px]:w-[290px]",
        "max-[900px]:shadow-[0_0_24px_var(--backdrop)]",
      )}
    >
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

export const PanelTitle = ({ children }: { children: ReactNode }) => <h2 className="m-0 truncate text-[14px] font-semibold">{children}</h2>;
