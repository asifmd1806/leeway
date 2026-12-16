// Talking to a bot out loud, from the voice panel at the top of the window or the island at the top of the screen
// (components/talk). One conversation at a time in each window.
//
// `talkTo` picks the bot (the one asked for, else the primary bot, else the only one), opens its one chat and starts
// talking mode on the microphone. Each turn heard to its end goes to the bot's chat as a spoken turn (answered short),
// without opening the chat; its reply is read back from the chat as saved, shown, and said out loud. It goes on
// listening for the next turn until `stopTalking`. What was said is kept as a recording that `playTurn` plays back.

import { create } from "zustand";
import { invoke } from "@/lib/transport";
import type { Bot, HistoryEntry, VoiceHeard } from "@/lib/types";

export type TalkPhase = "off" | "starting" | "listening" | "thinking" | "reply" | "error";

export interface TalkTurn {
  index: number; // its place in the listen's turns, for playing it back
  said: string;
  secs: number;
  peaks: number[];
  reply: string; // the bot's answer so far ("" while it thinks)
  done: boolean; // the answer is complete
  spokeAt: number | null; // when it started being said, for lighting the part said so far
}

interface TalkState {
  phase: TalkPhase;
  bot: Bot | null;
  words: string; // what is being said now, as heard so far
  levels: number[]; // the microphone's loudness, oldest first, for the meter
  since: number; // when listening started
  turn: TalkTurn | null; // the last turn and its answer
  speaking: boolean;
  error: string; // why it stopped (phase "error"), or why the last turn got no answer
}

const LEVELS = 18;
const quiet = () => Array<number>(LEVELS).fill(0);

export const useTalk = create<TalkState>(() => ({
  phase: "off",
  bot: null,
  words: "",
  levels: quiet(),
  since: 0,
  turn: null,
  speaking: false,
  error: "",
}));

const set = useTalk.setState;
const get = useTalk.getState;

// The conversation running now: its listen's id, its bot's chat, how many turns are taken in. A new one ends the old.
let run: { listen: number; chat: string; taken: number; live: boolean } | null = null;

// The bot to talk to: the one asked for, else the primary one, else the only one.
export function pickBot(bots: Bot[], id?: string | null): Bot | null {
  if (id) return bots.find((b) => b.id === id) ?? null;
  return bots.find((b) => b.primary) ?? (bots.length === 1 ? bots[0] : null);
}

export async function talkTo(id?: string | null) {
  await stopTalking(false);
  set({ phase: "starting", error: "", words: "", turn: null, levels: quiet(), speaking: false, since: Date.now() });
  try {
    const bots = await invoke<Bot[]>("list_bots");
    const bot = pickBot(bots, id);
    if (!bot) throw id ? "That bot is gone" : "Make one of your bots the primary bot to talk to it";
    set({ bot });
    const chat = await invoke<string>("bot_chat", { id: bot.id });
    let h = await invoke<VoiceHeard>("voice_listen_start", { talk: true });
    if (!h.talk) {
      // The message box was taking dictation: the panel takes the microphone over.
      await invoke("voice_listen_stop");
      for (let i = 0; i < 40 && h.listening; i++) {
        await new Promise((r) => setTimeout(r, 100));
        h = await invoke<VoiceHeard>("voice_listen_poll");
      }
      h = await invoke<VoiceHeard>("voice_listen_start", { talk: true });
    }
    run = { listen: h.id, chat, taken: h.sent.length, live: true };
    set({ phase: h.loading ? "starting" : "listening", since: Date.now() });
    void poll(run);
  } catch (e) {
    set({ phase: "error", error: String(e) });
  }
}

// End the conversation: listening stops and nothing more is said. With `show` false the panel isn't told (a new one
// is starting).
export async function stopTalking(show = true) {
  const r = run;
  run = null;
  if (r) {
    r.live = false;
    await invoke("voice_listen_stop").catch(() => undefined);
    await invoke("voice_hush").catch(() => undefined);
  }
  if (show) set({ phase: "off", words: "", levels: quiet(), speaking: false });
}

// Stop what is being said, and go on listening.
export function hush() {
  void invoke("voice_hush").catch(() => undefined);
}

export function playTurn(index: number) {
  void invoke("voice_play_turn", { index }).catch((e) => set({ error: String(e) }));
}

async function poll(r: NonNullable<typeof run>) {
  while (r.live) {
    let h: VoiceHeard;
    try {
      h = await invoke<VoiceHeard>("voice_listen_poll");
    } catch (e) {
      set({ phase: "error", error: String(e) });
      r.live = false;
      return;
    }
    if (!r.live) return;
    if (h.id !== r.listen) {
      // Something else took the microphone.
      r.live = false;
      if (run === r) run = null;
      set({ phase: "off", words: "", speaking: false });
      return;
    }
    const s = get();
    const levels = [...s.levels.slice(1), h.level ?? 0];
    let turn = s.turn;
    if (h.sent.length > r.taken && s.error) set({ error: "" });
    for (let i = r.taken; i < h.sent.length; i++) {
      const rec = h.recorded?.[i];
      turn = { index: i, said: h.sent[i], secs: rec?.secs ?? 0, peaks: rec?.peaks ?? [], reply: "", done: false, spokeAt: null };
      void answer(r, turn.index, h.sent[i]);
    }
    r.taken = h.sent.length;
    if (turn && h.speaking && turn.reply && turn.spokeAt === null) turn = { ...turn, spokeAt: Date.now() };
    if (!h.listening) {
      r.live = false;
      if (run === r) run = null;
      set(h.error ? { phase: "error", error: h.error, speaking: false } : { phase: "off", words: "", speaking: false });
      return;
    }
    const phase: TalkPhase = h.loading
      ? "starting"
      : h.text
        ? "listening"
        : turn && !turn.done && !turn.reply
          ? "thinking"
          : turn?.reply
            ? "reply"
            : "listening";
    set({ phase, words: h.text, levels, turn, speaking: !!h.speaking });
    await new Promise((res) => setTimeout(res, 120));
  }
}

interface ChatView {
  history: HistoryEntry[];
  busy: boolean;
}

const answers = (v: ChatView) => v.history.filter((e) => e.kind === "assistant" && (e.text || "").trim());

// A reply as the panel shows it: Markdown's marks taken out, as the speaker leaves them out.
const plain = (text: string) =>
  text
    .replace(/^\s{0,3}(#{1,6}\s+|>\s?|[-*+]\s+)/gm, "")
    .replace(/\*\*|__|`/g, "")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1");

// Send turn `index` to the bot's chat, then read its answer back as it is saved, show it and say it.
async function answer(r: NonNullable<typeof run>, index: number, text: string) {
  const update = (f: (t: TalkTurn) => TalkTurn) =>
    set((s) => (s.turn && s.turn.index === index ? { turn: f(s.turn) } : {}));
  try {
    const before = answers(await invoke<ChatView>("read_session", { id: r.chat })).length;
    await invoke("send_to_session", { id: r.chat, text, spoken: true });
    let said = "";
    for (let tries = 0; r.live && tries < 2400; tries++) {
      await new Promise((res) => setTimeout(res, 600));
      if (!r.live || get().turn?.index !== index) return;
      const v = await invoke<ChatView>("read_session", { id: r.chat });
      const reply = answers(v)
        .slice(before)
        .map((e) => (e.text || "").trim())
        .join("\n\n");
      const done = !v.busy && !!reply;
      if (reply && (reply !== said || done)) {
        said = reply;
        update((t) => ({ ...t, reply: plain(reply), done }));
        await invoke("voice_speak", { id: `talk:${r.chat}:${r.listen}:${index}`, text: reply, done }).catch(() => undefined);
      }
      if (done || (!v.busy && tries > 10 && !reply)) {
        update((t) => ({ ...t, done: true }));
        return;
      }
    }
  } catch (e) {
    // It goes on listening; the reason shows under the turn.
    update((t) => ({ ...t, done: true }));
    set({ error: String(e) });
  }
}

// How much of a reply has been said, for lighting it: about 14 characters a second from when it started, all of it
// once it is no longer being said.
export function saidSoFar(turn: TalkTurn, speaking: boolean, now: number): number {
  if (!turn.spokeAt) return speaking ? 0 : turn.reply.length;
  if (!speaking && now - turn.spokeAt > 1500) return turn.reply.length;
  return Math.min(turn.reply.length, Math.round(((now - turn.spokeAt) / 1000) * 14));
}
