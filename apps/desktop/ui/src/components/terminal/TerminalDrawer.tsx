import { ChevronDown, Globe, Plus, SquareTerminal, X } from "lucide-react";
import { useRef, type PointerEvent as ReactPointerEvent } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { IS_MAC } from "@/lib/transport";
import { useApp } from "@/store/app";
import { closeTerminal, hideTerminals, MIN_HEIGHT, openTerminal, setHeight, showTerminal, toggleTerminals, useTerm } from "@/store/terminal";
import { TermView } from "./TermView";

const key = IS_MAC ? "⌃`" : "Ctrl+`";

/** The project a new terminal opens for, from what the window shows: a project's page, else the open session's. */
export function useTerminalProject() {
  return useApp((s) => (s.page?.kind === "project" ? s.page.id : s.projectId));
}

// The terminals, in a drawer under the chat (or the page): one tab per terminal, the drawer's top edge drags to
// resize it. Terminals keep running while the drawer is hidden.
export function TerminalDrawer() {
  const list = useTerm((s) => s.list);
  const active = useTerm((s) => s.active);
  const shown = useTerm((s) => s.shown);
  const height = useTerm((s) => s.height);
  const context = useTerminalProject();
  const current = list.find((t) => t.id === active);
  if (!list.length) return null;
  return (
    <section
      aria-label="Terminals"
      style={{ height, display: shown ? undefined : "none" }}
      className="relative flex max-h-[calc(100%-120px)] shrink-0 flex-col border-t border-border bg-bg"
    >
      <DragEdge />
      <div className="flex h-9 shrink-0 items-center gap-1 border-b border-border bg-side pl-2 pr-1.5">
        <div role="tablist" aria-label="Terminals" className="flex min-w-0 flex-1 items-center gap-0.5 overflow-x-auto">
          {list.map((t) => {
            const on = t.id === active;
            return (
              <div
                key={t.id}
                role="tab"
                aria-selected={on}
                tabIndex={0}
                title={`${t.folder}${t.remote ? ` (over SSH)` : ""}${t.exited !== undefined ? ", ended" : ""}`}
                onClick={() => showTerminal(t.id)}
                onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && showTerminal(t.id)}
                onAuxClick={(e) => e.button === 1 && void closeTerminal(t.id)}
                className={cn(
                  "group flex h-7 min-w-0 max-w-[220px] shrink-0 cursor-pointer select-none items-center gap-1.5 rounded-sm pl-2 pr-1 text-[12.5px] text-text-2 hover:bg-surface-2",
                  on && "bg-surface-2 text-text",
                )}
              >
                {t.remote ? <Globe aria-label="On another computer" className="size-3.5 shrink-0" /> : <SquareTerminal className="size-3.5 shrink-0" />}
                <span className={cn("truncate", t.exited !== undefined && "text-text-3 line-through decoration-text-3/60")}>
                  {t.remote ? `${t.title} · ${t.host}` : t.title}
                </span>
                <button
                  type="button"
                  aria-label={`Close the ${t.title} terminal`}
                  onClick={(e) => {
                    e.stopPropagation();
                    void closeTerminal(t.id);
                  }}
                  className="ml-0.5 rounded-sm p-0.5 text-text-3 opacity-0 hover:bg-surface hover:text-text focus-visible:opacity-100 group-hover:opacity-100 group-aria-selected:opacity-100 [&_svg]:size-3"
                >
                  <X />
                </button>
              </div>
            );
          })}
          <Tip label={current?.remote ? `New terminal on ${current.host}` : "New terminal"}>
            <Button
              variant="ghost"
              size="act"
              aria-label="New terminal"
              className="ml-0.5 [&_svg]:size-3.5"
              onClick={() => void openTerminal(current?.project ?? context)}
            >
              <Plus />
            </Button>
          </Tip>
        </div>
        {current && <span className="hidden truncate pl-2 font-code text-[11.5px] text-text-3 min-[700px]:block max-w-[40%]">{current.folder}</span>}
        <Tip label={`Hide the terminals (${key})`}>
          <Button variant="ghost" size="act" aria-label="Hide the terminals" className="[&_svg]:size-4" onClick={hideTerminals}>
            <ChevronDown />
          </Button>
        </Tip>
      </div>
      <div className="relative min-h-0 flex-1">
        {list.map((t) => (
          <TermView key={t.id} t={t} visible={shown && t.id === active} />
        ))}
      </div>
    </section>
  );
}

// The drawer's top edge: drag it to make the drawer taller or shorter.
function DragEdge() {
  const from = useRef<{ y: number; h: number } | null>(null);
  const down = (e: ReactPointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    from.current = { y: e.clientY, h: useTerm.getState().height };
  };
  const move = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!from.current) return;
    const max = Math.max(MIN_HEIGHT, window.innerHeight - 180);
    setHeight(Math.min(max, from.current.h + (from.current.y - e.clientY)));
  };
  const up = () => (from.current = null);
  return (
    <div
      role="separator"
      aria-orientation="horizontal"
      aria-label="Resize the terminals"
      onPointerDown={down}
      onPointerMove={move}
      onPointerUp={up}
      onPointerCancel={up}
      className="absolute inset-x-0 -top-[3px] z-10 h-[6px] cursor-row-resize hover:bg-border-strong/60"
    />
  );
}

// The button that shows or hides the terminals, opening one when there is none.
export function TerminalButton({ className }: { className?: string }) {
  const shown = useTerm((s) => s.shown);
  const count = useTerm((s) => s.list.length);
  const context = useTerminalProject();
  return (
    <Tip label={`${shown ? "Hide the terminals" : count ? "Show the terminals" : "Open a terminal"} (${key})`}>
      <Button
        variant="ghost"
        size="icon"
        aria-label="Terminal"
        aria-pressed={shown}
        onClick={() => toggleTerminals(context)}
        className={cn(shown && "bg-surface-2 text-text", className)}
      >
        <SquareTerminal />
      </Button>
    </Tip>
  );
}
