import { useState } from "react";
import { cn } from "@/lib/cn";
import { CHAT_MIN, setPanelWidth, widthLimits } from "@/store/panelWidth";

// The separator on a panel's edge, between it and the chat. Drag it left or right to make the panel wider and the
// chat narrower, or the other way; double-click it to put the panel's own width back. With the keyboard, the arrow
// keys move it 16 px (64 with Shift) and Enter puts the width back. A thin line shows on hover and while dragging.
// `edge` is the panel's side the handle sits on: "right" for the sessions list, "left" for the panels on the right.
// It goes inside the panel, which must be `relative`.
export function ResizeHandle({ panel, edge, label }: { panel: string; edge: "left" | "right"; label: string }) {
  const [drag, setDrag] = useState(false);
  const [now, setNow] = useState<number | null>(null);
  const sign = edge === "right" ? 1 : -1;
  const widthOf = (el: HTMLElement) => el.parentElement?.getBoundingClientRect().width || 0;
  // How wide the panel can grow before the chat gets narrower than CHAT_MIN. The activity drawer lies over the chat,
  // so it leaves the chat's column a strip to see past it.
  const roomOf = (el: HTMLElement) => {
    const main = document.querySelector("main")?.getBoundingClientRect().width;
    if (!main) return undefined;
    return el.closest("main") ? main - 240 : widthOf(el) + main - CHAT_MIN;
  };
  const lim = widthLimits(panel);
  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-valuemin={lim.min}
      aria-valuemax={lim.max}
      aria-valuenow={now ?? undefined}
      tabIndex={0}
      title="Drag to resize. Double-click to reset."
      className={cn(
        "group absolute top-0 z-30 flex h-full w-[9px] cursor-col-resize justify-center outline-none",
        edge === "right" ? "-right-[5px]" : "-left-[5px]",
      )}
      onFocus={(e) => setNow(Math.round(widthOf(e.currentTarget)))}
      onDoubleClick={() => setPanelWidth(panel, null)}
      onKeyDown={(e) => {
        const step = e.shiftKey ? 64 : 16;
        let w: number | null | undefined;
        if (e.key === "ArrowLeft") w = widthOf(e.currentTarget) - sign * step;
        else if (e.key === "ArrowRight") w = widthOf(e.currentTarget) + sign * step;
        else if (e.key === "Enter") w = null;
        else return;
        e.preventDefault();
        setPanelWidth(panel, w, roomOf(e.currentTarget));
        const el = e.currentTarget;
        requestAnimationFrame(() => setNow(Math.round(widthOf(el))));
      }}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        const el = e.currentTarget;
        const x0 = e.clientX;
        const w0 = widthOf(el);
        const room = roomOf(el);
        el.setPointerCapture(e.pointerId);
        setDrag(true);
        // While dragging, the whole window shows the resize cursor and no text gets selected.
        document.documentElement.classList.add("resizing");
        const move = (ev: PointerEvent) => setPanelWidth(panel, w0 + sign * (ev.clientX - x0), room);
        const up = () => {
          setDrag(false);
          document.documentElement.classList.remove("resizing");
          setNow(Math.round(widthOf(el)));
          el.removeEventListener("pointermove", move);
          el.removeEventListener("pointerup", up);
          el.removeEventListener("pointercancel", up);
        };
        el.addEventListener("pointermove", move);
        el.addEventListener("pointerup", up);
        el.addEventListener("pointercancel", up);
      }}
    >
      <span
        aria-hidden
        className={cn(
          "h-full w-[3px] rounded-full bg-text-3 opacity-0 transition-opacity duration-150 group-hover:opacity-60 group-focus-visible:opacity-60",
          drag && "opacity-100 group-hover:opacity-100",
        )}
      />
    </div>
  );
}
