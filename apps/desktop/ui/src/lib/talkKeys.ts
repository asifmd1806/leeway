// The shortcut that starts talking to the primary bot from anywhere (Settings > Voice): kept as an accelerator
// the desktop app registers ("CmdOrCtrl+Shift+L"), recorded from a key press, shown as the system shows keys (⇧⌘L on
// a Mac, Ctrl+Shift+L elsewhere), and checked against what the system and Leeway already use the keys for.

export const TALK_SHORTCUT = "CmdOrCtrl+Shift+L";

type Mod = "CmdOrCtrl" | "Ctrl" | "Alt" | "Shift" | "Super";

interface Keys {
  mods: Set<Mod>;
  key: string; // "L", "1", "Space", "F5", or a key code such as "Backquote"
}

// "Cmd" and "Ctrl" read as CmdOrCtrl on the system that has it as its main key, so a saved shortcut means the same keys.
function parse(acc: string, mac: boolean): Keys | null {
  const parts = acc
    .split("+")
    .map((p) => p.trim())
    .filter(Boolean);
  if (!parts.length) return null;
  const mods = new Set<Mod>();
  for (const p of parts.slice(0, -1)) {
    const m = p.toLowerCase();
    if (m === "cmdorctrl" || m === "commandorcontrol" || m === "cmdorcontrol" || m === "commandorctrl")
      mods.add("CmdOrCtrl");
    else if (m === "cmd" || m === "command" || m === "meta" || m === "super") mods.add(mac ? "CmdOrCtrl" : "Super");
    else if (m === "ctrl" || m === "control") mods.add(mac ? "Ctrl" : "CmdOrCtrl");
    else if (m === "alt" || m === "option") mods.add("Alt");
    else if (m === "shift") mods.add("Shift");
    else return null;
  }
  return { mods, key: parts[parts.length - 1] };
}

const ORDER: Mod[] = ["CmdOrCtrl", "Ctrl", "Super", "Alt", "Shift"];

function write(k: Keys): string {
  return [...ORDER.filter((m) => k.mods.has(m)), k.key].join("+");
}

// The same keys, written one way.
function same(a: string, b: string, mac: boolean): boolean {
  const x = parse(a, mac);
  const y = parse(b, mac);
  return !!x && !!y && write(x).toLowerCase() === write(y).toLowerCase();
}

// The key a press was, as an accelerator's last part; null for a modifier on its own or a key that can't be used.
function keyOf(e: KeyboardEvent): string | null {
  const c = e.code;
  let m = /^Key([A-Z])$/.exec(c);
  if (m) return m[1];
  m = /^Digit(\d)$/.exec(c);
  if (m) return m[1];
  if (/^F([1-9]|1\d|2[0-4])$/.test(c)) return c;
  const named: Record<string, string> = {
    Space: "Space",
    Enter: "Enter",
    Tab: "Tab",
    Escape: "Escape",
    Backspace: "Backspace",
    Delete: "Delete",
    ArrowUp: "Up",
    ArrowDown: "Down",
    ArrowLeft: "Left",
    ArrowRight: "Right",
    Home: "Home",
    End: "End",
    PageUp: "PageUp",
    PageDown: "PageDown",
    Backquote: "Backquote",
    Minus: "Minus",
    Equal: "Equal",
    Comma: "Comma",
    Period: "Period",
    Slash: "Slash",
    Semicolon: "Semicolon",
    Quote: "Quote",
    BracketLeft: "BracketLeft",
    BracketRight: "BracketRight",
    Backslash: "Backslash",
  };
  return named[c] ?? null;
}

// The shortcut a key press makes, or null while only modifiers are down.
export function shortcutFrom(e: KeyboardEvent, mac: boolean): string | null {
  const key = keyOf(e);
  if (!key) return null;
  const mods = new Set<Mod>();
  if (e.metaKey) mods.add(mac ? "CmdOrCtrl" : "Super");
  if (e.ctrlKey) mods.add(mac ? "Ctrl" : "CmdOrCtrl");
  if (e.altKey) mods.add("Alt");
  if (e.shiftKey) mods.add("Shift");
  return write({ mods, key });
}

const SHOWN: Record<string, string> = {
  Space: "Space",
  Enter: "↩",
  Tab: "⇥",
  Escape: "Esc",
  Backspace: "⌫",
  Delete: "⌦",
  Up: "↑",
  Down: "↓",
  Left: "←",
  Right: "→",
  Backquote: "`",
  Minus: "-",
  Equal: "=",
  Comma: ",",
  Period: ".",
  Slash: "/",
  Semicolon: ";",
  Quote: "'",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  PageUp: "Page Up",
  PageDown: "Page Down",
};

// The shortcut's keys one by one, as the system shows them: ["⇧", "⌘", "L"] on a Mac, ["Ctrl", "Shift", "L"] elsewhere.
export function shortcutKeys(acc: string, mac: boolean): string[] {
  const k = parse(acc, mac);
  if (!k) return [];
  const key = SHOWN[k.key] ?? (k.key.length === 1 ? k.key.toUpperCase() : k.key);
  if (mac) {
    const sym: [Mod, string][] = [
      ["Ctrl", "⌃"],
      ["Alt", "⌥"],
      ["Shift", "⇧"],
      ["CmdOrCtrl", "⌘"],
    ];
    return [...sym.filter(([m]) => k.mods.has(m)).map(([, s]) => s), key];
  }
  const word: [Mod, string][] = [
    ["CmdOrCtrl", "Ctrl"],
    ["Super", "Win"],
    ["Alt", "Alt"],
    ["Shift", "Shift"],
  ];
  return [...word.filter(([m]) => k.mods.has(m)).map(([, s]) => s), key];
}

// The shortcut as one string, for the menu bar's menu and tips.
export function shortcutLabel(acc: string, mac: boolean): string {
  return shortcutKeys(acc, mac).join(mac ? "" : "+");
}

// Keys the system, every app or Leeway itself already uses, and what for.
const SYSTEM_MAC: [string, string][] = [
  ["CmdOrCtrl+Space", "Spotlight"],
  ["Ctrl+Space", "Input sources"],
  ["Ctrl+CmdOrCtrl+Space", "The emoji picker"],
  ["CmdOrCtrl+Tab", "The app switcher"],
  ["CmdOrCtrl+Shift+3", "Screenshot"],
  ["CmdOrCtrl+Shift+4", "Screenshot"],
  ["CmdOrCtrl+Shift+5", "Screenshot"],
  ["CmdOrCtrl+Alt+Escape", "Force Quit"],
  ["Ctrl+CmdOrCtrl+Q", "Lock Screen"],
  ["CmdOrCtrl+Shift+Q", "Log Out"],
  ["CmdOrCtrl+Alt+D", "The Dock"],
  ["Ctrl+Up", "Mission Control"],
  ["Ctrl+Down", "App Exposé"],
];
const SYSTEM_OTHER: [string, string][] = [
  ["Alt+Tab", "The app switcher"],
  ["Alt+F4", "Closing windows"],
  ["CmdOrCtrl+Alt+Delete", "The system"],
  ["CmdOrCtrl+Shift+Escape", "Task Manager"],
  ["Super+L", "Lock screen"],
  ["Super+D", "The desktop"],
  ["Super+E", "The file manager"],
  ["Super+R", "Run"],
  ["Super+Tab", "Task view"],
  ["Super+Space", "Input sources"],
  ["Super+Shift+S", "Screenshot"],
];
// Every app's own: a shortcut taken from anywhere would stop them working in other apps.
const APPS: [string, string][] = [
  ["C", "Copy"],
  ["V", "Paste"],
  ["X", "Cut"],
  ["Z", "Undo"],
  ["A", "Select All"],
  ["S", "Save"],
  ["Q", "Quit"],
  ["W", "Close"],
  ["H", "Hide"],
  ["M", "Minimise"],
  ["N", "New"],
  ["T", "New Tab"],
  ["F", "Find"],
  ["P", "Print"],
  ["O", "Open"],
  ["Shift+Z", "Redo"],
].map(([k, what]) => [`CmdOrCtrl+${k}`, what]);
// Leeway's own window keys (App.tsx, lib/shortcuts.ts).
const LEEWAY: string[] = [
  "CmdOrCtrl+K",
  "CmdOrCtrl+Comma",
  "CmdOrCtrl+B",
  "CmdOrCtrl+Alt+B",
  "CmdOrCtrl+Shift+E",
  "CmdOrCtrl+Shift+B",
  "Ctrl+Backquote",
];

// Why `acc` can't be the shortcut, or null when nothing here holds it. The desktop app also refuses keys another app
// has registered (see talk_shortcut).
export function shortcutClash(acc: string, mac: boolean): string | null {
  const k = parse(acc, mac);
  if (!k) return "That shortcut can't be used";
  if (!k.mods.has("CmdOrCtrl") && !k.mods.has("Ctrl") && !k.mods.has("Alt") && !k.mods.has("Super"))
    return mac ? "Use it with ⌘, ⌃ or ⌥" : "Use it with Ctrl, Alt or Win";
  const sys = (mac ? SYSTEM_MAC : SYSTEM_OTHER).find(([s]) => same(s, acc, mac));
  if (sys) return `${sys[1]} already uses this shortcut`;
  const app = APPS.find(([s]) => same(s, acc, mac));
  if (app) return `Apps already use this shortcut for ${app[1]}`;
  if (LEEWAY.some((s) => same(s, acc, mac))) return "Leeway already uses this shortcut";
  return null;
}
