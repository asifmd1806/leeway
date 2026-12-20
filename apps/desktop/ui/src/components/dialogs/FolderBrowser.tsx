import { ArrowUp, Eye, EyeOff, Folder, FolderPlus, Home, LoaderCircle } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { create } from "zustand";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { invoke } from "@/lib/transport";

// The folder browser a project's folders are picked with, on this computer or on an SSH host (the backend lists an
// SSH host's folders through Leeway's relay there). `chooseFolder` opens it and answers the folder picked, or null.

interface Listing {
  path: string;
  parent?: string | null;
  home: string;
  dirs: string[];
  truncated: boolean;
}

interface Ask {
  host: string | null;
  start: string;
  title: string;
  done: (path: string | null) => void;
}

const useBrowser = create<{ ask: Ask | null }>(() => ({ ask: null }));

export function chooseFolder(o: {
  host?: string | null;
  start?: string | null;
  title?: string;
}): Promise<string | null> {
  return new Promise((done) => {
    useBrowser.getState().ask?.done(null);
    useBrowser.setState({
      ask: { host: o.host || null, start: o.start?.trim() || "", title: o.title || "Choose a folder", done },
    });
  });
}

// A path and a name in it, with the path's own separator (a Windows host's paths use \).
const join = (path: string, name: string) => {
  const sep = path.includes("\\") && !path.includes("/") ? "\\" : "/";
  return path.endsWith(sep) ? path + name : path + sep + name;
};

export function FolderBrowser() {
  const ask = useBrowser((s) => s.ask);
  const close = (path: string | null) => {
    ask?.done(path);
    useBrowser.setState({ ask: null });
  };
  return (
    <Dialog
      open={!!ask}
      onClose={() => close(null)}
      title={ask ? `${ask.title}${ask.host ? ` on ${ask.host}` : ""}` : ""}
      className="w-[min(620px,calc(100vw-32px))]"
    >
      {ask && <Browser key={`${ask.host}|${ask.start}`} ask={ask} onPick={close} />}
    </Dialog>
  );
}

function Browser({ ask, onPick }: { ask: Ask; onPick: (path: string | null) => void }) {
  const [at, setAt] = useState<Listing | null>(null);
  const [typed, setTyped] = useState(ask.start);
  const [picked, setPicked] = useState<string | null>(null);
  const [hidden, setHidden] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [naming, setNaming] = useState<string | null>(null);
  const list = useRef<HTMLDivElement>(null);

  const go = async (path: string, opts: { name?: string; hidden?: boolean } = {}) => {
    setBusy(true);
    setError(null);
    try {
      const l = await invoke<Listing>("browse_folder", {
        host: ask.host,
        path,
        hidden: opts.hidden ?? hidden,
        name: opts.name ?? null,
      });
      setAt(l);
      setTyped(l.path);
      setPicked(null);
      setNaming(null);
      list.current?.scrollTo({ top: 0 });
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  // Open where the field points; failing that (a folder not made yet, say), the home folder.
  useEffect(() => {
    invoke<Listing>("browse_folder", { host: ask.host, path: ask.start, hidden: false })
      .then((l) => {
        setAt(l);
        setTyped(l.path);
      })
      .catch(() => void go(""));
  }, []);

  const choice = at ? (picked ? join(at.path, picked) : at.path) : typed.trim() || null;

  return (
    <div className="flex flex-col gap-2.5">
      <div className="flex items-center gap-1.5">
        <Tip label="Up a folder">
          <Button
            size="icon"
            aria-label="Up a folder"
            disabled={!at?.parent || busy}
            onClick={() => at?.parent && void go(at.parent)}
          >
            <ArrowUp />
          </Button>
        </Tip>
        <Tip label="Home folder">
          <Button size="icon" aria-label="Home folder" disabled={busy} onClick={() => void go("")}>
            <Home />
          </Button>
        </Tip>
        <input
          className="field min-w-0 flex-1 font-code text-[12.5px] [font-variant-ligatures:none]"
          aria-label="Folder"
          spellCheck={false}
          value={typed}
          onChange={(e) => setTyped(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              void go(typed);
            }
          }}
        />
        <Tip label={hidden ? "Hide hidden folders" : "Show hidden folders"}>
          <Button
            size="icon"
            variant="ghost"
            aria-label={hidden ? "Hide hidden folders" : "Show hidden folders"}
            aria-pressed={hidden}
            onClick={() => {
              setHidden(!hidden);
              if (at) void go(at.path, { hidden: !hidden });
            }}
          >
            {hidden ? <EyeOff /> : <Eye />}
          </Button>
        </Tip>
      </div>

      <div
        ref={list}
        role="listbox"
        aria-label="Folders"
        className="h-[320px] overflow-y-auto rounded-sm border border-border-strong py-1"
      >
        {error ? (
          <div className="flex flex-col items-start gap-2 px-3 py-2.5 text-[13px]">
            <span>{error}</span>
            <Button size="sm" onClick={() => void go(at?.path ?? typed)}>
              Try again
            </Button>
          </div>
        ) : !at ? (
          <div className="flex items-center gap-2 px-3 py-2.5 text-[13px] text-text-2">
            <LoaderCircle className="size-3.5 animate-spin" />
            Loading…
          </div>
        ) : (
          <>
            {naming !== null && (
              <div className="flex items-center gap-2 px-2 py-1">
                <FolderPlus className="size-4 shrink-0 text-text-3" />
                <input
                  autoFocus
                  className="field min-w-0 flex-1 py-1"
                  aria-label="New folder's name"
                  placeholder="New folder"
                  spellCheck={false}
                  value={naming}
                  onChange={(e) => setNaming(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      e.stopPropagation();
                      if (naming.trim()) void go(at.path, { name: naming.trim() });
                    } else if (e.key === "Escape") {
                      e.preventDefault();
                      e.stopPropagation();
                      setNaming(null);
                    }
                  }}
                />
                <Button
                  size="sm"
                  disabled={!naming.trim() || busy}
                  onClick={() => void go(at.path, { name: naming.trim() })}
                >
                  Make
                </Button>
              </div>
            )}
            {at.dirs.map((d) => (
              <button
                key={d}
                type="button"
                role="option"
                aria-selected={picked === d}
                className={cn(
                  "flex w-full items-center gap-2 px-3 py-[5px] text-left text-[13px] hover:bg-surface-2",
                  picked === d && "bg-surface-2 font-medium",
                )}
                onClick={() => setPicked(d)}
                onDoubleClick={() => void go(join(at.path, d))}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    void go(join(at.path, d));
                  }
                }}
              >
                <Folder className="size-4 shrink-0 text-text-3" />
                <span className="truncate">{d}</span>
              </button>
            ))}
            {!at.dirs.length && naming === null && (
              <div className="px-3 py-2.5 text-[13px] text-text-2">No folders here.</div>
            )}
            {at.truncated && (
              <div className="px-3 py-2 text-[12.5px] text-text-2">
                Only the first {at.dirs.length} folders are listed.
              </div>
            )}
          </>
        )}
      </div>

      <div className="flex items-center gap-2">
        <Button variant="ghost" disabled={!at || busy} onClick={() => setNaming("")}>
          <FolderPlus />
          New folder
        </Button>
        {busy && at && <LoaderCircle className="size-3.5 animate-spin text-text-3" />}
        <span className="flex-1" />
        <Button onClick={() => onPick(null)}>Cancel</Button>
        <Button variant="primary" disabled={!choice} onClick={() => onPick(choice)}>
          {picked ? `Choose ${picked}` : "Choose this folder"}
        </Button>
      </div>
    </div>
  );
}
