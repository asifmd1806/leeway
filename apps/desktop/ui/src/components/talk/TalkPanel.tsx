// The voice panel at the top centre of the window, for talking to a bot while Leeway is in front. Idle, it is a small
// pill with the primary bot's picture that starts talking to it; the shortcut and the menu bar's menu start
// it too (they tell this window through "leeway://talk-window"). Talking, it grows into a panel (TalkBody).

import { AudioLines } from "lucide-react";
import { useEffect } from "react";
import { useVoiceReady } from "@/components/chat/Mic";
import { BotPicture } from "@/components/bots/BotPicture";
import { Tip } from "@/components/ui/tip";
import { listenTo } from "@/lib/transport";
import { useApp } from "@/store/app";
import { pickBot, stopTalking, talkTo, useTalk } from "@/store/talk";
import { TalkBody } from "./TalkBody";

export const TO_WINDOW = "leeway://talk-window";

export function TalkPanel() {
  const ready = useVoiceReady();
  const bots = useApp((s) => s.bots);
  const phase = useTalk((s) => s.phase);
  const primary = pickBot(bots);

  useEffect(() => {
    const off = listenTo(TO_WINDOW, (p) => void talkTo((p as { bot?: string | null } | null)?.bot ?? null));
    return () => void off.then((f) => f());
  }, []);

  useEffect(() => {
    if (phase === "off") return;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented) void stopTalking();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [phase]);

  // Idle it stays under dialogs; talking, over them.
  const box = "fixed left-1/2 top-[52px] -translate-x-1/2 border border-border bg-bg text-text shadow-[0_4px_16px_rgba(0,0,0,0.10)]";
  const turn = useTalk((s) => !!s.turn && s.phase !== "starting" && s.phase !== "error");
  if (phase === "off") {
    if (!ready || !primary) return null;
    return (
      <Tip label={`Talk to ${primary.name}`}>
        <button
          type="button"
          onClick={() => void talkTo()}
          aria-label={`Talk to ${primary.name}`}
          className={`${box} z-20 flex h-6 items-center gap-1.5 rounded-full pl-[3px] pr-2 transition-colors hover:bg-surface`}
        >
          <BotPicture name={primary.name} picture={primary.picture} size="sm" />
          <AudioLines className="size-3 text-text-2" />
        </button>
      </Tip>
    );
  }
  return (
    <div role="dialog" aria-label="Talking" className={`${box} pointer-events-auto z-[45] ${turn ? "w-[380px] rounded-[14px] p-2" : "w-[300px] rounded-full py-1 pl-1 pr-1.5"} max-w-[calc(100vw-24px)]`}>
      <TalkBody tone="window" />
    </div>
  );
}
