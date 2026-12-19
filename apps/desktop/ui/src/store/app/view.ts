// The transcript view (Focused, Normal, Thinking, Verbose): which one the open chat uses, and picking one.

import { invoke } from "../../lib/transport";
import { toast } from "../toast";
import { DETAILS } from "../../lib/appearance";
import { setUi, useUi, viewPrefs } from "../ui";
import { cap } from "../../lib/format";
import type { Detail } from "../../lib/types";
import { type AppState, useApp } from "./state";

const set = useApp.setState;
const get = useApp.getState;

// ---- derived values ------------------------------------------------------------------------------------------------

// A bot's chats, its tasks and its routines' runs open in Focused unless a view was picked for the session.
const inBot = (s: AppState) => !!s.projectId && s.bots.some((b) => b.id === s.projectId);

// The transcript view: the open session's own, else Focused in a bot, else the window's (Settings > Session, or its
// dialog while open).
export function currentDetail(s: AppState = get()): Detail {
  const d = s.own || defaultDetail(s, viewPrefs().transcript);
  return DETAILS.includes(d) ? d : "normal";
}

// The view the open session falls back to when none was picked for it.
export const defaultDetail = (s: AppState, window: Detail): Detail => (inBot(s) ? "focused" : window);

export const useDefaultDetail = (): Detail => {
  const bot = useApp(inBot);
  const view = useUi((u) => (u.preview || u.view).transcript);
  return bot ? "focused" : view;
};

export const useDetail = (): Detail => {
  const own = useApp((s) => s.own);
  const def = useDefaultDetail();
  const d = own || def;
  return DETAILS.includes(d) ? d : "normal";
};

// ---- transcript view -------------------------------------------------------------------------------------------------

// The session menu and Ctrl+O: a transcript view for the open session, kept for it. With no session open, Ctrl+O
// changes the default (Settings > Session) instead.
export async function chooseSessionView(d: Detail) {
  set({ own: d });
  toast(`Transcript view for this session: ${cap(d)}`, 1600);
  const id = get().sessionId;
  if (!id) return; // kept once the session is saved (see the "session" event)
  try {
    await invoke("set_session_view", { id, view: d });
  } catch (e) {
    toast(`Couldn't keep the transcript view: ${e}`, 6000);
  }
}

export async function chooseDetail(d: Detail) {
  if (get().worker) return chooseSessionView(d);
  setUi({ view: { ...useUi.getState().view, transcript: d } });
  toast(`Transcript view: ${cap(d)}`, 1600);
}

export function cycleDetail() {
  const d = currentDetail();
  void chooseDetail(DETAILS[(DETAILS.indexOf(d) + 1) % DETAILS.length]);
}
