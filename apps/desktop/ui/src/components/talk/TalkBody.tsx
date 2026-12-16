// What the voice panel shows while you talk to a bot, in the window (light or dark, as the window is) and in the
// island (always black): the bot's picture and name, then
// - listening: the microphone's level, how long it has listened, a stop button, and your words as they are heard (the
//   last few, not yet settled, lighter);
// - after a turn: a row with your turn's recording (play it back, its loudness, its length, its words), and under it
//   the bot's reply (the part said so far darker than the rest) or "Thinking" while it answers; a speaker button stops
//   it being said.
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
    ? "grid size-7 shrink-0 place-items-center rounded-full bg-[#2c2c2e] text-white hover:bg-[#3a3a3c]"
    : "grid size-7 shrink-0 place-items-center rounded-full bg-invert text-invert-text hover:opacity-85";
  const quietButton = island
    ? "grid size-7 shrink-0 place-items-center rounded-full text-white hover:bg-[#2c2c2e]"
    : "grid size-7 shrink-0 place-items-center rounded-full text-text-2 hover:bg-surface-2 hover:text-text";
  const listening = t.phase === "listening" && (!!t.words || !t.turn);
  const elapsed = minutes(Math.max(0, (now - t.since) / 1000));
  const status =
    t.phase === "starting"
      ? "Getting ready"
      : t.phase === "error"
        ? ""
        : listening
          ? elapsed
          : t.turn && !t.turn.reply
            ? "Thinking"
            : t.speaking
              ? "Speaking"
              : elapsed;

  const stop =
    t.phase === "error" ? (
      <button type="button" aria-label="Close" className={quietButton} onClick={() => void stopTalking()}>
        <X className="size-4" />
      </button>
    ) : (
      <button type="button" aria-label="Stop talking" className={round} onClick={() => void stopTalking()}>
        <Square className="size-[11px] fill-current" />
      </button>
    );

  const head = (
    <div className={cn("flex items-center", island ? "gap-2.5" : "h-[30px] gap-2")}>
      <TalkPicture tone={tone} size={island ? 30 : 24} />
      {island ? (
        <div className="min-w-0 flex-1">
          <div className="truncate text-[14px] font-semibold leading-tight">{t.bot?.name}</div>
          {status && <div className={cn("mt-0.5 text-[12px] tabular-nums", sub)}>{status}</div>}
        </div>
      ) : (
        <>
          <span className="truncate text-[13px] font-semibold">{t.bot?.name}</span>
          <span className="flex-1" />
        </>
      )}
      {t.phase === "starting" && <LoaderCircle className={cn("size-4 animate-spin", sub)} />}
      {listening && t.phase === "listening" && <Bars levels={t.levels} tone={tone} height={island ? 20 : 18} />}
      {!island && t.phase !== "starting" && status && (listening || !t.turn?.reply) && (
        <span className={cn("min-w-7 text-right text-[12px] tabular-nums", sub)}>{status}</span>
      )}
      {t.speaking && !listening && (
        <button type="button" aria-label="Stop speaking" className={quietButton} onClick={hush}>
          <Volume2 className="size-[15px]" />
        </button>
      )}
      {stop}
    </div>
  );

  const words = cn(island ? "ml-10 mt-3 text-[16px] leading-[1.5]" : "mx-0.5 mt-2 text-[16px] leading-[1.55]");
  let body = null;
  if (t.phase === "error") {
    body = <div className={cn(words, "text-[14px]", sub)}>{t.error}</div>;
  } else if (listening || t.phase === "starting") {
    body = <div className={words}>{t.words ? <Heard text={t.words} tone={tone} /> : <span className={sub}>Listening</span>}</div>;
  } else if (t.turn) {
    body = (
      <>
        <div className={cn("flex min-w-0 items-center gap-2", island ? "ml-10 mt-3 rounded-[14px] bg-[#1c1c1e] py-1.5 pl-1.5 pr-3" : "mx-0.5 mt-2.5 rounded-xl bg-surface py-1.5 pl-1.5 pr-2.5")}>
          <button
            type="button"
            aria-label="Play what you said"
            onClick={() => playTurn(t.turn!.index)}
            className={cn(
              "grid size-6 shrink-0 place-items-center rounded-full",
              island ? "bg-[#3a3a3c] text-white" : "border border-border-strong bg-bg text-text",
            )}
          >
            <Play className="ml-px size-[9px] fill-current" />
          </button>
          {t.turn.peaks.length > 0 && <Bars levels={downTo(t.turn.peaks, 22)} tone={tone} dim height={16} />}
          <span className={cn("shrink-0 text-[12px] tabular-nums", sub)}>{minutes(t.turn.secs)}</span>
          <span className={cn("min-w-0 flex-1 truncate text-[13px]", island ? "text-[#8e8e93]" : "text-text-2")}>{t.turn.said}</span>
        </div>
        <div className={words}>
          {t.turn.reply ? <Reply turn={t.turn} tone={tone} speaking={t.speaking} now={now} /> : <span className={sub}>Thinking</span>}
        </div>
        {t.error && <div className={cn(words, "mt-1 text-[13px]", sub)}>{t.error}</div>}
      </>
    );
  }
  return (
    <>
      {head}
      {body}
    </>
  );
}

// `peaks` in `n` bars, each the loudest of its part.
function downTo(peaks: number[], n: number): number[] {
  if (peaks.length <= n) return peaks;
  return Array.from({ length: n }, (_, i) => Math.max(...peaks.slice(Math.floor((i * peaks.length) / n), Math.floor(((i + 1) * peaks.length) / n))));
}
