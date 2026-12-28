import { Copy, Minus, Square, X } from "lucide-react";
import { useEffect, useState, useSyncExternalStore } from "react";
import { useGlassAppearance } from "@/lib/appearance";
import { cn } from "@/lib/cn";
import { IS_MAC, appWindow, type AppWindow } from "@/lib/transport";
import { useRailExpanded } from "./railParts";

// Whether this window draws its own minimise, maximise and close buttons: the desktop app on Windows and Linux. (A Mac
// has the system's traffic lights over the rail; the web app has no window.)
export const ownWindowButtons = () => !!appWindow() && !IS_MAC;

// The Mac's traffic lights sit at the top left (tauri.macos.conf.json puts the close button 16px in) and are wider than
// the rail: about 54px on older macOS and a few pixels more from macOS 26, so they reach 70 to 78px in. The top-left
// corner, up to LIGHTS_END, is theirs: a plate the colour of the title bar covers the column edges there, so no line
// runs between the buttons, and the bar of whatever column sits beside the rail starts its content past the plate
// (LIGHTS_PAD). An expanded rail is wide enough to hold them itself, so then there is no plate and no room to leave. In
// full screen the system hides them with the menu bar, so the room goes too.
const LIGHTS_END = 96;
export const LIGHTS_PAD = "pl-[44px]"; // LIGHTS_END less the rail's 52px

// The traffic lights' own corner of the title bar. It moves the window like the rest of the bar.
export function LightsPlate() {
  return (
    <div
      data-tauri-drag-region="deep"
      aria-hidden
      className="fixed left-0 top-0 z-[25] h-11 border-b border-border bg-side"
      style={{ width: LIGHTS_END }}
    />
  );
}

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

// Whether the bar beside the rail leaves room for the traffic lights: they show and the rail is narrow.
// Glass has a dedicated native title strip above the panes; Classic retains its original shared title row.
export function useGlassWindowChrome() {
  const lights = useMacLights();
  const glass = useGlassAppearance();
  return lights && glass;
}

export function useClassicMacLights() {
  const lights = useMacLights();
  const glass = useGlassAppearance();
  return lights && !glass;
}

export function useLightsBesideRail() {
  const lights = useClassicMacLights();
  const [wide] = useRailExpanded();
  return lights && !wide;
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
    <div className="ml-1 flex items-center border-l border-border pl-1.5">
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
