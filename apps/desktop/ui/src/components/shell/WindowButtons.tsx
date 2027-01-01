import { Copy, Minus, Square, X } from "lucide-react";
import { useEffect, useState, useSyncExternalStore } from "react";
import { cn } from "@/lib/cn";
import { IS_MAC, appWindow, type AppWindow } from "@/lib/transport";

// Whether this window draws its own minimise, maximise and close buttons: the desktop app on Windows and Linux. (A Mac
// has the system's traffic lights in the shared header; the web app has no window.)
export const ownWindowButtons = () => !!appWindow() && !IS_MAC;

// The shared header reserves space for native traffic lights while AppKit shows them.
// Fullscreen hides them, so the reservation is removed without changing navigation width.
let fullscreen = false;
let watching = false;
const subscribers = new Set<() => void>();
function watchFullscreen() {
  const w = appWindow();
  if (watching || !w) return;
  watching = true;
  const check = () =>
    void w
      .isFullscreen()
      .then((f) => {
        if (f === fullscreen) return;
        fullscreen = f;
        for (const s of subscribers) s();
      })
      .catch(() => {});
  check();
  void w.onResized(check);
}
export function useMacLights() {
  const mac = !!appWindow() && IS_MAC;
  const full = useSyncExternalStore(
    (cb) => {
      if (mac) watchFullscreen();
      subscribers.add(cb);
      return () => void subscribers.delete(cb);
    },
    () => fullscreen,
  );
  return mac && !full;
}

// The minimise, maximise (or restore) and close buttons of Windows and Linux.
export function WindowButtons() {
  const [max, setMax] = useState(false);
  useEffect(() => {
    const w = appWindow();
    if (!w) return;
    let off: (() => void) | undefined;
    let live = true;
    const check = () =>
      void w
        .isMaximized()
        .then((m) => live && setMax(m))
        .catch(() => {});
    check();
    void w.onResized(check).then((f) => (live ? (off = f) : f()));
    return () => {
      live = false;
      off?.();
    };
  }, []);
  const act = (f: (w: AppWindow) => Promise<void>) => () => {
    const w = appWindow();
    if (w) void f(w).catch(() => {});
  };
  const base =
    "flex h-8 w-10 items-center justify-center rounded-sm text-text-2 hover:bg-surface-2 hover:text-text [&_svg]:size-4";
  return (
    <div className="ml-1 flex shrink-0 items-center border-l border-border pl-1.5">
      <button type="button" aria-label="Minimise" title="Minimise" className={base} onClick={act((w) => w.minimize())}>
        <Minus />
      </button>
      <button
        type="button"
        aria-label={max ? "Restore" : "Maximise"}
        title={max ? "Restore" : "Maximise"}
        className={base}
        onClick={act((w) => w.toggleMaximize())}
      >
        {max ? <Copy className="!size-3.5" /> : <Square className="!size-3.5" />}
      </button>
      <button
        type="button"
        aria-label="Close"
        title="Close"
        className={cn(base, "hover:bg-[#c42b1c] hover:text-white")}
        onClick={act((w) => w.close())}
      >
        <X />
      </button>
    </div>
  );
}
