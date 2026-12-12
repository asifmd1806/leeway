// How wide the panels beside the chat are, when the person has dragged their edges (or widened the workbench panel
// from the Files view): the sessions list on the left ("sessions"), the activity drawer ("activity") and each
// workbench panel (by its label). Kept in this window's storage, so a width stays between launches; null is the
// panel's own width.

import { create } from "zustand";
import { load, objectOf, save, type Kept } from "@/lib/persisted";

// A drag saves once it rests this long.
const DRAG_REST_MS = 400;
const KEPT: Kept<Record<string, number>> = { key: "leeway-panel-width", fallback: {}, read: objectOf({}) };
export const MIN_WIDTH = 280;

// The chat keeps at least this much room, whichever edge is dragged.
export const CHAT_MIN = 480;

// Each panel's narrowest and widest. A workbench panel, or anything not named here, gets MIN_WIDTH and maxWidth().
const LIMITS: Record<string, { min: number; max: () => number }> = {
  sessions: { min: 220, max: () => Math.min(480, window.innerWidth - CHAT_MIN - 300) },
  activity: { min: 300, max: () => Math.min(900, window.innerWidth - CHAT_MIN) },
};

function stored(): Record<string, number> {
  const v = load(KEPT);
  return Object.fromEntries(Object.entries(v).filter(([, w]) => typeof w === "number" && Number.isFinite(w)));
}

export const usePanelWidth = create<{ widths: Record<string, number> }>(() => ({ widths: stored() }));

// The widest a workbench panel may be: leave the chat some room.
export const maxWidth = () => Math.max(MIN_WIDTH, Math.min(1400, window.innerWidth - CHAT_MIN));

export function widthLimits(panel: string) {
  const l = LIMITS[panel];
  const min = l ? l.min : MIN_WIDTH;
  return { min, max: Math.max(min, l ? l.max() : maxWidth()) };
}

// `room`, when given, is the widest the panel can be right now without squeezing the chat, from the window as it is
// laid out (the other panel open or not).
export function setPanelWidth(panel: string, width: number | null, room?: number) {
  const widths = { ...usePanelWidth.getState().widths };
  if (width == null) delete widths[panel];
  else {
    const { min, max } = widthLimits(panel);
    widths[panel] = Math.round(Math.max(min, Math.min(max, room ?? max, width)));
  }
  usePanelWidth.setState({ widths });
  save(KEPT, widths, DRAG_REST_MS);
}
