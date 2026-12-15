// The microphone in the message box, left of Send. It shows once Settings > Voice models has voice on and its models
// in, in the desktop app. A press starts listening: the words heard go into the message after what was typed, and
// grow as they are said. Another press stops it; the last words are written down and the message waits for Send.

import { LoaderCircle, Mic as MicIcon } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { invoke } from "@/lib/transport";
import type { VoiceHeard, VoiceStatus } from "@/lib/types";
import { useApp } from "@/store/app";
import { toast } from "@/store/toast";

// Whether voice input can be used here: on, its models in, and a build with the microphone. Checked again every few
// seconds while the models are still coming.
function useVoiceReady(): boolean {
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
        const ok = s.ready && s.listen;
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

export function Mic({ draft, put, off }: { draft: string; put: (text: string) => void; off: boolean }) {
  const ready = useVoiceReady();
  const [state, setState] = useState<"idle" | "loading" | "listening" | "stopping">("idle");
  // What the message held when listening began, and the latest draft, for the poll to write after.
  const base = useRef("");
  const latest = useRef(draft);
  latest.current = draft;
  const timer = useRef<number | undefined>(undefined);

  useEffect(() => () => window.clearTimeout(timer.current), []);

  const poll = async (id: number) => {
    let h: VoiceHeard;
    try {
      h = await invoke<VoiceHeard>("voice_listen_poll");
    } catch (e) {
      toast(String(e));
      setState("idle");
      return;
    }
    if (h.id !== id) return;
    if (h.text) put(base.current + h.text);
    if (!h.listening) {
      if (h.error) toast(h.error);
      setState("idle");
      return;
    }
    setState((s) => (s === "stopping" ? s : h.loading ? "loading" : "listening"));
    timer.current = window.setTimeout(() => void poll(id), 150);
  };

  const press = async () => {
    if (state === "idle") {
      const typed = latest.current.replace(/\s+$/, "");
      base.current = typed ? `${typed} ` : "";
      try {
        const h = await invoke<VoiceHeard>("voice_listen_start");
        setState(h.loading ? "loading" : "listening");
        void poll(h.id);
      } catch (e) {
        toast(String(e));
      }
    } else if (state !== "stopping") {
      setState("stopping");
      await invoke("voice_listen_stop").catch(() => undefined);
    }
  };

  if (!ready) return null;
  const on = state !== "idle";
  const label = state === "idle" ? "Speak" : state === "loading" ? "Getting ready to listen" : state === "stopping" ? "Writing down the last words" : "Stop listening";
  return (
    <Tip label={label}>
      <Button
        type="button"
        size="round"
        variant={on ? "outline" : "ghost"}
        aria-label={label}
        aria-pressed={on}
        disabled={off || state === "stopping"}
        onClick={() => void press()}
        className={cn(!on && "text-text-2", state === "listening" && "mic-live")}
      >
        {state === "loading" || state === "stopping" ? <LoaderCircle className="animate-spin" /> : <MicIcon />}
      </Button>
    </Tip>
  );
}
