// The island: Leeway's own small window at the top centre of the screen, for talking to a bot while Leeway is
// minimised or behind other windows. On a Mac it is black and joined to the top of the screen over the menu bar, like
// the notch grown down; elsewhere it is a black panel just under the top of the screen. The shortcut and the menu
// bar's menu start it (they tell it through "leeway://talk-island"). It fits its window to itself; when the talk ends
// it shrinks to a bar, then hides.

import { AudioLines } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { cn } from "@/lib/cn";
import { invoke, IS_MAC, listenTo } from "@/lib/transport";
import { talkTo, useTalk } from "@/store/talk";
import { TalkBody, TalkPicture } from "./TalkBody";

export const TO_ISLAND = "leeway://talk-island";
const MAC = IS_MAC;
// The width the window adds around the shape, for its curved top corners.
const EARS = 12;

export function Island() {
  const phase = useTalk((s) => s.phase);
  const turn = useTalk((s) => !!s.turn);
  const [ending, setEnding] = useState(false);
  const shape = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const off = listenTo(TO_ISLAND, (p) => {
      setEnding(false);
      void talkTo((p as { bot?: string | null } | null)?.bot ?? null);
    });
    return () => void off.then((f) => f());
  }, []);

  // When the talk ends: the bar for a moment, then away.
  useEffect(() => {
    if (phase !== "off") return;
    setEnding(true);
    const t = window.setTimeout(() => void invoke("island_hide").catch(() => undefined), 2500);
    return () => window.clearTimeout(t);
  }, [phase]);

  useLayoutEffect(() => {
    const el = shape.current;
    if (!el) return;
    const fit = () => {
      const r = el.getBoundingClientRect();
      void invoke("island_fit", { width: Math.ceil(r.width) + 2 * EARS, height: Math.ceil(r.height) }).catch(() => undefined);
    };
    const ro = new ResizeObserver(fit);
    ro.observe(el);
    fit();
    return () => ro.disconnect();
  }, []);

  const bar = phase === "off" && ending;
  const width = bar ? 300 : turn && phase !== "starting" ? 620 : 540;
  return (
    <div className="flex justify-center" style={{ paddingInline: EARS }}>
      <div
        ref={shape}
        style={{ width }}
        className={cn(
          "relative bg-black text-white antialiased",
          MAC ? "island-shape" : "rounded-[22px]",
          bar
            ? cn("flex h-8 items-center justify-between px-3", MAC ? "rounded-b-[14px]" : "")
            : MAC
              ? "rounded-b-[26px] pb-[18px] pl-[18px] pr-5 pt-10"
              : "pb-[18px] pl-[18px] pr-5 pt-4",
        )}
      >
        {bar ? (
          <>
            <TalkPicture tone="island" size={20} />
            <AudioLines className="size-[15px] text-[#8e8e93]" />
          </>
        ) : (
          <TalkBody tone="island" />
        )}
      </div>
    </div>
  );
}
