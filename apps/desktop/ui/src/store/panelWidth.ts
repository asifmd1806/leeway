// How wide the panel on the right of a session is, when the person has dragged its edge (or widened it from the
// Files view). Kept per panel (by its label) in this browser's storage; null is the panel's own width.

import { create } from "zustand";

const KEY = "leeway-panel-width";
export const MIN_WIDTH = 280;

function stored(): Record<string, number> {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) || "{}");
    return v && typeof v === "object" ? v : {};
  } catch {
    return {};
  }
}

export const usePanelWidth = create<{ widths: Record<string, number> }>(() => ({ widths: stored() }));

// The widest the panel may be: leave the chat some room.
export const maxWidth = () => Math.max(MIN_WIDTH, Math.min(1400, window.innerWidth - 420));

export function setPanelWidth(panel: string, width: number | null) {
  const widths = { ...usePanelWidth.getState().widths };
  if (width == null) delete widths[panel];
  else widths[panel] = Math.round(Math.max(MIN_WIDTH, Math.min(maxWidth(), width)));
  usePanelWidth.setState({ widths });
  localStorage.setItem(KEY, JSON.stringify(widths));
}
