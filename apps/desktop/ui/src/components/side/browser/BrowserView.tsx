// A browser tab in the side panel (store/browser.ts): the address bar with back, forward and reload, and the page live
// under it. The page is Chrome's picture of it, streamed while the tab is shown; the person's pointer, wheel and keys go
// to the page as Chrome input. A tab that waits for Leeway's Chrome shows the download; a blocked site says so.

import { ArrowLeft, ArrowRight, Ban, Download, Globe, Loader2, RotateCw } from "lucide-react";
import { useEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode, type WheelEvent } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import type { BrowserTab } from "@/lib/types";
import { openSettings } from "@/store/app";
import { attachFrames, browserGo, browserInput, downloadChrome, hideBrowser, showBrowser, useBrowser, type Frame } from "@/store/browser";

/** A tab's name in the bar: the page's title, or its site. */
export function pageName(t: BrowserTab): string {
  if (t.blocked) return t.blocked;
  if (t.title && t.title !== t.url) return t.title;
  return hostOf(t.url) || "New tab";
}

function hostOf(url: string): string {
  try {
    const u = new URL(url);
    return u.protocol === "about:" ? "" : u.host || url;
  } catch {
    return url;
  }
}

const shownUrl = (url: string) => (url === "about:blank" ? "" : url);

export function BrowserView({ tab }: { tab: BrowserTab | null }) {
  return (
    <div className="flex h-full min-h-0 flex-col">
      <AddressBar tab={tab} />
      <div className="relative min-h-0 flex-1 bg-bg">{!tab ? <Waiting /> : tab.blocked ? <Blocked site={tab.blocked} /> : <Page tab={tab} />}</div>
    </div>
  );
}

function AddressBar({ tab }: { tab: BrowserTab | null }) {
  const [text, setText] = useState(shownUrl(tab?.url || ""));
  const editing = useRef(false);
  useEffect(() => {
    if (!editing.current) setText(shownUrl(tab?.url || ""));
  }, [tab?.url]);
  const id = tab?.id;
  return (
    <div className="flex h-11 shrink-0 items-center gap-1 border-b border-border px-2">
      <Tip label="Back">
        <Button variant="ghost" size="icon" aria-label="Back" disabled={!id} onClick={() => id && void browserGo(id, "back")}>
          <ArrowLeft />
        </Button>
      </Tip>
      <Tip label="Forward">
        <Button variant="ghost" size="icon" aria-label="Forward" disabled={!id} onClick={() => id && void browserGo(id, "forward")}>
          <ArrowRight />
        </Button>
      </Tip>
      <Tip label="Reload">
        <Button variant="ghost" size="icon" aria-label="Reload" disabled={!id} onClick={() => id && void browserGo(id, "reload")}>
          {tab?.loading ? <Loader2 className="animate-spin" /> : <RotateCw />}
        </Button>
      </Tip>
      <form
        className="ml-1 flex h-7 min-w-0 flex-1 items-center gap-2 rounded-sm bg-surface-2 px-2.5"
        onSubmit={(e) => {
          e.preventDefault();
          if (!id || !text.trim()) return;
          editing.current = false;
          (document.activeElement as HTMLElement | null)?.blur();
          void browserGo(id, "go", text.trim());
        }}
      >
        <Globe className="size-3.5 shrink-0 text-text-3" />
        <input
          aria-label="Address"
          value={text}
          disabled={!id}
          spellCheck={false}
          onFocus={(e) => {
            editing.current = true;
            e.currentTarget.select();
          }}
          onBlur={() => {
            editing.current = false;
            setText(shownUrl(tab?.url || ""));
          }}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") e.currentTarget.blur();
          }}
          className="min-w-0 flex-1 bg-transparent text-[12.5px] text-text outline-none placeholder:text-text-3"
        />
      </form>
    </div>
  );
}

// ---- the page ------------------------------------------------------------------------------------------------------

// Chrome's modifier bits: Alt 1, Ctrl 2, Meta 4, Shift 8.
const mods = (e: { altKey: boolean; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }) => (e.altKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.metaKey ? 4 : 0) | (e.shiftKey ? 8 : 0);
const BUTTONS = ["left", "middle", "right"] as const;

// Editing shortcuts Chrome runs as commands when its window has no menus of its own.
const COMMANDS: Record<string, string> = { a: "selectAll", c: "copy", x: "cut", z: "undo", y: "redo" };

function Page({ tab }: { tab: BrowserTab }) {
  const box = useRef<HTMLDivElement>(null);
  const img = useRef<HTMLImageElement>(null);
  const frame = useRef<Frame | null>(null);
  const [drawn, setDrawn] = useState(false);
  const lastMove = useRef(0);
  const id = tab.id;

  // Pictures go straight into the image, without drawing the view again.
  useEffect(() => {
    setDrawn(false);
    return attachFrames(id, (f) => {
      frame.current = f;
      if (img.current) img.current.src = `data:image/jpeg;base64,${f.data}`;
      setDrawn(true);
    });
  }, [id]);

  // The page takes the view's size; streaming stops when the view goes.
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const send = () => {
      const r = el.getBoundingClientRect();
      if (r.width > 0 && r.height > 0) showBrowser(id, r.width, r.height, window.devicePixelRatio || 1);
    };
    send();
    const ro = new ResizeObserver(() => {
      clearTimeout(timer);
      timer = setTimeout(send, 120);
    });
    ro.observe(el);
    return () => {
      clearTimeout(timer);
      ro.disconnect();
      hideBrowser(id);
    };
  }, [id]);

  // Where the pointer is on the page, in the page's own pixels.
  const at = (e: { clientX: number; clientY: number }) => {
    const r = img.current?.getBoundingClientRect() || box.current!.getBoundingClientRect();
    const f = frame.current;
    const sx = f && r.width ? f.width / r.width : 1;
    const sy = f && r.height ? f.height / r.height : 1;
    return { x: Math.round((e.clientX - r.left) * sx), y: Math.round((e.clientY - r.top) * sy) };
  };

  const mouse = (type: string, e: MouseEvent, extra: Record<string, unknown> = {}) =>
    browserInput(id, "mouse", { type, ...at(e), modifiers: mods(e), button: BUTTONS[e.button] || "none", buttons: e.buttons, ...extra });

  const onKeyDown = (e: KeyboardEvent) => {
    const k = e.key.toLowerCase();
    // Paste comes as the paste event, with the clipboard's text.
    if ((e.ctrlKey || e.metaKey) && k === "v") return;
    e.preventDefault();
    const base = { modifiers: mods(e), key: e.key, code: e.code, windowsVirtualKeyCode: e.keyCode, nativeVirtualKeyCode: e.keyCode, autoRepeat: e.repeat };
    const command = (e.ctrlKey || e.metaKey) && !e.altKey ? COMMANDS[k] : undefined;
    if (command) return browserInput(id, "key", { type: "rawKeyDown", ...base, commands: [command] });
    const text = e.key === "Enter" ? "\r" : e.key.length === 1 && !e.ctrlKey && !e.metaKey ? e.key : "";
    browserInput(id, "key", text ? { type: "keyDown", ...base, text, unmodifiedText: text } : { type: "rawKeyDown", ...base });
  };

  return (
    <div
      ref={box}
      tabIndex={0}
      aria-label={`Page: ${tab.title || tab.url}`}
      className="absolute inset-0 overflow-hidden bg-white outline-none"
      onMouseDown={(e) => {
        e.currentTarget.focus();
        mouse("mousePressed", e, { clickCount: e.detail || 1 });
      }}
      onMouseUp={(e) => mouse("mouseReleased", e, { clickCount: e.detail || 1 })}
      onMouseMove={(e) => {
        const now = performance.now();
        if (!e.buttons && now - lastMove.current < 40) return;
        lastMove.current = now;
        mouse("mouseMoved", e);
      }}
      onWheel={(e: WheelEvent) => browserInput(id, "mouse", { type: "mouseWheel", ...at(e), modifiers: mods(e), deltaX: e.deltaX, deltaY: e.deltaY })}
      onContextMenu={(e) => e.preventDefault()}
      onKeyDown={onKeyDown}
      onKeyUp={(e) => {
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "v") return;
        e.preventDefault();
        browserInput(id, "key", { type: "keyUp", modifiers: mods(e), key: e.key, code: e.code, windowsVirtualKeyCode: e.keyCode, nativeVirtualKeyCode: e.keyCode });
      }}
      onPaste={(e) => {
        e.preventDefault();
        const text = e.clipboardData.getData("text/plain");
        if (text) browserInput(id, "text", { text });
      }}
    >
      <img ref={img} alt="" draggable={false} className={cn("pointer-events-none block h-full w-full select-none object-contain object-left-top", !drawn && "invisible")} />
    </div>
  );
}

// ---- waiting for Chrome, a blocked site -----------------------------------------------------------------------------

function Centered({ children }: { children: ReactNode }) {
  return <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 px-6 text-center">{children}</div>;
}

const Badge = ({ children }: { children: ReactNode }) => <div className="flex size-11 items-center justify-center rounded-md bg-surface-2 text-text-2 [&_svg]:size-5">{children}</div>;

const mb = (n: number) => `${Math.round(n / 1e6)} MB`;

function Waiting() {
  const install = useBrowser((s) => s.install);
  const downloading = install.state === "downloading";
  const pct = downloading && install.total ? Math.min(100, (install.done / install.total) * 100) : 0;
  return (
    <Centered>
      <Badge>
        <Download />
      </Badge>
      <p className="m-0 text-[14px] font-semibold text-text">{install.state === "failed" ? "Couldn't get Chrome for Leeway" : install.state === "unsupported" ? "No Chrome for this computer" : "Getting Chrome for Leeway"}</p>
      {downloading && (
        <>
          <div className="h-1 w-64 overflow-hidden rounded-full bg-surface-2">
            <div className="h-full rounded-full bg-text transition-[width] duration-300" style={{ width: `${pct}%` }} />
          </div>
          <p className="m-0 text-[12.5px] text-text-3">{install.total ? `${mb(install.done)} of ${mb(install.total)}` : mb(install.done)}</p>
        </>
      )}
      {install.state === "failed" && <p className="m-0 max-w-sm text-[12.5px] text-text-3">{install.message}</p>}
      {(install.state === "missing" || install.state === "failed") && (
        <Button size="sm" onClick={downloadChrome}>
          <Download />
          Download now
        </Button>
      )}
    </Centered>
  );
}

function Blocked({ site }: { site: string }) {
  return (
    <Centered>
      <Badge>
        <Ban />
      </Badge>
      <p className="m-0 text-[14px] font-semibold text-text">{site} is blocked</p>
      <p className="m-0 text-[12.5px] text-text-3">Settings › Browser</p>
      <Button size="sm" onClick={() => void openSettings("browser")}>
        Open settings
      </Button>
    </Centered>
  );
}
