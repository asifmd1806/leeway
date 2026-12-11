import { RotateCw, X } from "lucide-react";
import { Sidebar } from "@/components/shell/Sidebar";
import { macLights } from "@/components/shell/WindowButtons";
import { Button } from "@/components/ui/button";
import { ResizeHandle } from "@/components/ui/resize-handle";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { usePanelWidth } from "@/store/panelWidth";
import { closeLeft, leftKinds, refreshLeft, useSides, useWb, viewTip, type ViewKind } from "@/store/workbench";
import { ViewBody } from "./Workbench";

// The view on the left that is showing, kept current: the one picked on the rail, while the session has it.
export function useLeftView(): ViewKind | null {
  const id = useWb((s) => s.left);
  const session = useWb((s) => s.session);
  const sides = useSides();
  const open = useWb((s) => !!s.opened);
  if (!id || !open) return null;
  return leftKinds(session, sides || {}).find((k) => k.id === id) || null;
}

// The left column beside the chat: the list of conversations, or a workbench view picked on the rail (Dev's Git, say).
export function LeftColumn() {
  const kind = useLeftView();
  return kind ? <LeftView kind={kind} /> : <Sidebar />;
}

// A workbench view on the left, as wide as the list of conversations and resized with it. Its bar has its name,
// Refresh and the way back to the conversations.
function LeftView({ kind }: { kind: ViewKind }) {
  const width = usePanelWidth((s) => s.widths.sessions);
  const title = viewTip(kind);
  return (
    <aside
      aria-label={title}
      className={cn("relative flex h-full w-[272px] flex-col border-r border-border bg-side", !width && "max-[860px]:w-[236px]")}
      style={width ? { width } : undefined}
    >
      <ResizeHandle panel="sessions" edge="right" label="Resize the left column" />
      <div data-tauri-drag-region="deep" className={cn("flex h-11 shrink-0 select-none items-center gap-1 border-b border-border pr-1.5", macLights() ? "pl-[30px]" : "pl-[18px]")}>
        <h2 className="m-0 flex-1 truncate text-[13.5px] font-semibold">{title}</h2>
        <Tip label="Refresh">
          <Button variant="ghost" size="icon" aria-label={`Refresh ${title}`} onClick={() => void refreshLeft()}>
            <RotateCw />
          </Button>
        </Tip>
        <Tip label="Back to conversations">
          <Button variant="ghost" size="icon" aria-label="Back to conversations" onClick={closeLeft}>
            <X />
          </Button>
        </Tip>
      </div>
      <div key={kind.id} className="enter-fade min-h-0 flex-1 overflow-hidden text-[13px]">
        <ViewBody kind={kind} />
      </div>
    </aside>
  );
}
