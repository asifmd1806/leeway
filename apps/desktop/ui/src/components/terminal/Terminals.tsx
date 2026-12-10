import { Globe, Plus, SquareTerminal, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { IS_MAC } from "@/lib/transport";
import { useApp } from "@/store/app";
import { closeTerminal, openTerminal, showTerminal, useTerm } from "@/store/terminal";
import { TermView } from "./TermView";

export const TERMINAL_KEY = IS_MAC ? "⌃`" : "Ctrl+`";

// The Dev workbench's Terminal tab (view "terminal"): a row with a tab per terminal and New terminal, then the
// terminal shown. Terminals belong to the backend, so they keep running while another tab or no panel is showing,
// and a view filled again from a terminal's buffer picks up where it was.
export function TerminalsView() {
  const list = useTerm((s) => s.list);
  const active = useTerm((s) => s.active);
  const project = useApp((s) => s.projectId);
  const current = list.find((t) => t.id === active) ?? list[list.length - 1];
  const open = () => void openTerminal(current?.project ?? project);
  if (!list.length) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-3 p-6 text-center">
        <p className="m-0 text-[12.5px] text-text-3">A shell in the session's folder. It keeps running while you look at other tabs.</p>
        <Button size="sm" variant="outline" onClick={open}>
          <SquareTerminal /> New terminal
        </Button>
        <p className="m-0 text-[11.5px] text-text-3">{TERMINAL_KEY} opens this tab from anywhere in the session.</p>
      </div>
    );
  }
  return (
    <section aria-label="Terminals" className="flex h-full min-h-0 flex-col bg-bg">
      <div className="flex h-9 shrink-0 items-center gap-1 border-b border-border bg-side px-1.5">
        <div role="tablist" aria-label="Terminals" className="flex min-w-0 flex-1 items-center gap-0.5 overflow-x-auto [scrollbar-width:none]">
          {list.map((t) => {
            const on = t.id === current?.id;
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
                  "group flex h-7 min-w-0 max-w-[200px] shrink-0 cursor-pointer select-none items-center gap-1.5 rounded-sm pl-2 pr-1 text-[12.5px] text-text-2 hover:bg-surface-2",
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
        </div>
        <Tip label={current?.remote ? `New terminal on ${current.host}` : "New terminal"}>
          <Button variant="ghost" size="act" aria-label="New terminal" className="[&_svg]:size-3.5" onClick={open}>
            <Plus />
          </Button>
        </Tip>
      </div>
      <div className="relative min-h-0 flex-1">
        {list.map((t) => (
          <TermView key={t.id} t={t} visible={t.id === current?.id} />
        ))}
      </div>
    </section>
  );
}
