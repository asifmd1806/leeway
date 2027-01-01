// The pill at the top centre of the window, with the primary bot's picture, that starts talking to it. In the desktop app
// the conversation shows in the island over the whole screen (Island.tsx), and the pill hides while it runs. The web
// app has no island: there the pill grows into a panel in the page (TalkBody).

import { AudioLines } from "lucide-react";
import { useEffect } from "react";
import { createPortal } from "react-dom";
import { BotPicture } from "@/components/bots/BotPicture";
import { Tip } from "@/components/ui/tip";
import { WEB } from "@/lib/transport";
import { useGlassAppearance } from "@/lib/appearance";
import { useApp } from "@/store/app";
import { pickBot, startTalking, stopTalking, useTalkPhase, useVoiceReady } from "@/store/talk";
import { TalkBody } from "./TalkBody";

export function TalkPanel() {
  const ready = useVoiceReady();
  const glass = useGlassAppearance();
  const bots = useApp((s) => s.bots);
  const phase = useTalkPhase();
  const primary = pickBot(bots);

  useEffect(() => {
    if (!WEB || phase === "off") return;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented) void stopTalking();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [phase]);

  // The idle launcher belongs to the window header's flexible centre, not a fixed overlay
  // over the session toolbar. The active native conversation still lives in Island.tsx.
  const surface = "border border-border bg-bg text-text shadow-[0_4px_16px_rgba(0,0,0,0.10)]";
  if (phase === "off") {
    if (!ready || !primary) return null;
    return (
      <Tip label={`Talk to ${primary.name}`}>
        <button
          type="button"
          onClick={() => void startTalking()}
          aria-label={`Talk to ${primary.name}`}
          className={`${surface} flex h-6 shrink-0 items-center gap-1.5 rounded-full pl-[3px] pr-2 transition-colors hover:bg-surface`}
        >
          <BotPicture name={primary.name} picture={primary.picture} size="sm" />
          <AudioLines className="size-3 text-text-2" />
        </button>
      </Tip>
    );
  }
  if (!WEB) return null;
  // Portal past the frosted titlebar's stacking/containing block. Start below the two chrome rows.
  return createPortal(
    <div
      role="dialog"
      aria-label="Talking"
      className={`${surface} fixed left-1/2 ${glass ? "top-[84px]" : "top-[76px]"} -translate-x-1/2 pointer-events-auto z-[45] w-[344px] rounded-[14px] p-2 max-w-[calc(100vw-24px)]`}
    >
      <TalkBody tone="window" />
    </div>,
    document.body,
  );
}
