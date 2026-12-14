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

/** How a view's key is written where the app shows keys (tips, the command palette). */
export function shortcutLabel(k: PanelKey, mac: boolean): string {
  if (k === "terminal") return mac ? "⌃`" : "Ctrl+`";
  const letter = k === "files" ? "E" : "B";
  return mac ? `⇧⌘${letter}` : `Ctrl+Shift+${letter}`;
}
