// Voice mode: talking to a bot out loud on a speech-to-speech model. In the desktop app the conversation always runs in
// the island, the small window over the whole screen (components/talk/Island.tsx), whether it starts from the pill at
// the top of the window, the Talk button in a bot's own chat, the shortcut or the menu bar's menu; the main window
// follows it through "leeway://talk-state" for its buttons. The web app has no island and runs it in its own page.
// One conversation runs at a time in the whole app.
//
// `talkTo` picks the bot (the one asked for, else the primary bot, else the only one) and starts voice mode in its one
// chat, on the speech-to-speech model picked in Settings > Voice. With none picked yet, the panel asks which one to
// use. Starting it switches the bot's chat to that model; what is said on both sides shows in the chat as it goes.
// `stopTalking` ends it, and the chat goes back to the model it used before.

import { useEffect, useState } from "react";
import { create } from "zustand";
import { emitTo, invoke, listenTo, WEB, windowLabel } from "@/lib/transport";
import type { Bot, SpeechModel, VoiceLive, VoiceStatus } from "@/lib/types";

export type TalkPhase = "off" | "starting" | "pick" | "live" | "error";

interface TalkState {
  phase: TalkPhase;
  bot: Bot | null;
  models: SpeechModel[]; // the choices, while the panel asks which model to use
  hearing: string; // what is being said now, as heard so far
  saying: string; // the reply so far
  levels: number[]; // the microphone's loudness, oldest first, for the meter
  since: number; // when the conversation started
  speaking: boolean;
  error: string; // why it stopped (phase "error")
}

const LEVELS = 18;
const quiet = () => Array<number>(LEVELS).fill(0);

export const useTalk = create<TalkState>(() => ({
  phase: "off",
  bot: null,
  models: [],
  hearing: "",
  saying: "",
  levels: quiet(),
  since: 0,
  speaking: false,
  error: "",
}));

// How the island's conversation goes, as the main window follows it: its bot and phase.
export const TALK_STATE = "leeway://talk-state";
// What the island listens for to end its conversation, from the main window's buttons.
export const TALK_STOP = "leeway://talk-stop";
export const useIsland = create<{ bot: string | null; phase: TalkPhase }>(() => ({ bot: null, phase: "off" }));
if (!WEB && windowLabel() === "main") {
  void listenTo(TALK_STATE, (p) => {
    const s = (p ?? {}) as { bot?: string | null; phase?: TalkPhase };
    useIsland.setState({ bot: s.bot ?? null, phase: s.phase ?? "off" });
  });
}

// Voice mode's phase with bot `id` (with any bot when none), wherever the conversation runs.
export function useTalkPhase(id?: string): TalkPhase {
  const island = useIsland((s) => (!id || s.bot === id ? s.phase : "off"));
  const here = useTalk((s) => (!id || s.bot?.id === id ? s.phase : "off"));
  return WEB ? here : island;
}

// Start voice mode with bot `id` (else the primary bot): in the island over the whole screen in the desktop app.
export function startTalking(id?: string | null) {
  if (WEB) return talkTo(id);
  return invoke("talk_start", { bot: id ?? null }).catch(() => undefined);
}

// End voice mode, wherever it runs.
export function endTalking() {
  if (WEB) return stopTalking();
  return emitTo("island", TALK_STOP).catch(() => undefined);
}

const set = useTalk.setState;
const get = useTalk.getState;

// The conversation this window follows: its bot's chat. A new one ends the old.
let run: { session: string; live: boolean } | null = null;

// The bot to talk to: the one asked for, else the primary one (once there is a bot, one always is).
export function pickBot(bots: Bot[], id?: string | null): Bot | null {
  if (id) return bots.find((b) => b.id === id) ?? null;
  return bots.find((b) => b.primary) ?? bots[0] ?? null;
}

// Whether voice mode can be used here: a build with the microphone (the desktop app).
export function useVoiceReady(): boolean {
  const [ready, setReady] = useState(false);
  useEffect(() => {
    let live = true;
    invoke<VoiceStatus>("voice_status").then(
      (s) => live && setReady(!!s.listen),
      () => undefined,
    );
    return () => {
      live = false;
    };
  }, []);
  return ready;
}

// Start voice mode with bot `id` (else the primary bot), on `model` when given (it becomes the one picked).
export async function talkTo(id?: string | null, model?: string) {
  await stopTalking(false);
  set({ phase: "starting", error: "", hearing: "", saying: "", models: [], levels: quiet(), speaking: false, since: Date.now() });
  try {
    const bots = await invoke<Bot[]>("list_bots");
    const bot = pickBot(bots, id);
    if (!bot) throw id ? "That bot is gone" : "Make a bot to talk to";
    set({ bot });
    const started = await invoke<{ pick?: boolean; session?: string }>("voice_start", { bot: bot.id, model: model ?? null });
    if (started.pick) {
      const s = await invoke<VoiceStatus>("voice_status");
      set({ phase: "pick", models: s.models });
      return;
    }
    run = { session: started.session || "", live: true };
    set({ since: Date.now() });
    void poll(run);
  } catch (e) {
    set({ phase: "error", error: String(e) });
  }
}

// End the conversation. With `show` false the panel isn't told (a new one is starting).
export async function stopTalking(show = true) {
  const r = run;
  run = null;
  if (r) r.live = false;
  if (r || get().phase === "live" || get().phase === "starting") await invoke("voice_stop").catch(() => undefined);
  if (show) set({ phase: "off", hearing: "", saying: "", models: [], levels: quiet(), speaking: false });
}

// Stop the reply being said; it goes on listening.
export function hush() {
  void invoke("voice_hush").catch(() => undefined);
}

async function poll(r: NonNullable<typeof run>) {
  while (r.live) {
    let v: VoiceLive;
    try {
      v = await invoke<VoiceLive>("voice_poll");
    } catch (e) {
      set({ phase: "error", error: String(e) });
      r.live = false;
      return;
    }
    if (!r.live) return;
    if (!v.active || v.session !== r.session) {
      // It ended, or another conversation took its place.
      r.live = false;
      if (run === r) run = null;
      set(v.session === r.session && v.error ? { phase: "error", error: v.error, speaking: false } : { phase: "off", hearing: "", saying: "", speaking: false });
      return;
    }
    const s = get();
    set({
      phase: v.connecting ? "starting" : "live",
      hearing: v.hearing || "",
      saying: v.saying || "",
      speaking: !!v.speaking,
      levels: [...s.levels.slice(1), v.level ?? 0],
    });
    await new Promise((res) => setTimeout(res, 100));
  }
}
