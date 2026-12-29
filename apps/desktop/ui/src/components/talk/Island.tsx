// The island: Leeway's own small window over the whole screen, where every conversation in voice mode runs, over Leeway
// and every other app. Its look and place come from Settings > Voice with each start (through "leeway://talk-island",
// from the window's Talk buttons, the shortcut or the menu bar's menu):
// - notch: black and joined to the screen's edge, its corners curving into it (on a Mac at the top it sits over the
//   menu bar, like the notch grown down; at the bottom it sits on the taskbar or dock);
// - rounded: a floating panel in the app's light or dark look;
// - dot: a small black pill with the bot's picture and the level while you talk, grown into a panel for the reply.
// The desktop app puts the window in its place on the screen; the window fits itself to the shape. When the talk ends
// the shape shrinks to a bar, then hides. The main window follows the talk ("leeway://talk-state") and can end it
// ("leeway://talk-stop").

import { AudioLines, PhoneOff, Maximize2 } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { applyAppearance } from "@/lib/appearance";
import { cn } from "@/lib/cn";
import { emitTo, invoke, IS_MAC, listenTo } from "@/lib/transport";
import type { PanelPlace, PanelStyle } from "@/lib/types";
import { stopTalking, TALK_STATE, TALK_STOP, talkTo, useTalk } from "@/store/talk";
import { keptLook } from "@/store/ui";
import { Bars, TalkBody, TalkPicture } from "./TalkBody";

export const TO_ISLAND = "leeway://talk-island";
// The width the window adds on each side of the shape: the notch's curved corners, room for the rounded panel's
// shadow, and a little space from the screen's edge on the right.
const EARS = 12;

interface Start {
  bot?: string | null;
  style?: PanelStyle;
  place?: PanelPlace;
}

export function Island() {
  const phase = useTalk((s) => s.phase);
  // The bot is answering: the panel grows for its reply.
  const turn = useTalk((s) => s.phase === "live" && !!s.saying && !s.hearing);
  const [ending, setEnding] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const [style, setStyle] = useState<PanelStyle>(IS_MAC ? "notch" : "rounded");
  const [place, setPlace] = useState<PanelPlace>("top-centre");
  const shape = useRef<HTMLDivElement>(null);
  const whole = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const off = listenTo(TO_ISLAND, (p) => {
      const start = (p as Start | null) ?? {};
      if (start.style) setStyle(start.style);
      if (start.place) setPlace(start.place);
      // The rounded panel follows the app's look, which may have changed since this window opened.
      applyAppearance(keptLook());
      setEnding(false);
      setExpanded(false);
      void talkTo(start.bot ?? null);
    });
    const stop = listenTo(TALK_STOP, () => void stopTalking());
    return () => {
      void off.then((f) => f());
      void stop.then((f) => f());
    };
  }, []);

  // The main window's Talk buttons show how the talk goes.
  const bot = useTalk((s) => s.bot?.id ?? null);
  useEffect(() => {
    void emitTo("main", TALK_STATE, { bot, phase }).catch(() => undefined);
  }, [bot, phase]);

  // When the talk ends: the bar for a moment, then away.
  useEffect(() => {
    if (phase !== "off") return;
    setEnding(true);
    const t = window.setTimeout(() => void invoke("island_hide").catch(() => undefined), 2500);
    return () => window.clearTimeout(t);
  }, [phase]);

  useLayoutEffect(() => {
    const el = shape.current;
    const all = whole.current;
    if (!el || !all) return;
    const fit = () => {
      const width = Math.ceil(el.getBoundingClientRect().width) + 2 * EARS;
      void invoke("island_fit", { width, height: Math.ceil(all.getBoundingClientRect().height) }).catch(
        () => undefined,
      );
    };
    const ro = new ResizeObserver(fit);
    ro.observe(el);
    ro.observe(all);
    fit();
    return () => ro.disconnect();
  }, []);

  const bar = phase === "off" && ending;
  // The dot stays small while you talk and while it gets ready.
  const small = style === "dot" && (bar || (!expanded && (phase === "starting" || (phase === "live" && !turn))));
  const top = place !== "bottom-centre";
  const notch = style === "notch";
  const rounded = style === "rounded";
  const width = small ? undefined : bar ? 200 : 392;
  const tone = rounded ? "window" : "island";

  return (
    // The rounded panel's shadow needs room below it (above it at the bottom).
    <div
      ref={whole}
      className={cn("flex justify-center", rounded && (top ? "pb-2" : "pt-2"))}
      style={{ paddingInline: EARS }}
    >
      <div
        ref={shape}
        style={{ width }}
        className={cn(
          "relative antialiased",
          rounded ? "border border-border bg-bg text-text shadow-[0_4px_16px_rgba(0,0,0,0.14)]" : "bg-black text-white",
          notch && (top ? "island-shape" : "island-shape-bottom"),
          small
            ? "flex h-7 items-center gap-1.5 rounded-full pl-[5px] pr-1"
            : bar
              ? cn(
                  "flex h-7 items-center justify-between px-2.5",
                  notch ? (top ? "rounded-b-[12px]" : "rounded-t-[12px]") : "rounded-[14px]",
                )
              : notch
                ? top
                  ? cn("rounded-b-[18px] px-2.5 pb-2", IS_MAC ? "pt-[38px]" : "pt-2")
                  : "rounded-t-[18px] px-2.5 pb-2 pt-2"
                : "rounded-[16px] px-2.5 py-2",
        )}
      >
        {small ? (
          <Dot ending={bar} onExpand={() => setExpanded(true)} />
        ) : bar ? (
          <>
            <TalkPicture tone={tone} size={16} />
            <AudioLines className={cn("size-3", rounded ? "text-text-3" : "text-[#8e8e93]")} />
          </>
        ) : (
          <TalkBody tone={tone} />
        )}
      </div>
    </div>
  );
}

// The dot while you talk: the bot's picture, the level and a stop button.
function Dot({ ending, onExpand }: { ending: boolean; onExpand: () => void }) {
  const levels = useTalk((s) => s.levels);
  const listening = useTalk((s) => s.phase === "live");
  return (
    <>
      <TalkPicture tone="island" size={18} />
      {ending ? (
        <AudioLines className="size-3 text-[#8e8e93]" />
      ) : (
        <Bars levels={levels.slice(-6)} tone="island" dim={!listening} height={12} />
      )}
      {!ending && (
        <button
          type="button"
          aria-label="Open call profile"
          onClick={onExpand}
          className="grid size-5 place-items-center rounded-full hover:bg-white/10"
        >
          <Maximize2 aria-hidden className="size-3" />
        </button>
      )}
      {!ending && (
        <button
          type="button"
          aria-label="End call"
          className="grid size-5 shrink-0 place-items-center rounded-full bg-[#2c2c2e] text-white hover:bg-[#3a3a3c]"
          onClick={() => void stopTalking()}
        >
          <PhoneOff className="size-3" />
        </button>
      )}
    </>
  );
}
