// Playing in Studio's engine: the frames and sound of an edit, or of a media file the web view can't play (ProRes,
// MKV and the like), drawn on the CPU or the GPU as Settings > Studio > Render on says. The Edit panel plays its edit
// with these; FilePlayer plays a file the same way.
import { Pause, Play } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { Empty } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { logToApp } from "@/lib/applog";
import { decodeStudioWav } from "@/lib/studioAudio";
import { clock, US } from "@/lib/timeline";
import { projectMediaUrl, spaceMediaUrl } from "@/lib/transport";
import { useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { fileState, frameOf, soundOf, type EditState, type Source } from "@/store/studio";
import { Tool } from "./EditView";

const CHUNK = 1 * US; // sound is asked for a second at a time while playing

const keyOf = (src: Source) => ("edit" in src ? `e:${src.edit}` : `f:${src.file}`);

// The playhead, and playing from it: the sound is fetched a second ahead and the playhead follows its clock.
export function usePlayer(src: Source, end: number) {
  const key = keyOf(src);
  const source = useRef(src);
  source.current = src;
  const [time, setTime] = useState(0);
  const [playing, setPlaying] = useState(false);
  const audio = useRef<AudioContext | null>(null);
  const run = useRef(0); // which play the timers belong to
  const sources = useRef<AudioBufferSourceNode[]>([]);

  const ctx = () => {
    if (!audio.current && typeof AudioContext !== "undefined") audio.current = new AudioContext();
    return audio.current;
  };

  const stop = useCallback(() => {
    run.current++;
    for (const s of sources.current) s.stop();
    sources.current = [];
    setPlaying(false);
  }, []);

  const play = useCallback(
    async (from: number) => {
      stop();
      const mine = run.current;
      const start = from >= end ? 0 : from;
      setPlaying(true);
      let warned = false;
      const audioFailed = (error: unknown) => {
        if (run.current !== mine || warned) return;
        warned = true;
        logToApp("warn", String(error), "studio audio playback");
        toast("Studio couldn't play the audio. The picture will continue.");
      };
      let ac: AudioContext | null = null;
      try {
        ac = ctx();
        if (ac) await ac.resume();
        else audioFailed(new Error("Web Audio is unavailable"));
      } catch (e) {
        audioFailed(e);
        ac = null;
      }
      if (run.current !== mine) return;
      // The playhead's clock: the sound's when there is sound, the page's otherwise.
      const t0 = ac ? ac.currentTime + 0.2 : performance.now() / 1000 + 0.2;
      const now = () => (ac ? ac.currentTime : performance.now() / 1000);
      let next = start;
      const queue = async () => {
        while (ac && run.current === mine && next < end && next - start < (now() - t0) * US + 2 * CHUNK) {
          const at = next;
          next += CHUNK;
          try {
            const buf = await decodeStudioWav(ac, await soundOf(source.current, at, Math.min(CHUNK, end - at)));
            if (run.current !== mine) return;
            const node = ac.createBufferSource();
            node.buffer = buf;
            node.connect(ac.destination);
            const when = t0 + (at - start) / US;
            const late = ac.currentTime - when;
            if (late >= buf.duration) continue;
            node.start(Math.max(when, ac.currentTime), Math.max(0, late));
            sources.current.push(node);
          } catch (e) {
            // Keep the picture playing, but report the first failure of this play rather than silently muting it.
            audioFailed(e);
          }
        }
      };
      const tick = () => {
        if (run.current !== mine) return;
        const t = start + Math.max(0, now() - t0) * US;
        if (t >= end) {
          setTime(end);
          stop();
          return;
        }
        setTime(t);
        void queue();
        requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    },
    [key, end, stop],
  );

  // A short burst of sound at the scrubbed time, at most every 120 ms.
  const last = useRef(0);
  const blip = useCallback(
    async (t: number) => {
      if (performance.now() - last.current < 120) return;
      last.current = performance.now();
      try {
        const ac = ctx();
        if (!ac) return;
        await ac.resume();
        const buf = await decodeStudioWav(ac, await soundOf(source.current, t, 120_000));
        const node = ac.createBufferSource();
        node.buffer = buf;
        node.connect(ac.destination);
        node.start();
      } catch (e) {
        // Scrubbing is frequent: log failures without interrupting the editor with a toast each time.
        logToApp("warn", String(e), "studio audio scrub");
      }
    },
    [key],
  );

  useEffect(() => stop, [key, stop]);
  useEffect(() => () => void audio.current?.close(), []);
  // The edit got shorter than the playhead.
  useEffect(() => {
    if (time > end) setTime(end);
  }, [time, end]);

  const seek = useCallback(
    (t: number, sound = false) => {
      stop();
      const at = Math.max(0, Math.min(t, end));
      setTime(at);
      if (sound) void blip(at);
    },
    [end, stop, blip],
  );

  return { time, playing, seek, toggle: () => (playing ? stop() : void play(time)) };
}

export type Player = ReturnType<typeof usePlayer>;

// The frame at `time`: one asked for at a time, the newest time once the last comes back.
export function useFrame(src: Source, revision: number, time: number, size: number) {
  const key = keyOf(src);
  const [frame, setFrame] = useState<{ picture: string; missing: string } | null>(null);
  const busy = useRef(false);
  const want = useRef({ time, revision, size, key, src });
  want.current = { time, revision, size, key, src };
  const pull = useCallback(async () => {
    if (busy.current) return;
    busy.current = true;
    let asked = { ...want.current };
    try {
      for (;;) {
        const f = await frameOf(asked.src, asked.time, asked.size).catch(() => null);
        if (f) setFrame({ picture: f.picture, missing: f.missing });
        const w = want.current;
        if (w.time === asked.time && w.revision === asked.revision && w.size === asked.size && w.key === asked.key)
          break;
        asked = { ...w };
      }
    } finally {
      busy.current = false;
    }
  }, []);
  useEffect(() => {
    if (size > 0) void pull();
  }, [key, revision, time, size, pull]);
  return frame;
}

// The short side a frame is drawn at for a viewer `viewH` pixels high: the viewer's, in device pixels, by steps so a
// resize doesn't ask anew.
export function frameSize(viewH: number, width: number, height: number) {
  const side = height > width ? (viewH * width) / Math.max(1, height) : viewH;
  return Math.min(1080, Math.ceil((side * (window.devicePixelRatio || 1)) / 90) * 90);
}

// The height of the element `ref` holds, kept up to date.
export function useHeight() {
  const ref = useRef<HTMLDivElement>(null);
  const [h, setH] = useState(0);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setH(el.clientHeight));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [ref, h] as const;
}

// Play or pause, the playhead's time, a bar to scrub (with sound) and the edit's length.
export function Transport({ player, duration }: { player: Player; duration: number }) {
  const bar = useRef<HTMLDivElement>(null);
  const at = (x: number) => {
    const r = bar.current!.getBoundingClientRect();
    return ((x - r.left) / Math.max(1, r.width)) * duration;
  };
  const down = (e: React.PointerEvent) => {
    e.currentTarget.setPointerCapture(e.pointerId);
    player.seek(at(e.clientX), true);
  };
  const move = (e: React.PointerEvent) =>
    e.currentTarget.hasPointerCapture(e.pointerId) && player.seek(at(e.clientX), true);
  const share = duration ? Math.min(1, player.time / duration) : 0;
  return (
    <div className="flex shrink-0 items-center gap-2 border-b border-border px-2 py-1">
      <Tool label={player.playing ? "Pause" : "Play"} keys="Space" onClick={player.toggle}>
        {player.playing ? <Pause /> : <Play />}
      </Tool>
      <span className="w-[52px] font-code text-[11.5px] tabular-nums text-text">{clock(player.time, true)}</span>
      <div
        ref={bar}
        role="slider"
        aria-label="Playhead"
        aria-valuemin={0}
        aria-valuemax={duration}
        aria-valuenow={Math.round(player.time)}
        onPointerDown={down}
        onPointerMove={move}
        className="relative h-4 flex-1 cursor-pointer touch-none"
      >
        <div className="absolute inset-x-0 top-1/2 h-[3px] -translate-y-1/2 rounded-full bg-surface-2" />
        <div
          className="absolute left-0 top-1/2 h-[3px] -translate-y-1/2 rounded-full bg-text-2"
          style={{ width: `${share * 100}%` }}
        />
        <div
          className="absolute top-1/2 size-2.5 -translate-x-1/2 -translate-y-1/2 rounded-full bg-text"
          style={{ left: `${share * 100}%` }}
        />
      </div>
      <span className="font-code text-[11.5px] tabular-nums text-text-3">{clock(duration)}</span>
    </div>
  );
}

// A media file played in Studio's engine, for the files the web view can't play. `failed` says it can't be played at
// all.
export function FilePlayer({ file, className, failed }: { file: string; className?: string; failed: string }) {
  const [state, setState] = useState<EditState | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setState(null);
    setError(null);
    let live = true;
    fileState(file).then(
      (s) => live && setState(s),
      () => live && setError(failed),
    );
    return () => {
      live = false;
    };
  }, [file, failed]);
  if (error) return <Empty className="p-4">{error}</Empty>;
  if (!state) return <Empty className="p-4">Loading…</Empty>;
  return <Played file={file} state={state} className={className} />;
}

function Played({ file, state, className }: { file: string; state: EditState; className?: string }) {
  const src: Source = { file };
  const player = usePlayer(src, state.duration);
  const [viewer, viewH] = useHeight();
  const frame = useFrame(src, state.revision, Math.round(player.time), frameSize(viewH, state.width, state.height));
  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === " " && !e.metaKey && !e.ctrlKey && !e.altKey) {
      e.preventDefault();
      player.toggle();
    }
  };
  return (
    <div className={className} tabIndex={-1} onKeyDown={onKey}>
      <div ref={viewer} className="relative min-h-0 flex-1 bg-black">
        {frame && (
          <img src={frame.picture} alt="" draggable={false} className="absolute inset-0 size-full object-contain" />
        )}
        {frame?.missing && (
          <div className="absolute bottom-1.5 left-2 right-2 truncate text-[11px] text-white/70">{frame.missing}</div>
        )}
      </div>
      <Transport player={player} duration={state.duration} />
    </div>
  );
}

// Calls `cant` when the web view can't show a video's picture: an error, no picture size once its details are read
// (a ProRes movie's sound may play while its picture stays black), or no details within a few seconds. `src` starts
// the watch again; `on` false watches nothing.
export function useVideoCheck(src: string, on: boolean, cant: () => void) {
  const read = useRef(false);
  const latest = useRef(cant);
  latest.current = cant;
  useEffect(() => {
    read.current = false;
    if (!on) return;
    const t = window.setTimeout(() => !read.current && latest.current(), 5000);
    return () => window.clearTimeout(t);
  }, [src, on]);
  return {
    onError: () => on && latest.current(),
    onLoadedMetadata: (e: { currentTarget: HTMLVideoElement }) => {
      read.current = true;
      if (on && !e.currentTarget.videoWidth) latest.current();
    },
  };
}

// A media file played as it is: a picture shown, a sound or a movie played by the web view, or a movie it can't play
// (ProRes, MKV and the like) played in Studio's engine. `className` sizes the picture and the movie, `engine` the
// engine's player.
export function MediaPlayer({
  path,
  name,
  kind,
  modified,
  className,
  engine: engineClass,
}: {
  path: string;
  name: string;
  kind: string;
  modified?: number | null;
  className?: string;
  engine: string;
}) {
  const project = useApp((s) => s.projectId);
  const space = useApp((s) => s.spaceId);
  const src = space
    ? spaceMediaUrl(space, path, String(modified ?? ""))
    : project
      ? projectMediaUrl(project, path, String(modified ?? ""))
      : "";
  const [engine, setEngine] = useState(false);
  useEffect(() => setEngine(false), [src]);
  const check = useVideoCheck(src, kind === "video" && !engine, () => setEngine(true));
  if (engine && kind === "video")
    return <FilePlayer file={path} failed="This file can't be shown here." className={engineClass} />;
  return (
    <div className="flex shrink-0 justify-center border-b border-border bg-black">
      {kind === "picture" ? (
        <img src={src} alt={name} className={cn("max-w-full object-contain", className)} />
      ) : kind === "sound" ? (
        <audio key={src} src={src} controls className="m-3 w-full" />
      ) : kind === "video" ? (
        <video key={src} src={src} controls preload="metadata" {...check} className={cn("max-w-full", className)} />
      ) : (
        <Empty className="p-4">This file can't be shown here.</Empty>
      )}
    </div>
  );
}
