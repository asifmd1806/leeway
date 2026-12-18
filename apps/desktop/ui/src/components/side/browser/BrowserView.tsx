// A browser tab in the side panel (store/browser.ts): the address bar with back, forward and reload, and the page live
// under it. The page is Chrome's picture of it, streamed while the tab is shown; the person's pointer, wheel and keys go
// to the page as Chrome input. A tab that waits for Chrome shows the download; a blocked site says so.
//
// While the agent works in the tab, a strip says what it's doing and outlines the element it acts on; Take control
// (or a press in the page) hands the tab to the person, and the agent waits until they hand it back. A confirm or a
// prompt the page shows waits in a bar of its own.

import { AppWindow, ArrowLeft, ArrowRight, Ban, Download, Globe, Loader2, Ellipsis, MousePointer2, PanelRight, RotateCw, Settings } from "lucide-react";
import { useEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode, type WheelEvent } from "react";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuItem, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { panelShortcut } from "@/lib/shortcuts";
import { IS_MAC } from "@/lib/transport";
import type { BrowserTab } from "@/lib/types";
import { openSettings } from "@/store/app";
import { answerDialog, attachFrames, browserControl, browserGo, browserInput, browserWindow, downloadChrome, hideBrowser, showBrowser, useBrowser, type Frame } from "@/store/browser";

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
      {tab && !tab.blocked && (tab.person || tab.busy) && <ControlStrip tab={tab} />}
      {tab?.dialog && <DialogBar tab={tab} />}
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
      <TabMenu tab={tab} />
    </div>
  );
}

// The tab's menu: its Chrome in a window of its own (for what the panel can't do, like passkeys), or, for a tab in the
// person's own Chrome, that tab brought to the front there; and the settings.
function TabMenu({ tab }: { tab: BrowserTab | null }) {
  return (
    <Menu>
      <Tip label="More">
        <MenuTrigger asChild>
          <Button variant="ghost" size="icon" aria-label="More" disabled={!tab}>
            <Ellipsis />
          </Button>
        </MenuTrigger>
      </Tip>
      <MenuContent align="end">
        {tab?.yours ? (
          <MenuItem onSelect={() => browserWindow(tab.id, true)}>
            <AppWindow />
            Show in Chrome
          </MenuItem>
        ) : (
          tab && (
            <MenuItem onSelect={() => browserWindow(tab.id, !tab.window)}>
              {tab.window ? <PanelRight /> : <AppWindow />}
              {tab.window ? "Back to the panel" : "Open in a window"}
            </MenuItem>
          )
        )}
        <MenuItem onSelect={() => void openSettings("browser")}>
          <Settings />
          Browser settings
        </MenuItem>
      </MenuContent>
    </Menu>
  );
}

// ---- who has the tab, the page's questions ----------------------------------------------------------------------

function ControlStrip({ tab }: { tab: BrowserTab }) {
  const mine = !!tab.person;
  return (
    <div className="flex h-10 shrink-0 items-center gap-2 border-b border-border bg-surface pl-3 pr-2 text-[12.5px]">
      <span className={cn("size-1.5 shrink-0 rounded-full", mine ? "border border-text-2" : "bg-text")} />
      <span className="min-w-0 flex-1 truncate text-text-2">
        <span className="font-medium text-text">{mine ? "You have control" : "Leeway is using this tab"}</span>
        {mine ? " · Leeway waits until you hand back" : tab.busy ? ` · ${tab.busy}` : ""}
      </span>
      {mine ? (
        <Button size="sm" variant="primary" onClick={() => browserControl(tab.id, false)}>
          Hand back
        </Button>
      ) : (
        <Button size="sm" onClick={() => browserControl(tab.id, true)}>
          <MousePointer2 />
          Take control
        </Button>
      )}
    </div>
  );
}

function DialogBar({ tab }: { tab: BrowserTab }) {
  const d = tab.dialog!;
  const [text, setText] = useState(d.default);
  useEffect(() => setText(d.default), [d.default, d.message]);
  return (
    <form
      className="flex shrink-0 flex-wrap items-center gap-2 border-b border-border bg-surface px-3 py-2 text-[12.5px]"
      onSubmit={(e) => {
        e.preventDefault();
        answerDialog(tab.id, true, d.kind === "prompt" ? text : undefined);
      }}
    >
      <span className="min-w-0 flex-1 break-words text-text">{d.message || (d.kind === "prompt" ? "The page asks for an answer" : "The page asks to confirm")}</span>
      {d.kind === "prompt" && (
        <input aria-label="Answer" value={text} onChange={(e) => setText(e.target.value)} className="h-7 w-40 rounded-sm bg-surface-2 px-2 text-text outline-none" />
      )}
      <Button size="sm" type="button" onClick={() => answerDialog(tab.id, false)}>
        Cancel
      </Button>
      <Button size="sm" variant="primary" type="submit">
        OK
      </Button>
    </form>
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

  // How the page's pixels sit in the view: the picture keeps its shape, at the top left (a phone-sized page is smaller
  // than the view).
  const fit = () => {
    const r = img.current?.getBoundingClientRect() || box.current!.getBoundingClientRect();
    const f = frame.current;
    const s = f && f.width && f.height ? Math.min(r.width / f.width, r.height / f.height) : 1;
    return { r, s: s || 1 };
  };

  // Where the pointer is on the page, in the page's own pixels.
  const at = (e: { clientX: number; clientY: number }) => {
    const { r, s } = fit();
    return { x: Math.round((e.clientX - r.left) / s), y: Math.round((e.clientY - r.top) / s) };
  };

  const mouse = (type: string, e: MouseEvent, extra: Record<string, unknown> = {}) =>
    browserInput(id, "mouse", { type, ...at(e), modifiers: mods(e), button: BUTTONS[e.button] || "none", buttons: e.buttons, ...extra });

  const onKeyDown = (e: KeyboardEvent) => {
    const k = e.key.toLowerCase();
    // Paste comes as the paste event, with the clipboard's text.
    if ((e.ctrlKey || e.metaKey) && k === "v") return;
    // The side panel's keys are the window's, not the page's.
    if (panelShortcut(e, IS_MAC)) return;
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
        if (((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "v") || panelShortcut(e, IS_MAC)) return;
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
      {tab.mark && drawn && frame.current && <Mark tab={tab} scale={fit().s} />}
    </div>
  );
}

// ---- waiting for Chrome, a blocked site -----------------------------------------------------------------------------

// The element the agent acts on, outlined over the page, its name at the right so a field's own label (most sit at
// the left) stays readable.
function Mark({ tab, scale }: { tab: BrowserTab; scale: number }) {
  const m = tab.mark!;
  const pad = 3;
  return (
    <div
      className="pointer-events-none absolute rounded-[5px] border-2 border-[#2f6feb]"
      style={{ left: m.x * scale - pad, top: m.y * scale - pad, width: m.w * scale + pad * 2, height: m.h * scale + pad * 2 }}
    >
      <span className="absolute -top-[18px] right-[-2px] max-w-[240px] truncate rounded-t-[4px] bg-[#2f6feb] px-1.5 text-[11px] leading-[18px] text-white">{m.label}</span>
    </div>
  );
}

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
      <p className="m-0 text-[14px] font-semibold text-text">{install.state === "failed" ? "Couldn't download Chrome" : install.state === "unsupported" ? "No Chrome for this computer" : install.state === "missing" ? "Chrome isn't downloaded" : "Downloading Chrome"}</p>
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
          Download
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
