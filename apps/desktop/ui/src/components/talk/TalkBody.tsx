// What the voice panel shows while you talk to a bot, in the window (light or dark, as the window is) and in the
// island (always black), kept small:
// - with no speech-to-speech model picked yet: which one to use, one row each;
// - listening: one line with the bot's picture, your words as they are heard (the last few, not yet settled,
//   lighter), the microphone's level, how long it has gone on and a stop button;
// - while the bot answers: its name, and under it the reply as it is said; a speaker button stops it being said.
// The stop button ends the conversation.

import { Bot as BotIcon, LoaderCircle, Square, Volume2, X } from "lucide-react";
import { useEffect, useState } from "react";
import { BOT_ICONS } from "@/components/bots/BotPicture";
import { cn } from "@/lib/cn";
import { hush, stopTalking, talkTo, useTalk } from "@/store/talk";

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

export function TalkPicture({ tone, size = 24 }: { tone: Tone; size?: number }) {
  const bot = useTalk((s) => s.bot);
  if (!bot) return null;
  const style = { width: size, height: size, fontSize: Math.round(size * 0.46) };
  const pic = bot.picture;
  if (pic?.kind === "image")
    return <img aria-hidden alt="" src={pic.data} style={style} className="shrink-0 rounded-full object-cover" />;
  const Icon = pic?.kind === "icon" ? (BOT_ICONS.find(([n]) => n === pic.name)?.[1] ?? BotIcon) : null;
  const tones = ["bg-text text-bg", "bg-surface-2 text-text border border-border-strong", "bg-bg text-text-2 border border-border-strong"];
  const look =
    tone === "island" ? "bg-white text-black" : Icon ? tones[1] : tones[pic?.kind === "letter" ? pic.tone : 0] || tones[0];
  return (
    <span aria-hidden style={style} className={cn("grid shrink-0 place-items-center rounded-full font-semibold", look)}>
      {Icon ? <Icon size={Math.round(size * 0.55)} strokeWidth={1.9} /> : (bot.name.trim()[0] || "?").toUpperCase()}
    </span>
  );
}

export function Bars({ levels, tone, dim, height = 18 }: { levels: number[]; tone: Tone; dim?: boolean; height?: number }) {
  return (
    <span aria-hidden className="flex items-center gap-[2px]" style={{ height }}>
      {levels.map((l, i) => (
        <span
          key={i}
          className={cn("w-[3px] rounded-[2px]", tone === "island" ? (dim ? "bg-[#6e6e73]" : "bg-white") : dim ? "bg-text-3" : "bg-text")}
          style={{ height: Math.max(3, Math.round(l * height)) }}
        />
      ))}
    </span>
  );
}

// Words with their last few lighter: what was heard but may still change.
function Heard({ text, tone }: { text: string; tone: Tone }) {
  const words = text.split(/\s+/).filter(Boolean);
  const cut = Math.max(0, words.length - 3);
  return (
    <>
      {words.slice(0, cut).join(" ")}
      {cut > 0 && " "}
      <span className={tone === "island" ? "text-[#6e6e73]" : "text-text-3"}>{words.slice(cut).join(" ")}</span>
    </>
  );
}

export function TalkBody({ tone }: { tone: Tone }) {
  const t = useTalk();
  const now = useNow(t.phase === "live");
  const island = tone === "island";
  const sub = island ? "text-[#8e8e93]" : "text-text-3";
  const round = island
    ? "grid size-5 shrink-0 place-items-center rounded-full bg-[#2c2c2e] text-white hover:bg-[#3a3a3c]"
    : "grid size-5 shrink-0 place-items-center rounded-full bg-invert text-invert-text hover:opacity-85";
  const quietButton = island
    ? "grid size-5 shrink-0 place-items-center rounded-full text-white hover:bg-[#2c2c2e]"
    : "grid size-5 shrink-0 place-items-center rounded-full text-text-2 hover:bg-surface-2 hover:text-text";
  const elapsed = minutes(Math.max(0, (now - t.since) / 1000));

  const stop =
    t.phase === "error" || t.phase === "pick" ? (
      <button type="button" aria-label="Close" className={quietButton} onClick={() => void stopTalking()}>
        <X className="size-3" />
      </button>
    ) : (
      <button type="button" aria-label="Stop talking" className={round} onClick={() => void stopTalking()}>
        <Square className="size-[7px] fill-current" />
      </button>
    );

  // No model picked yet: which one to use.
  if (t.phase === "pick") {
    return (
      <>
        <div className="flex h-6 items-center gap-2">
          <TalkPicture tone={tone} size={18} />
          <span className="min-w-0 flex-1 truncate text-[12px] font-medium">Voice model</span>
          {stop}
        </div>
        <div className="mt-1.5 flex flex-col gap-0.5">
          {t.models.map((m) => (
            <button
              key={m.value}
              type="button"
              onClick={() => void talkTo(t.bot?.id, m.value)}
              className={cn(
                "flex items-center justify-between gap-3 rounded-md px-1.5 py-1 text-left text-[12px]",
                island ? "hover:bg-[#2c2c2e]" : "hover:bg-surface",
              )}
            >
              <span className="truncate">{m.label}</span>
              <span className={cn("shrink-0 text-[11px]", sub)}>{m.provider_label}</span>
            </button>
          ))}
        </div>
      </>
    );
  }

  // Listening, getting ready or stopped by an error: one line.
  if (t.phase !== "live" || !t.saying || t.hearing) {
    const line =
      t.phase === "error" ? (
        <span className={sub}>{t.error}</span>
      ) : t.phase !== "live" ? (
        <span className={sub}>Getting ready</span>
      ) : t.hearing ? (
        <Heard text={lastWords(t.hearing, 6)} tone={tone} />
      ) : (
        <span className={sub}>Listening</span>
      );
    return (
      <div className="flex h-6 items-center gap-2">
        <TalkPicture tone={tone} size={18} />
        <span className="min-w-0 flex-1 truncate text-[12px]">{line}</span>
        {t.phase === "starting" && <LoaderCircle className={cn("size-3 animate-spin", sub)} />}
        {t.phase === "live" && <Bars levels={t.levels.slice(-10)} tone={tone} height={12} />}
        {t.phase === "live" && <span className={cn("text-[11px] tabular-nums", sub)}>{elapsed}</span>}
        {stop}
      </div>
    );
  }

  // The bot answering: its name, then the reply as it is said.
  return (
    <>
      <div className="flex h-6 items-center gap-2">
        <TalkPicture tone={tone} size={18} />
        <span className="truncate text-[12px] font-medium">{t.bot?.name}</span>
        <span className="flex-1" />
        {t.speaking && (
          <button type="button" aria-label="Stop speaking" className={quietButton} onClick={hush}>
            <Volume2 className="size-3" />
          </button>
        )}
        {stop}
      </div>
      <div className="scroll-hidden mt-1.5 max-h-[84px] overflow-y-auto px-0.5 text-[12px] leading-[1.45]">{t.saying}</div>
    </>
  );
}

// The last `n` words of `text`, so the line shows what is being said now.
function lastWords(text: string, n: number): string {
  const words = text.split(/\s+/).filter(Boolean);
  return (words.length > n ? "… " : "") + words.slice(-n).join(" ");
}
