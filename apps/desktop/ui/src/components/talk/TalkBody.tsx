// Compact floating voice surface: live state, microphone level, duration and latest speech.
import { LoaderCircle, PhoneOff, VolumeX, X } from "lucide-react";
import { useEffect, useState } from "react";
import { cn } from "@/lib/cn";
import { hush, stopTalking, useTalk } from "@/store/talk";

type Tone = "window" | "island";

const minutes = (secs: number) => `${Math.floor(secs / 60)}:${String(Math.floor(secs % 60)).padStart(2, "0")}`;

// A clock that ticks while `on`.
function useNow(on: boolean, every = 250): number {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (!on) return;
    const t = window.setInterval(() => setNow(Date.now()), every);
    return () => window.clearInterval(t);
  }, [on, every]);
  return now;
}

function Bars({ levels, tone, dim, height = 18 }: { levels: number[]; tone: Tone; dim?: boolean; height?: number }) {
  return (
    <span aria-hidden className="flex items-center gap-[2px]" style={{ height }}>
      {levels.map((l, i) => (
        <span
          key={i}
          className={cn(
            "w-[3px] rounded-[2px]",
            tone === "island" ? (dim ? "bg-[#6e6e73]" : "bg-white") : dim ? "bg-text-3" : "bg-text",
          )}
          style={{ height: Math.max(3, Math.round(l * height)) }}
        />
      ))}
    </span>
  );
}

// The notch shows the latest speech, not a full call history. The full record stays in the bot's chat.
export function TalkBody({ tone }: { tone: Tone }) {
  const t = useTalk();
  const now = useNow(!!t.since && t.phase !== "error", 1000);
  const island = tone === "island";
  const sub = island ? "text-[#a1a1aa]" : "text-text-2";
  const live = t.phase === "live";
  const duration = t.since ? minutes(Math.max(0, (now - t.since) / 1000)) : "0:00";
  const status =
    t.phase === "error"
      ? "Call ended"
      : live
        ? t.speaking
          ? "Speaking"
          : "Listening"
        : t.since
          ? "Reconnecting"
          : "Connecting";
  const control = island ? "hover:bg-white/10" : "hover:bg-surface-2";
  const rows = [
    ...t.transcript.map((line) => ({ ...line, partial: false })),
    ...(t.hearing ? [{ speaker: "user", text: t.hearing, partial: true }] : []),
    ...(t.saying ? [{ speaker: "bot", text: t.saying, partial: true }] : []),
  ].slice(-2);
  return (
    <section aria-label="Voice call" className="flex min-w-0 flex-col gap-1.5">
      <div className="flex h-7 min-w-0 items-center gap-2">
        <span className="min-w-0 flex-1 truncate text-[12px] font-semibold">{t.bot?.name || "Voice call"}</span>
        <span role="status" className={cn("flex shrink-0 items-center gap-1 text-[10px]", sub)}>
          {t.phase === "starting" && (
            <LoaderCircle aria-hidden className="size-3 animate-spin motion-reduce:animate-none" />
          )}
          {live && <span aria-hidden className="size-1.5 rounded-full bg-emerald-500" />}
          {status}
        </span>
        <span aria-label="Call duration" className="shrink-0 text-[11px] font-medium tabular-nums">
          {duration}
        </span>
        {live && <Bars levels={t.levels.slice(-9)} tone={tone} height={13} />}
        {live && t.speaking && (
          <button
            type="button"
            aria-label="Stop speaking"
            title="Stop speaking"
            onClick={hush}
            className={cn("grid size-7 shrink-0 place-items-center rounded-full", control)}
          >
            <VolumeX aria-hidden className="size-3.5" />
          </button>
        )}
        <button
          type="button"
          aria-label={t.phase === "error" ? "Close" : t.phase === "starting" && !t.since ? "Cancel call" : "End call"}
          title={t.phase === "error" ? "Close" : "End call"}
          onClick={() => void stopTalking()}
          className="grid size-7 shrink-0 place-items-center rounded-full bg-red-600 text-white hover:bg-red-700 focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-1"
        >
          {t.phase === "error" ? <X aria-hidden className="size-3.5" /> : <PhoneOff aria-hidden className="size-3.5" />}
        </button>
      </div>
      {t.error ? (
        <p role="alert" className={cn("m-0 break-words text-[11px]", sub)}>
          {t.error}
        </p>
      ) : (
        rows.length > 0 && (
          <div
            aria-label="Latest transcribed speech"
            className={cn("space-y-1 border-t pt-1.5", island ? "border-white/12" : "border-border")}
          >
            {rows.map((line, i) => (
              <div key={i} className="flex min-w-0 items-start gap-1.5 text-[11px] leading-[1.35]">
                <span
                  className={cn("w-[45px] shrink-0 truncate font-medium", sub)}
                  title={line.speaker === "user" ? "You" : t.bot?.name || "Bot"}
                >
                  {line.speaker === "user" ? "You" : t.bot?.name || "Bot"}
                </span>
                <span
                  className={cn(
                    "flex max-h-[2.7em] min-w-0 flex-1 flex-col justify-end overflow-hidden",
                    line.partial && sub,
                  )}
                  title={line.text}
                  data-transcript-tail
                >
                  <span className="shrink-0 [overflow-wrap:anywhere]">{recentWords(line.text)}</span>
                </span>
              </div>
            ))}
          </div>
        )
      )}
    </section>
  );
}

function recentWords(text: string): string {
  // Limit very long single words too, without splitting UTF-16 surrogate pairs.
  const chars = Array.from(text);
  const bounded = chars.length > 256 ? chars.slice(-256).join("") : text;
  let words = bounded.trim().split(/\s+/).filter(Boolean);
  if (chars.length > 256 && !/\s/u.test(chars[chars.length - 257]) && !/^\s/u.test(bounded) && words.length > 1) {
    words = words.slice(1);
  }
  return chars.length > 256 || words.length > 24 ? `… ${words.slice(-24).join(" ")}` : text;
}
