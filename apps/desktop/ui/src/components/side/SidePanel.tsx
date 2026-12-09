import { X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { setActivityOpen, useApp } from "@/store/app";
import { showSideTab, useWb } from "@/store/workbench";
import { Activity } from "./Activity";
import { WorkbenchTab } from "./Workbench";

// The panel on the right (Ctrl/Cmd+Alt+B): Activity, and a tab for each workbench the open session uses.
export function SidePanel() {
  const sidebarOpen = useApp((s) => s.sidebarOpen);
  const session = useWb((s) => s.session);
  const saved = useWb((s) => s.tab);
  const tab = saved === "activity" || session.some((w) => w.name === saved) ? saved : "activity";
  const tabs = [{ name: "activity", title: "Activity" }, ...session.map((w) => ({ name: w.name, title: w.title }))];
  return (
    <aside
      aria-label="Activity"
      className={cn(
        "flex h-full w-[320px] flex-col border-l border-border bg-side",
        sidebarOpen && "max-[1100px]:w-[280px]",
        "max-[900px]:shadow-[0_0_24px_var(--backdrop)]",
      )}
    >
      <div className="flex min-h-[58px] items-center gap-2 border-b border-border py-2.5 pl-3 pr-2.5">
        <div role="tablist" aria-label="Side panel" className="flex min-w-0 flex-1 gap-0.5 overflow-x-auto [scrollbar-width:none]">
          {tabs.map((t) => (
            <button
              key={t.name}
              type="button"
              role="tab"
              aria-selected={t.name === tab}
              onClick={() => showSideTab(t.name)}
              className={cn(
                "whitespace-nowrap rounded-sm px-2.5 py-[5px] text-[13px] font-medium text-text-2 hover:bg-surface-2 hover:text-text",
                t.name === tab && "bg-surface-2 font-semibold text-text",
              )}
            >
              {t.title}
            </button>
          ))}
        </div>
        <Tip label="Hide the activity panel (Ctrl+Alt+B)">
          <Button variant="ghost" size="icon" aria-label="Hide the activity panel" onClick={() => setActivityOpen(false)}>
            <X />
          </Button>
        </Tip>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto text-[13px]">{tab === "activity" ? <Activity /> : <WorkbenchTab name={tab} />}</div>
    </aside>
  );
}
