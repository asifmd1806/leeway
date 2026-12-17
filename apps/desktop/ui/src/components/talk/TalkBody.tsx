// What the voice panel shows while you talk to a bot, in the window (light or dark, as the window is) and in the
// island (always black), kept small:
// - listening: one line with the bot's picture, your last words as they are heard (the last few, not yet settled,
//   lighter), the microphone's level, how long it has listened and a stop button;
// - after a turn: the bot's name, a row with your turn's recording (play it back, its length, its words), and under
//   it the bot's reply (the part said so far darker than the rest) or "Thinking" while it answers; a speaker button
//   stops it being said.
// The stop button ends the conversation.

import { Bot as BotIcon, LoaderCircle, Play, Square, Volume2, X } from "lucide-react";
import { useEffect, useState } from "react";
import { BOT_ICONS } from "@/components/bots/BotPicture";
import { cn } from "@/lib/cn";
import { hush, playTurn, saidSoFar, stopTalking, useTalk, type TalkTurn } from "@/store/talk";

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

function Reply({ turn, tone, speaking, now }: { turn: TalkTurn; tone: Tone; speaking: boolean; now: number }) {
  const said = saidSoFar(turn, speaking, now);
  // Light up to the end of a word.
  const at = said >= turn.reply.length ? said : Math.max(0, turn.reply.lastIndexOf(" ", said));
  return (
    <>
      {turn.reply.slice(0, at)}
      <span className={tone === "island" ? "text-[#6e6e73]" : "text-text-3"}>{turn.reply.slice(at)}</span>
    </>
  );
}

export function TalkBody({ tone }: { tone: Tone }) {
  const t = useTalk();
  const now = useNow(t.phase !== "off");
  const island = tone === "island";
  const sub = island ? "text-[#8e8e93]" : "text-text-3";
  const round = island
    ? "grid size-5 shrink-0 place-items-center rounded-full bg-[#2c2c2e] text-white hover:bg-[#3a3a3c]"
    : "grid size-5 shrink-0 place-items-center rounded-full bg-invert text-invert-text hover:opacity-85";
  const quietButton = island
    ? "grid size-5 shrink-0 place-items-center rounded-full text-white hover:bg-[#2c2c2e]"
    : "grid size-5 shrink-0 place-items-center rounded-full text-text-2 hover:bg-surface-2 hover:text-text";
  const listening = t.phase === "listening" && (!!t.words || !t.turn);
  const elapsed = minutes(Math.max(0, (now - t.since) / 1000));

  const stop =
    t.phase === "error" ? (
      <button type="button" aria-label="Close" className={quietButton} onClick={() => void stopTalking()}>
        <X className="size-3" />
      </button>
    ) : (
      <button type="button" aria-label="Stop talking" className={round} onClick={() => void stopTalking()}>
        <Square className="size-[7px] fill-current" />
      </button>
    );

  // Listening, getting ready or stopped by an error: one line.
  if (listening || t.phase === "starting" || t.phase === "error" || !t.turn) {
    const line =
      t.phase === "error" ? (
        <span className={sub}>{t.error}</span>
      ) : t.phase === "starting" ? (
        <span className={sub}>Getting ready</span>
      ) : t.words ? (
        <Heard text={lastWords(t.words, 6)} tone={tone} />
      ) : (
        <span className={sub}>Listening</span>
      );
    return (
      <div className="flex h-6 items-center gap-2">
        <TalkPicture tone={tone} size={18} />
        <span className="min-w-0 flex-1 truncate text-[12px]">{line}</span>
        {t.phase === "starting" && <LoaderCircle className={cn("size-3 animate-spin", sub)} />}
        {t.phase === "listening" && <Bars levels={t.levels.slice(-10)} tone={tone} height={12} />}
        {t.phase === "listening" && <span className={cn("text-[11px] tabular-nums", sub)}>{elapsed}</span>}
        {stop}
      </div>
    );
  }

  // After a turn: what you said, then the reply.
  const turn = t.turn!;
  return (
    <>
      <div className="flex h-6 items-center gap-2">
        <TalkPicture tone={tone} size={18} />
        <span className="truncate text-[12px] font-medium">{t.bot?.name}</span>
        <span className="flex-1" />
        {!turn.reply && !turn.done && <span className={cn("text-[11px]", sub)}>Thinking</span>}
        {t.speaking && (
          <button type="button" aria-label="Stop speaking" className={quietButton} onClick={hush}>
            <Volume2 className="size-3" />
          </button>
        )}
        {stop}
      </div>
      <div className={cn("mt-1.5 flex min-w-0 items-center gap-1.5 rounded-lg py-1 pl-1 pr-2", island ? "bg-[#1c1c1e]" : "bg-surface")}>
        <button
          type="button"
          aria-label="Play what you said"
          onClick={() => playTurn(turn.index)}
          className={cn(
            "grid size-4 shrink-0 place-items-center rounded-full",
            island ? "bg-[#3a3a3c] text-white" : "border border-border-strong bg-bg text-text",
          )}
        >
          <Play className="ml-px size-[7px] fill-current" />
        </button>
        <span className={cn("shrink-0 text-[11px] tabular-nums", sub)}>{minutes(turn.secs)}</span>
        <span className={cn("min-w-0 flex-1 truncate text-[11px]", island ? "text-[#8e8e93]" : "text-text-2")}>{turn.said}</span>
      </div>
      {turn.reply && (
        <div className="scroll-hidden mt-1.5 max-h-[84px] overflow-y-auto px-0.5 text-[12px] leading-[1.45]">
          <Reply turn={turn} tone={tone} speaking={t.speaking} now={now} />
        </div>
      )}
      {t.error && <div className={cn("mt-1 px-0.5 text-[11px]", sub)}>{t.error}</div>}
    </>
  );
}

// The last `n` words of `text`, so the line shows what is being said now.
function lastWords(text: string, n: number): string {
  const words = text.split(/\s+/).filter(Boolean);
  return (words.length > n ? "… " : "") + words.slice(-n).join(" ");
}
