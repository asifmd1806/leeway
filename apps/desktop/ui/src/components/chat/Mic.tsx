// Voice in the message box, left of Send: two buttons that show once Settings > Voice models has voice on and its
// models in, in the desktop app. Talking mode shows only in a bot's own chat; dictation shows in every chat.
// - The microphone is dictation: a press starts listening, the words heard go into the message after what was typed
//   and grow as they are said, and another press stops it. The message waits for Send.
// - Talking mode (the sound-wave button) sends for you: when you finish speaking and stay quiet for the wait set in
//   Settings > Voice models, a short, soft tone plays and what you said is sent like Enter, and it goes on listening
//   for the next turn. A turn
//   finished while the agent is still answering goes into the message box's queue (Composer), sent once the turn
//   ends while the chat is on screen; in a bot's chat it goes into the turn at once. Another press stops it; words
//   not yet sent
//   stay in the message. In the main chat, the replies that come while it is on are said out loud, a sentence at a
//   time as they stream, and stopping it stops them. Talking over a reply stops it too: the speaker's sound is taken
//   out of what the microphone hears, so what you say is heard as the next turn.
// While either one is on, it is the only voice button in the box, shown as Stop, and the box hides its Send and Stop
// until it is pressed (`onLive`); the words heard stay in the message, ready to send.
// Only one of the two listens at a time, and only one listener has the microphone in the whole app: a press here
// takes it from the voice panel or another message box, and when one of them takes it, this one lets go (the words
// already in the message stay).

import { AudioLines, LoaderCircle, Mic as MicIcon, Square } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { invoke } from "@/lib/transport";
import type { VoiceHeard, VoiceStatus } from "@/lib/types";
import { type TextItem, useApp } from "@/store/app";
import { toast } from "@/store/toast";

// Whether voice input can be used here: on, its models in, and a build with the microphone. Checked again every few
// seconds while the models are still coming.
export function useVoiceReady(): boolean {
  const on = useApp((s) => !!s.info?.settings.voice?.enabled);
  const [ready, setReady] = useState(false);
  useEffect(() => {
    if (!on) {
      setReady(false);
      return;
    }
    let live = true;
    let timer: number | undefined;
    const check = async () => {
      try {
        const s = await invoke<VoiceStatus>("voice_status");
        if (!live) return;
        const ok = (s.hears ?? s.ready) && s.listen;
        setReady(ok);
        if (!ok && s.listen) timer = window.setTimeout(check, 5000);
      } catch {
        /* no voice here */
      }
    };
    void check();
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [on]);
  return ready;
}

type Mode = "dictate" | "talk";
type State = "idle" | "loading" | "listening" | "stopping";

const join = (...parts: string[]) => parts.filter(Boolean).join(" ");

// While `on`, the chat's replies that come after it turned on are handed to the speaker as they stream: each reply's
// text so far, and once more when it is finished. Turning off, or moving to another chat, stops what is being said.
function useSpokenReplies(on: boolean) {
  useEffect(() => {
    if (!on) return;
    const latest = () => useApp.getState().items.reduce((m, it) => Math.max(m, it.id), 0);
    let worker = useApp.getState().worker;
    let since = latest();
    const said = new Map<number, { length: number; done: boolean }>();
    let chain: Promise<unknown> = Promise.resolve();
    let warned = false;
    const tick = () => {
      const s = useApp.getState();
      if (s.worker !== worker) {
        worker = s.worker;
        since = latest();
        said.clear();
        chain = chain.then(() => invoke("voice_hush").catch(() => undefined));
        return;
      }
      for (const it of s.items) {
        if (it.id <= since || it.kind !== "assistant") continue;
        const r = it as TextItem;
        const done = !r.streaming;
        const before = said.get(r.id);
        if (before && (before.done || (before.length === r.text.length && !done))) continue;
        said.set(r.id, { length: r.text.length, done });
        const args = { id: `${worker}:${r.id}`, text: r.text, done };
        chain = chain.then(() =>
          invoke("voice_speak", args).catch((e) => {
            if (!warned) toast(String(e));
            warned = true;
          }),
        );
      }
    };
    const t = window.setInterval(tick, 200);
    return () => {
      window.clearInterval(t);
      void chain.then(() => invoke("voice_hush").catch(() => undefined));
    };
  }, [on]);
}

export function Mic({
  draft,
  put,
  send,
  queue,
  busy,
  off,
  speak,
  talk = true,
  onLive,
}: {
  draft: string;
  put: (text: string) => void;
  send: () => void;
  queue?: (text: string) => void;
  busy: boolean;
  off: boolean;
  speak?: boolean;
  /** Whether talking mode is offered here. */
  talk?: boolean;
  /** Told when listening starts and once it has stopped. */
  onLive?: (on: boolean) => void;
}) {
  const ready = useVoiceReady();
  const [mode, setMode] = useState<Mode | null>(null);
  const [state, setState] = useState<State>("idle");
  useSpokenReplies(!!speak && mode === "talk");
  const live = mode !== null;
  const onLiveRef = useRef(onLive);
  onLiveRef.current = onLive;
  useEffect(() => {
    onLiveRef.current?.(live);
  }, [live]);
  useEffect(() => () => onLiveRef.current?.(false), []);
  // What the message held when listening began (sent with the first turn), turns heard but not yet sent, how many
  // turns have been taken in, and the message waiting to be sent once the box shows it.
  const base = useRef("");
  const queued = useRef("");
  const taken = useRef(0);
  const sending = useRef<string | null>(null);
  const latest = useRef({ draft, busy, send, queue });
  latest.current = { draft, busy, send, queue };
  const timer = useRef<number | undefined>(undefined);
  // This box's name for the microphone, and the listen it has now (none once it stopped or something took it).
  const owner = useRef(`box:${Math.random().toString(36).slice(2)}`);
  const listen = useRef<number | null>(null);
  const idle = () => {
    listen.current = null;
    window.clearTimeout(timer.current);
    setMode(null);
    setState("idle");
  };

  // Leaving the chat or closing its tab stops this box's listen; a poll on its way then doesn't come back.
  useEffect(
    () => () => {
      const id = listen.current;
      listen.current = null;
      window.clearTimeout(timer.current);
      if (id !== null) void invoke("voice_listen_stop", { id }).catch(() => undefined);
    },
    [],
  );

  // A turn is sent once the box holds it and the agent isn't answering (the box's own Send reads what it shows).
  useEffect(() => {
    if (sending.current !== null && !busy && draft === sending.current) {
      sending.current = null;
      send();
    }
  }, [draft, busy, send]);

  const poll = async (id: number) => {
    let h: VoiceHeard;
    try {
      h = await invoke<VoiceHeard>("voice_listen_poll");
    } catch (e) {
      toast(String(e));
      idle();
      return;
    }
    if (listen.current !== id) return;
    if (h.id !== id) {
      // The voice panel or another message box took the microphone. The message already shows every word heard.
      base.current = "";
      queued.current = "";
      sending.current = null;
      idle();
      return;
    }
    const turns = h.sent || [];
    if (turns.length > taken.current) {
      queued.current = join(queued.current, ...turns.slice(taken.current));
      taken.current = turns.length;
    }
    if (sending.current === null) {
      if (queued.current && !h.text && !latest.current.busy) {
        const text = join(base.current, queued.current);
        base.current = "";
        queued.current = "";
        // The box may already show these very words, live, and then nothing changes for the effect to see.
        if (latest.current.draft === text) latest.current.send();
        else {
          sending.current = text;
          put(text);
        }
      } else if (queued.current && !h.text && latest.current.queue) {
        // The agent is still answering: the turn waits in the queue, and the box is free for the next one.
        latest.current.queue(join(base.current, queued.current));
        base.current = "";
        queued.current = "";
        put("");
      } else if (h.text || queued.current) {
        put(join(base.current, queued.current, h.text));
      }
    }
    if (!h.listening) {
      if (h.error) toast(h.error);
      idle();
      return;
    }
    setState((s) => (s === "stopping" ? s : h.loading ? "loading" : "listening"));
    timer.current = window.setTimeout(() => void poll(id), 150);
  };

  const press = async (want: Mode) => {
    if (state === "idle") {
      base.current = latest.current.draft.trim();
      queued.current = "";
      taken.current = 0;
      sending.current = null;
      try {
        const h = await invoke<VoiceHeard>("voice_listen_start", { talk: want === "talk", owner: owner.current });
        listen.current = h.id;
        taken.current = h.sent.length;
        setMode(want);
        setState(h.loading ? "loading" : "listening");
        void poll(h.id);
      } catch (e) {
        toast(String(e));
      }
    } else if (state !== "stopping" && mode === want) {
      setState("stopping");
      await invoke("voice_listen_stop", { id: listen.current }).catch(() => undefined);
    }
  };

  if (!ready) return null;
  const button = (want: Mode) => {
    const on = mode === want;
    if (mode !== null && !on) return null;
    const label = !on
      ? want === "talk"
        ? "Talk"
        : "Speak"
      : state === "loading"
        ? "Getting ready to listen"
        : state === "stopping"
          ? "Writing down the last words"
          : want === "talk"
            ? "Stop talking"
            : "Stop listening";
    const Icon = want === "talk" ? AudioLines : MicIcon;
    return (
      <Tip label={label}>
        <Button
          type="button"
          size="round"
          variant={on ? "outline" : "ghost"}
          aria-label={label}
          aria-pressed={on}
          disabled={off || (on && state === "stopping")}
          onClick={() => void press(want)}
          className={cn(!on && "text-text-2", on && state === "listening" && "mic-live")}
        >
          {on && (state === "loading" || state === "stopping") ? (
            <LoaderCircle className="animate-spin" />
          ) : on ? (
            <Square className="!size-3.5 fill-current" />
          ) : (
            <Icon />
          )}
        </Button>
      </Tip>
    );
  };
  return (
    <>
      {button("dictate")}
      {(talk || mode === "talk") && button("talk")}
    </>
  );
}
