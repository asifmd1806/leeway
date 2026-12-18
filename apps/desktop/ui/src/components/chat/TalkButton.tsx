// Voice mode's button in a bot's own chat, left of Send, in the desktop app: a press starts talking to the bot on the
// speech-to-speech model picked in Settings > Voice (the voice panel at the top of the window shows the conversation,
// and asks which model to use when none is picked yet); another press stops it. What is said shows in the chat.

import { AudioLines, LoaderCircle, Square } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { stopTalking, talkTo, useTalk, useVoiceReady } from "@/store/talk";

export function TalkButton({ bot, off }: { bot: string; off: boolean }) {
  const ready = useVoiceReady();
  const phase = useTalk((s) => (s.bot?.id === bot ? s.phase : "off"));
  if (!ready) return null;
  const on = phase === "starting" || phase === "live";
  const label = phase === "starting" ? "Getting ready" : on ? "Stop talking" : "Talk";
  return (
    <Tip label={label}>
      <Button
        type="button"
        size="round"
        variant={on ? "outline" : "ghost"}
        aria-label={label}
        aria-pressed={on}
        disabled={off}
        onClick={() => void (on ? stopTalking() : talkTo(bot))}
        className={cn(!on && "text-text-2", phase === "live" && "mic-live")}
      >
        {phase === "starting" ? <LoaderCircle className="animate-spin" /> : on ? <Square className="!size-3.5 fill-current" /> : <AudioLines />}
      </Button>
    </Tip>
  );
}
