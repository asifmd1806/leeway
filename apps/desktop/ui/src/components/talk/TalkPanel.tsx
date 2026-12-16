// The voice panel at the top centre of the window, for talking to a bot while Leeway is in front. Idle, it is a small
// pill with the primary bot's picture and name that starts talking to it; the shortcut and the menu bar's menu start
// it too (they tell this window through "leeway://talk-window"). Talking, it grows into a panel (TalkBody).

import { AudioLines } from "lucide-react";
import { useEffect } from "react";
import { useVoiceReady } from "@/components/chat/Mic";
import { BotPicture } from "@/components/bots/BotPicture";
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
  const box = "fixed left-1/2 top-[52px] -translate-x-1/2 border border-border bg-bg text-text shadow-[0_8px_28px_rgba(0,0,0,0.14)]";
  if (phase === "off") {
    if (!ready || !primary) return null;
    return (
      <button
        type="button"
        onClick={() => void talkTo()}
        aria-label={`Talk to ${primary.name}`}
        className={`${box} z-20 flex h-[34px] items-center gap-2 rounded-full pl-[5px] pr-3 text-[13px] font-medium transition-colors hover:bg-surface`}
      >
        <BotPicture name={primary.name} picture={primary.picture} size="sm" />
        <span className="max-w-48 truncate">{primary.name}</span>
        <AudioLines className="size-[15px] text-text-2" />
      </button>
    );
  }
  return (
    <div role="dialog" aria-label="Talking" className={`${box} pointer-events-auto z-[45] w-[560px] max-w-[calc(100vw-24px)] rounded-[18px] pb-[14px] pl-3 pr-2.5 pt-2.5`}>
      <TalkBody tone="window" />
    </div>
  );
}
