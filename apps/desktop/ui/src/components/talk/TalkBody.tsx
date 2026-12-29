import { Bot as BotIcon, LoaderCircle, PhoneOff, VolumeX, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { avatarSource } from "@/lib/botAvatars";
import { BOT_ICONS } from "@/components/bots/BotPicture";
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

export function TalkPicture({ tone, size = 24 }: { tone: Tone; size?: number }) {
  const bot = useTalk((s) => s.bot);
  if (!bot) return null;
  const style = { width: size, height: size, fontSize: Math.round(size * 0.46) };
  const pic = bot.picture;
  const avatar = avatarSource(pic);
  if (avatar)
    return (
      <img
        aria-hidden
        alt=""
        src={avatar}
        style={style}
        className="shrink-0 rounded-full bg-surface-2 object-contain"
      />
    );
  if (pic?.kind === "image")
    return <img aria-hidden alt="" src={pic.data} style={style} className="shrink-0 rounded-full object-cover" />;
  const Icon = pic?.kind === "icon" ? (BOT_ICONS.find(([n]) => n === pic.name)?.[1] ?? BotIcon) : null;
  const tones = [
    "bg-text text-bg",
    "bg-surface-2 text-text border border-border-strong",
    "bg-bg text-text-2 border border-border-strong",
  ];
  const look =
    tone === "island"
      ? "bg-white text-black"
      : Icon
        ? tones[1]
        : tones[pic?.kind === "letter" ? pic.tone : 0] || tones[0];
  return (
    <span aria-hidden style={style} className={cn("grid shrink-0 place-items-center rounded-full font-semibold", look)}>
      {Icon ? <Icon size={Math.round(size * 0.55)} strokeWidth={1.9} /> : (bot.name.trim()[0] || "?").toUpperCase()}
    </span>
  );
}

export function Bars({
  levels,
  tone,
  dim,
  height = 18,
}: {
  levels: number[];
  tone: Tone;
  dim?: boolean;
  height?: number;
}) {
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

// This panel shows settled speech plus current partials, not model reasoning or hidden tool traffic.
export function TalkBody({ tone }: { tone: Tone }) {
  const t = useTalk();
  const now = useNow(!!t.since && t.phase !== "error", 1000);
  const island = tone === "island";
  const subtle = island ? "text-[#a1a1aa]" : "text-text-2";
  const transcriptSurface = island ? "border-white/12 bg-white/5" : "border-border bg-surface";
  const secondary = island ? "border-white/20 hover:bg-white/10" : "border-border-strong hover:bg-surface-2";
  const live = t.phase === "live";
  const elapsed = minutes(Math.max(0, (now - t.since) / 1000));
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
  const scroll = useRef<HTMLDivElement>(null);
  const stop = useRef<HTMLButtonElement>(null);
  const follow = useRef(true);
  useEffect(() => {
    stop.current?.focus({ preventScroll: true });
  }, []);
  useEffect(() => {
    const el = scroll.current;
    if (el && follow.current) el.scrollTop = el.scrollHeight;
  }, [t.transcript, t.hearing, t.saying]);

  const rows = [
    ...t.transcript.map((line) => ({ ...line, partial: false })),
    ...(t.hearing ? [{ speaker: "user", text: t.hearing, partial: true }] : []),
    ...(t.saying ? [{ speaker: "bot", text: t.saying, partial: true }] : []),
  ];
  return (
    <section aria-label="Voice call profile" className="flex min-w-0 flex-col gap-4 px-2 py-2">
      <header className="flex flex-col items-center gap-1.5 text-center">
        <TalkPicture tone={tone} size={76} />
        <h2 className="m-0 max-w-full truncate text-[21px] font-semibold tracking-tight">
          {t.bot?.name || "Voice call"}
        </h2>
        <div className={cn("flex items-center justify-center gap-2 text-[12px]", subtle)} role="status">
          {t.phase === "starting" && (
            <LoaderCircle aria-hidden className="size-3 animate-spin motion-reduce:animate-none" />
          )}
          {live && <span aria-hidden className="size-2 rounded-full bg-emerald-500" />}
          {status}
        </div>
        <span aria-label="Call duration" className="text-[26px] font-medium tabular-nums">
          {t.since ? elapsed : "0:00"}
        </span>
        <Bars levels={t.levels} tone={tone} dim={!live} height={20} />
      </header>
      <div className={cn("rounded-xl border p-3", transcriptSurface)}>
        <div className="mb-2 flex items-center justify-between gap-2">
          <h3 className="m-0 text-[12px] font-semibold">Live transcript</h3>
          <span className={cn("text-[10px]", subtle)}>Recent speech · saved in chat</span>
        </div>
        <div
          ref={scroll}
          tabIndex={0}
          aria-label="Recent call transcript"
          className="max-h-[164px] min-h-[100px] overflow-y-auto rounded-sm outline-offset-2"
          onScroll={() => {
            const el = scroll.current;
            if (el) follow.current = el.scrollHeight - el.scrollTop - el.clientHeight < 20;
          }}
        >
          {rows.length === 0 ? (
            <p className={cn("m-0 text-[12px]", subtle)}>Words will appear here as they are transcribed.</p>
          ) : (
            rows.map((line, i) => (
              <div key={i} className="mb-2.5 min-w-0 text-[12px] leading-relaxed last:mb-0">
                <div className={cn("font-semibold", line.speaker === "user" ? subtle : "font-medium")}>
                  {line.speaker === "user" ? "You" : t.bot?.name || "Bot"}
                  {line.partial && <span className={cn("ml-1.5 text-[10px] font-normal", subtle)}>· transcribing</span>}
                </div>
                <p className="m-0 whitespace-pre-wrap break-words">{line.text}</p>
              </div>
            ))
          )}
        </div>
      </div>
      {t.error && (
        <p role="alert" className={cn("m-0 break-words text-[12px]", subtle)}>
          {t.error}
        </p>
      )}
      <div className="flex items-center gap-2">
        {live && t.speaking && (
          <button
            type="button"
            aria-label="Stop speaking"
            onClick={hush}
            className={cn(
              "flex h-10 items-center justify-center gap-1.5 rounded-xl border px-3 text-[12px]",
              secondary,
            )}
          >
            <VolumeX aria-hidden className="size-4" /> Stop speaking
          </button>
        )}
        <button
          ref={stop}
          type="button"
          onClick={() => void stopTalking()}
          className="flex h-10 flex-1 items-center justify-center gap-2 rounded-xl bg-red-600 text-[13px] font-semibold text-white hover:bg-red-700 focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2"
        >
          {t.phase === "error" ? <X aria-hidden className="size-4" /> : <PhoneOff aria-hidden className="size-4" />}
          {t.phase === "error" ? "Close" : t.phase === "starting" && !t.since ? "Cancel call" : "End call"}
        </button>
      </div>
    </section>
  );
}
