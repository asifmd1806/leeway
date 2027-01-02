import { GripHorizontal } from "lucide-react";
import { useEmptyChat } from "@/components/chat/Transcript";
import { useLayoutEffect, useRef, type RefObject } from "react";

const POSITION_KEY = "leeway.workspace-dock.position";
const CENTER = 0.5;
const DRAG_THRESHOLD = 4;
const KEYBOARD_STEP = 24;

const clamp = (value: number) => Math.max(0, Math.min(1, value));

function savedPosition(): number {
  try {
    const stored = localStorage.getItem(POSITION_KEY);
    if (stored !== null && stored.trim()) {
      const value = Number(stored);
      if (Number.isFinite(value)) return clamp(value);
    }
  } catch { /* Storage may be disabled in the browser. */ }
  return CENTER;
}

function savePosition(position: number) {
  try {
    localStorage.setItem(POSITION_KEY, String(position));
  } catch { /* The dock remains movable even without persistent storage. */ }
}

interface Drag {
  pointer: number;
  y: number;
  position: number;
  moved: boolean;
}

// The shared, device-local position is independent of any bot/space/session data.
// A fraction of usable travel (not screen pixels) survives resizing and navigation.
export function useWorkspaceDockPosition(
  root: RefObject<HTMLDivElement | null>,
  panel: RefObject<HTMLElement | null>,
  open: string | null,
) {
  const empty = useEmptyChat();
  const position = useRef(savedPosition());
  const drag = useRef<Drag | null>(null);
  const travel = useRef(0);
  const update = useRef<() => void>(() => {});

  useLayoutEffect(() => {
    const el = root.current;
    const dock = el?.querySelector<HTMLElement>(".space-workspace-dock");
    const parent = el?.parentElement;
    if (!el || !dock || !parent) return;
    const composer = parent.querySelector<HTMLElement>("[data-workspace-composer]");

    const layout = () => {
      if (!el.getClientRects().length) return;
      const parentRect = parent.getBoundingClientRect();
      // The main composer can grow, or sit centrally in an empty chat. Keep
      // both the dock and its panel above it instead of obscuring the input.
      const composerTop = composer?.getBoundingClientRect().top ?? parentRect.bottom;
      const floor = Math.max(14, parentRect.bottom - composerTop + 8);
      el.style.setProperty("--workspace-dock-floor", `${Math.max(0, Math.min(parentRect.height - 15, floor))}px`);
      const height = el.clientHeight;
      travel.current = Math.max(0, height - dock.offsetHeight);
      const top = travel.current * position.current;
      el.style.setProperty("--workspace-dock-top", `${top}px`);
      const adjacent = panel.current;
      if (adjacent) {
        // Align pane centers until the pane reaches a safe edge, then clamp.
        const paneTop = top + (dock.offsetHeight - adjacent.offsetHeight) / 2;
        el.style.setProperty("--workspace-panel-top", `${Math.max(0, Math.min(height - adjacent.offsetHeight, paneTop))}px`);
      }
    };
    update.current = layout;
    const observer = new ResizeObserver(layout);
    observer.observe(parent);
    observer.observe(el);
    observer.observe(dock);
    if (composer) {
      observer.observe(composer);
      if (composer.parentElement) observer.observe(composer.parentElement);
    }
    if (panel.current) observer.observe(panel.current);
    // Empty welcome text can change the composer's location without changing
    // its size. Scroll and layout of children should also update the bounds.
    composer?.parentElement?.addEventListener("scroll", layout);
    layout();
    return () => {
      observer.disconnect();
      composer?.parentElement?.removeEventListener("scroll", layout);
      update.current = () => {};
    };
  }, [root, panel, open, empty]);

  const set = (next: number, persist = false) => {
    position.current = clamp(next);
    update.current();
    if (persist) savePosition(position.current);
  };

  return {
    grip: (
      <button
        type="button"
        className="workspace-dock-grip"
        aria-label="Move workspace tools"
        aria-keyshortcuts="ArrowUp ArrowDown Home"
        title="Move tools · Up/Down · Home resets"
        onPointerDown={(event) => {
          if (event.button !== 0 || !event.isPrimary || drag.current) return;
          event.preventDefault();
          event.currentTarget.setPointerCapture(event.pointerId);
          drag.current = { pointer: event.pointerId, y: event.clientY, position: position.current, moved: false };
        }}
        onPointerMove={(event) => {
          const active = drag.current;
          if (!active || active.pointer !== event.pointerId || !travel.current) return;
          const delta = event.clientY - active.y;
          if (!active.moved && Math.abs(delta) < DRAG_THRESHOLD) return;
          active.moved = true;
          event.currentTarget.dataset.dragging = "true";
          set(active.position + delta / travel.current);
        }}
        onPointerUp={(event) => {
          const active = drag.current;
          if (!active || active.pointer !== event.pointerId) return;
          drag.current = null;
          delete event.currentTarget.dataset.dragging;
          if (active.moved) savePosition(position.current);
        }}
        onPointerCancel={(event) => {
          const active = drag.current;
          if (!active || active.pointer !== event.pointerId) return;
          drag.current = null;
          delete event.currentTarget.dataset.dragging;
          if (active.moved) set(active.position);
        }}
        onLostPointerCapture={(event) => {
          const active = drag.current;
          if (!active || active.pointer !== event.pointerId) return;
          drag.current = null;
          delete event.currentTarget.dataset.dragging;
          if (active.moved) set(active.position);
        }}
        onKeyDown={(event) => {
          if (!["ArrowUp", "ArrowDown", "Home"].includes(event.key)) return;
          event.preventDefault();
          event.stopPropagation();
          if (event.key === "Home") set(CENTER, true);
          else if (travel.current) {
            set(position.current + (event.key === "ArrowDown" ? KEYBOARD_STEP : -KEYBOARD_STEP) / travel.current, true);
          }
        }}
      >
        <GripHorizontal size={16} aria-hidden />
      </button>
    ),
  };
}
