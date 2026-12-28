// The current live speech-to-speech session is stored in the bot's ordinary chat. Keep its control in the chat header,
// separate from the text composer. The global Talk pill, menu and shortcut still launch the same voice session.
import { LoaderCircle, Phone, PhoneOff } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { endTalking, startTalking, useTalkPhase, useVoiceReady } from "@/store/talk";

export function VoiceCallButton({ bot }: { bot: string }) {
  const ready = useVoiceReady();
  const phase = useTalkPhase(bot);
  if (!ready) return null;
  const on = phase === "starting" || phase === "live";
  const label =
    phase === "starting"
      ? "Cancel voice call"
      : on
        ? "End voice call"
        : "Start voice call (conversation saved in chat)";
  return (
    <Tip label={label}>
      <Button
        type="button"
        size="icon"
        variant={on ? "outline" : "ghost"}
        aria-label={label}
        aria-pressed={on}
        onClick={() => void (on ? endTalking() : startTalking(bot))}
        className={cn(!on && "text-text-2", phase === "live" && "mic-live")}
      >
        {phase === "starting" ? <LoaderCircle className="animate-spin" /> : on ? <PhoneOff /> : <Phone />}
      </Button>
    </Tip>
  );
}
