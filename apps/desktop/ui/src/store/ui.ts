// The window's own choices: its look (Settings > Appearance), how the chat shows a session (transcript view and
// width, Settings > Session) and where previews and canvases open. The window keeps them itself (lib/persisted), and
// the backend never sees them. Older versions kept them in the backend's desktop.json; they're taken from there once.

import { create } from "zustand";
import {
  applyAppearance,
  applyWidth,
  cleanLook,
  DEFAULT_LOOK,
  DEFAULT_VIEW,
  oldCopies,
  viewOf,
} from "@/lib/appearance";
import { forget, hasKept, load, save, type Kept } from "@/lib/persisted";
import type { AppInfo, Appearance, ChatPrefs, PanelPrefs, ViewPrefs } from "@/lib/types";

export interface UiPrefs {
  look: Appearance;
  view: ViewPrefs;
  panels: PanelPrefs;
  chat: ChatPrefs;
}

export const DEFAULT_PANELS: PanelPrefs = { open_canvas: true };

const panelsOf = (p?: Partial<PanelPrefs> | null): PanelPrefs => ({ open_canvas: p?.open_canvas !== false });

export const DEFAULT_CHAT: ChatPrefs = { enter: "queue" };

export const chatOf = (p?: Partial<ChatPrefs> | null): ChatPrefs => ({
  enter: p?.enter === "steer" ? "steer" : "queue",
});

export function cleanUi(p?: Partial<UiPrefs> | null): UiPrefs {
  return { look: cleanLook(p?.look), view: viewOf(p?.view), panels: panelsOf(p?.panels), chat: chatOf(p?.chat) };
}

const KEPT: Kept<UiPrefs> = {
  key: "leeway-ui",
  fallback: { look: DEFAULT_LOOK, view: DEFAULT_VIEW, panels: DEFAULT_PANELS, chat: DEFAULT_CHAT },
  read: (raw, version) =>
    version === 1 && raw && typeof raw === "object" ? cleanUi(raw as Partial<UiPrefs>) : undefined,
};

// Before the first start of this version has the backend's copy, the window opens with the copies older versions
// left in its storage, so it isn't in the wrong look for a moment.
function first(): UiPrefs {
  if (hasKept(KEPT.key)) return load(KEPT);
  const old = oldCopies();
  return cleanUi({ look: old.look as Appearance, view: old.view as ViewPrefs });
}

interface UiState extends UiPrefs {
  /** Settings > Session's transcript view and width while its dialog is open and not saved. */
  preview: ViewPrefs | null;
}

export const useUi = create<UiState>(() => ({ ...first(), preview: null }));

const get = useUi.getState;

/** The look the window keeps now, read again from its storage (for the island, which starts no stores). */
export const keptLook = (): Appearance => first().look;

/** The choices now, applied to the window. */
export function applyUi() {
  const s = get();
  applyAppearance(s.look);
  applyWidth(s.preview || s.view);
}

/** Change and keep some of the choices. */
export function setUi(p: Partial<UiPrefs>, requirePersistence = false) {
  const s = cleanUi({ ...get(), ...p });
  if (requirePersistence) {
    save(KEPT, s);
    // Do not report a custom wallpaper saved if the window's storage quota or permissions rejected it.
    if (JSON.stringify(load(KEPT)) !== JSON.stringify(s))
      throw new Error(
        "Could not save the wallpaper in this window's storage. Try a smaller image or remove an unused wallpaper.",
      );
  }
  useUi.setState({ ...s, preview: null });
  if (!requirePersistence) save(KEPT, s);
  applyUi();
}

/** Once, when this window has kept nothing yet: take the choices an older version left in desktop.json. */
export function takeOldChoices(info: AppInfo | null | undefined) {
  if (hasKept(KEPT.key)) return;
  const old = info?.legacy_ui;
  const cur = get();
  setUi({
    look: old?.appearance ? cleanLook(old.appearance) : cur.look,
    view:
      old?.transcript || old?.width
        ? viewOf({ transcript: old.transcript as ViewPrefs["transcript"], width: old.width as ViewPrefs["width"] })
        : cur.view,
    panels: old?.panels ? panelsOf(old.panels) : cur.panels,
  });
  forget("leeway-appearance");
  forget("leeway-session");
}

export const viewPrefs = (): ViewPrefs => get().preview || get().view;
