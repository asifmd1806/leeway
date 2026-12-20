// The keys that open the side panel's own views, the ones people know from editors: Ctrl+` the terminal (VS Code's,
// Ctrl on a Mac too), Ctrl+Shift+E the files (VS Code's Explorer) and Ctrl+Shift+B the browser (Cursor's Open
// Browser). On a Mac the files and browser keys take Cmd. Nothing here reads the platform, so it can be tested; callers
// pass IS_MAC.

export type PanelKey = "files" | "browser" | "terminal";

export interface KeyLike {
  key: string;
  code: string;
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
}

/** Which side panel view a key press asks for, or null when it asks for none. */
export function panelShortcut(e: KeyLike, mac: boolean): PanelKey | null {
  if (e.altKey) return null;
  if (e.ctrlKey && !e.shiftKey && e.code === "Backquote") return "terminal";
  const mod = mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
  if (!mod || !e.shiftKey) return null;
  const key = e.key.toLowerCase();
  if (key === "e") return "files";
  if (key === "b") return "browser";
  return null;
}

// Every key the app shows (the command palette, tips, hints) is written once here, as a spec like "Mod+Shift+E", and
// shown the way each system writes it: on a Mac with its symbols in Apple's order (⌃⌥⇧⌘, so "Mod+Alt+B" is ⌥⌘B), on
// Windows and Linux as Ctrl+Alt+Shift+B. Mod is Cmd on a Mac and Ctrl elsewhere; Ctrl is Ctrl on both. Labels only:
// which keys work is decided where they're handled (App.tsx, panelShortcut above).

export type Shortcut =
  PanelKey | "palette" | "settings" | "transcript" | "sessions" | "activity" | "save" | "commentSave" | "undo" | "redo";

export const SHORTCUTS: Record<Shortcut, string> = {
  palette: "Mod+K",
  settings: "Mod+,",
  transcript: "Mod+O",
  sessions: "Mod+B",
  activity: "Mod+Alt+B",
  files: "Mod+Shift+E",
  browser: "Mod+Shift+B",
  terminal: "Ctrl+`",
  save: "Mod+S",
  commentSave: "Mod+Enter",
  undo: "Mod+Z",
  redo: "Mod+Shift+Z",
};

const MAC_MODS: [string, string][] = [
  ["Ctrl", "⌃"],
  ["Alt", "⌥"],
  ["Shift", "⇧"],
  ["Mod", "⌘"],
];
const MAC_KEYS: Record<string, string> = { Enter: "↩", Esc: "⎋", Backspace: "⌫", Tab: "⇥" };

/** A key spec ("Mod+Shift+E") as the system writes it: ⇧⌘E on a Mac, Ctrl+Shift+E elsewhere. */
export function keyLabel(spec: string, mac: boolean): string {
  const parts = spec.split("+");
  const key = parts.pop() ?? "";
  const mods = new Set(parts.filter(Boolean));
  if (mac)
    return (
      MAC_MODS.filter(([m]) => mods.has(m))
        .map(([, sym]) => sym)
        .join("") + (MAC_KEYS[key] ?? key)
    );
  const order = ["Ctrl", "Alt", "Shift"];
  const names = order.filter((m) => mods.has(m) || (m === "Ctrl" && mods.has("Mod")));
  return [...names, key].join("+");
}

/** How one of the app's keys is written where the app shows keys (tips, the command palette). */
export function shortcutLabel(k: Shortcut, mac: boolean): string {
  return keyLabel(SHORTCUTS[k], mac);
}
