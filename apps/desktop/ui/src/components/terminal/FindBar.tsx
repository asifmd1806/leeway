import type { ISearchOptions, SearchAddon } from "@xterm/addon-search";
import { ChevronDown, ChevronUp, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";

/** How matches look: the window's accent for the one in focus, a softer one for the rest. */
function decorations(dark: boolean): ISearchOptions["decorations"] {
  return {
    matchBackground: dark ? "#5c4a1a" : "#fff0b3",
    matchOverviewRuler: dark ? "#8a7a3a" : "#e0c050",
    activeMatchBackground: dark ? "#9a6b00" : "#ffb020",
    activeMatchColorOverviewRuler: dark ? "#ffb020" : "#c07a00",
  };
}

// Find in a terminal's screen and scrollback, over the terminal's top right corner: Enter finds the next match up
// (older output), Shift+Enter the next one down, Escape closes it and gives the keyboard back to the shell.
export function FindBar({ search, onClose }: { search: SearchAddon; onClose: () => void }) {
  const input = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [found, setFound] = useState<{ at: number; of: number } | null>(null);

  useEffect(() => {
    input.current?.focus();
    input.current?.select();
    const sub = search.onDidChangeResults(({ resultIndex, resultCount }) =>
      setFound({ at: resultIndex, of: resultCount }),
    );
    return () => {
      sub.dispose();
      search.clearDecorations();
    };
  }, [search]);

  const opts = (incremental: boolean): ISearchOptions => ({
    incremental,
    decorations: decorations(document.documentElement.dataset.scheme === "dark"),
  });
  const find = (up: boolean, incremental = false) => {
    if (!query) return;
    if (up) search.findPrevious(query, opts(incremental));
    else search.findNext(query, opts(incremental));
  };

  const change = (q: string) => {
    setQuery(q);
    if (!q) {
      search.clearDecorations();
      setFound(null);
      return;
    }
    search.findPrevious(q, opts(true));
  };

  return (
    <div className="absolute right-3 top-2 z-10 flex items-center gap-1 rounded-sm border border-border-strong bg-bg px-1.5 py-1 shadow-sm">
      <input
        ref={input}
        value={query}
        onChange={(e) => change(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape") onClose();
          else if (e.key === "Enter") find(!e.shiftKey);
          else return;
          e.preventDefault();
        }}
        placeholder="Find"
        aria-label="Find in terminal"
        className="w-44 min-w-0 bg-transparent px-1 text-[12.5px] outline-none placeholder:text-text-3"
      />
      <span className="min-w-12 text-right text-[11.5px] tabular-nums text-text-3">
        {query && found ? (found.of ? (found.at < 0 ? `${found.of}` : `${found.at + 1} of ${found.of}`) : "None") : ""}
      </span>
      <Button variant="ghost" size="act" aria-label="Previous match" onClick={() => find(true)}>
        <ChevronUp />
      </Button>
      <Button variant="ghost" size="act" aria-label="Next match" onClick={() => find(false)}>
        <ChevronDown />
      </Button>
      <Button variant="ghost" size="act" aria-label="Close find" onClick={onClose}>
        <X />
      </Button>
    </div>
  );
}
