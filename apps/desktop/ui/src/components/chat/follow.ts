import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  type PointerEvent,
  type RefObject,
  type TouchEvent,
  type UIEvent,
  type WheelEvent,
} from "react";

// How close to the end counts as "at the end" when you scroll back down: from there the chat follows a reply again.
const NEAR_END = 80;

// Whether the chat should keep following its end after a scroll event. `ours` is a scroll the chat made itself
// (following the end), which says nothing about what you want. Moving up is you reading back, however little it moved;
// coming back down near the end is you catching up again.
export function followAfterScroll(
  prev: { top: number; follow: boolean },
  top: number,
  gap: number,
  ours: boolean,
): boolean {
  if (ours) return prev.follow;
  if (gap <= 2) return true;
  if (top < prev.top - 0.5) return false;
  if (top > prev.top + 0.5) return gap < NEAR_END;
  return prev.follow;
}

// The keys that scroll a box up.
const UP_KEYS = new Set(["ArrowUp", "PageUp", "Home"]);

// Whether a wheel turned up over `target` scrolls an inner box (a long code block, a tool's output) and not the chat.
function innerScrollsUp(target: EventTarget | null, chat: HTMLElement) {
  for (let el = target instanceof HTMLElement ? target : null; el && el !== chat; el = el.parentElement) {
    const y = getComputedStyle(el).overflowY;
    if ((y === "auto" || y === "scroll") && el.scrollHeight > el.clientHeight && el.scrollTop > 0) return true;
  }
  return false;
}

// Keeps a scrolling chat at its end while new text arrives, until you scroll up to read; it follows again once you
// are back at the end. Reading your intent from the wheel, keys, touch and the scrollbar itself (not only from scroll
// events) matters while a reply streams in: a reply redraws many times a second, and a scroll event comes a frame
// late, so a chat that only looked at scroll events would put you back at the end before it saw you had moved.
export function useFollow(scroller: RefObject<HTMLDivElement | null>, onScroll?: (el: HTMLDivElement) => void) {
  const follow = useRef(true);
  const last = useRef(0); // where the chat was at the last scroll event
  const ours = useRef<number | null>(null); // where the chat last put itself, until that scroll event comes
  const dragging = useRef(false); // the scrollbar is held
  const touchY = useRef<number | null>(null);

  const toEnd = useCallback(() => {
    const el = scroller.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
    ours.current = el.scrollTop;
  }, [scroller]);

  // Follow the end of the chat while it is in view; leave it alone when the person has scrolled up to read.
  useLayoutEffect(() => {
    if (follow.current && !dragging.current) toEnd();
  });

  // You moved up: stop following now, before the next redraw puts you back. (A scroll the chat made just before
  // still counts as its own when its event comes.)
  const leave = useCallback((el: HTMLDivElement) => {
    if (el.scrollTop > 0) follow.current = false;
  }, []);

  useEffect(() => {
    const up = () => (dragging.current = false);
    // Keys scroll the box you last clicked in, but their events go to whatever has focus, often the page itself.
    const key = (e: KeyboardEvent) => {
      const el = scroller.current;
      const t = e.target instanceof HTMLElement ? e.target : null;
      if (!el || !UP_KEYS.has(e.key) || !t || t.closest("input, textarea, select, [contenteditable]")) return;
      if (t === document.body || el.contains(t)) leave(el);
    };
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", up);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", up);
      window.removeEventListener("keydown", key);
    };
  }, [scroller, leave]);

  return {
    // Go to the end and follow from there (a session opened, a message sent).
    jump() {
      follow.current = true;
      toEnd();
    },
    // Stop following (a bookmark brought an earlier reply into view).
    stop() {
      follow.current = false;
      ours.current = null;
    },
    props: {
      onScroll(e: UIEvent<HTMLDivElement>) {
        const el = e.currentTarget;
        const top = el.scrollTop;
        const mine = ours.current !== null && Math.abs(top - ours.current) < 1;
        ours.current = null;
        follow.current = followAfterScroll(
          { top: last.current, follow: follow.current },
          top,
          el.scrollHeight - top - el.clientHeight,
          mine,
        );
        last.current = top;
        onScroll?.(el);
      },
      onWheel(e: WheelEvent<HTMLDivElement>) {
        if (e.deltaY < 0 && !innerScrollsUp(e.target, e.currentTarget)) leave(e.currentTarget);
      },
      onTouchStart(e: TouchEvent<HTMLDivElement>) {
        touchY.current = e.touches[0]?.clientY ?? null;
      },
      onTouchMove(e: TouchEvent<HTMLDivElement>) {
        const y = e.touches[0]?.clientY;
        // A finger moving down the screen scrolls the chat up.
        if (touchY.current !== null && y !== undefined && y > touchY.current + 2) leave(e.currentTarget);
      },
      // A press on the chat box itself, not on anything in it, is a press on its scrollbar.
      onPointerDown(e: PointerEvent<HTMLDivElement>) {
        if (e.target === e.currentTarget) dragging.current = true;
      },
    },
  };
}
