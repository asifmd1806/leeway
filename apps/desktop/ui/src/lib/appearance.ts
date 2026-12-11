// Theme, fonts and sizes (Settings > Appearance) and the chat width (Settings > Session), applied through attributes and
// CSS variables on the root. A copy is kept in localStorage so the window opens in the right look before the settings
// arrive.

import { useSyncExternalStore } from "react";
import type { Appearance, Detail, Motion, SessionPrefs } from "./types";

const UI_SANS = 'system-ui, -apple-system, "Segoe UI", Roboto, Ubuntu, Cantarell, "Noto Sans", sans-serif';
const UI_SERIF = 'Charter, "Iowan Old Style", "Palatino Linotype", Georgia, "Times New Roman", serif';
const UI_MONO = 'ui-monospace, "SF Mono", Menlo, Consolas, "Cascadia Mono", "Liberation Mono", monospace';

export const FONTS = {
  chat: [
    { id: "inter", label: "Inter", stack: `"Leeway Inter", ${UI_SANS}` },
    { id: "plex-sans", label: "IBM Plex Sans", stack: `"Leeway Plex Sans", ${UI_SANS}` },
    { id: "source-serif", label: "Source Serif", stack: `"Leeway Source Serif", ${UI_SERIF}` },
    { id: "system", label: "System sans-serif", stack: UI_SANS },
    { id: "system-serif", label: "System serif", stack: UI_SERIF },
  ],
  code: [
    { id: "jetbrains-mono", label: "JetBrains Mono", stack: `"Leeway JetBrains Mono", ${UI_MONO}` },
    { id: "plex-mono", label: "IBM Plex Mono", stack: `"Leeway Plex Mono", ${UI_MONO}` },
    { id: "system", label: "System monospace", stack: UI_MONO },
  ],
  // The terminal's own two choices first; their stacks are worked out in components/terminal/look.ts.
  terminal: [
    { id: "system", label: "Terminal default", stack: "" },
    { id: "code", label: "Same as code", stack: "" },
    { id: "jetbrains-mono", label: "JetBrains Mono", stack: `"Leeway JetBrains Mono", ${UI_MONO}` },
    { id: "plex-mono", label: "IBM Plex Mono", stack: `"Leeway Plex Mono", ${UI_MONO}` },
  ],
} as const;

// The window's color themes, for light and for dark (palettes in index.css, data-palette="light-paper" and so on).
export const LIGHT_THEMES = [
  { id: "leeway", label: "Leeway Light" },
  { id: "paper", label: "Paper" },
  { id: "mist", label: "Mist" },
  { id: "solarized", label: "Solarized Light" },
];
export const DARK_THEMES = [
  { id: "leeway", label: "Leeway Dark" },
  { id: "graphite", label: "Graphite" },
  { id: "midnight", label: "Midnight" },
  { id: "nord", label: "Nord" },
  { id: "solarized", label: "Solarized Dark" },
];

export const paletteOf = (scheme: "light" | "dark", a: Pick<Appearance, "light_theme" | "dark_theme">) => {
  const list = scheme === "dark" ? DARK_THEMES : LIGHT_THEMES;
  const id = scheme === "dark" ? a.dark_theme : a.light_theme;
  return `${scheme}-${list.some((t) => t.id === id) ? id : "leeway"}`;
};

export const SIZES = { chat: [13, 14, 15, 16, 17, 18, 20, 22], code: [11, 12, 13, 14, 15, 16, 18, 20], terminal: [10, 11, 12, 13, 14, 15, 16, 18, 20] };

export const DEFAULT_LOOK: Appearance = {
  theme: "system",
  light_theme: "leeway",
  dark_theme: "leeway",
  chat_font: "inter",
  chat_size: 15,
  code_font: "jetbrains-mono",
  code_size: 13,
  code_light: "mono",
  code_dark: "mono",
  line_spacing: "normal",
  reduce_motion: "system",
  high_contrast: false,
  terminal_scrollback: 10000,
  terminal_charset: "utf-8",
  terminal_font: "system",
  terminal_size: 13,
};

// Settings > Appearance > Terminal: how many lines a terminal keeps to scroll back through, and the character set it
// reads what programs print in and sends typing in (WHATWG names, which both the window and the backend understand).
export const SCROLLBACK_LINES = [1000, 5000, 10000, 50000, 100000];

export const CHARSETS = [
  { id: "utf-8", label: "Unicode (UTF-8)" },
  { id: "windows-1252", label: "Western (ISO-8859-1, Windows-1252)" },
  { id: "iso-8859-15", label: "Western (ISO-8859-15)" },
  { id: "iso-8859-2", label: "Central European (ISO-8859-2)" },
  { id: "windows-1250", label: "Central European (Windows-1250)" },
  { id: "iso-8859-5", label: "Cyrillic (ISO-8859-5)" },
  { id: "windows-1251", label: "Cyrillic (Windows-1251)" },
  { id: "koi8-r", label: "Cyrillic (KOI8-R)" },
  { id: "iso-8859-7", label: "Greek (ISO-8859-7)" },
  { id: "windows-1254", label: "Turkish (ISO-8859-9, Windows-1254)" },
  { id: "shift_jis", label: "Japanese (Shift JIS)" },
  { id: "euc-jp", label: "Japanese (EUC-JP)" },
  { id: "euc-kr", label: "Korean (EUC-KR)" },
  { id: "gb18030", label: "Chinese, Simplified (GB18030)" },
  { id: "big5", label: "Chinese, Traditional (Big5)" },
];

// How code blocks are colored, chosen separately for the light and the dark theme (the palettes are in index.css).
export const CODE_THEMES = [
  { id: "mono", label: "Monochrome" },
  { id: "quiet", label: "Quiet color" },
  { id: "vivid", label: "Vivid" },
  { id: "contrast", label: "High contrast" },
];

const LEADING: Record<string, string> = { compact: "1.5", normal: "1.7", relaxed: "1.9" };

export const DETAILS: Detail[] = ["normal", "thinking", "verbose"];
export const RANK: Record<Detail, number> = { normal: 0, thinking: 1, verbose: 2 };

export const DEFAULT_SESSION: SessionPrefs = {
  transcript: "normal",
  width: "medium",
  suggestions: false,
  titles: true,
  archive_after_days: 0,
};
const WIDTHS: Record<string, number> = { narrow: 40, medium: 48, wide: 64 };
export const OTHER = "__other__";

// A font id, or the family name of an installed font (cleaned by the backend too).
export function cleanFontName(v: unknown): string {
  return String(v || "")
    .replace(/[^\p{L}\p{N} ._-]/gu, "")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, 64);
}

export function isKnownFont(kind: "chat" | "code" | "terminal", value: string) {
  return FONTS[kind].some((f) => f.id === value);
}

export function fontStack(kind: "chat" | "code", value: string): string {
  const known = FONTS[kind].find((f) => f.id === value);
  if (known) return known.stack;
  const name = cleanFontName(value);
  const fallback = kind === "code" ? UI_MONO : UI_SANS;
  return name ? `"${name}", ${fallback}` : fallback;
}

const darkQuery = typeof window !== "undefined" && window.matchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : null;
const motionQuery = typeof window !== "undefined" && window.matchMedia ? window.matchMedia("(prefers-reduced-motion: reduce)") : null;
let current: Appearance = DEFAULT_LOOK;

// Reduce motion was a tick box before it had System, On and Off: ticked reads as On, unticked as System.
export function motionOf(v: unknown): Motion {
  if (v === true) return "on";
  return v === "on" || v === "off" ? v : "system";
}

export const lookOf = (look?: Partial<Appearance> | null): Appearance => {
  const a = { ...DEFAULT_LOOK, ...(look || {}) };
  return { ...a, reduce_motion: motionOf(a.reduce_motion) };
};

// Whether the window holds its animations back: Reduce motion On, or System while the computer asks for less motion.
export function motionReduced(look: Pick<Appearance, "reduce_motion"> = current): boolean {
  const m = motionOf(look.reduce_motion);
  return m === "on" || (m === "system" && !!motionQuery?.matches);
}

// The same, for components: it changes with the setting and with the computer's own choice.
export function useMotionReduced(): boolean {
  return useSyncExternalStore(onAppearance, () => motionReduced(current));
}
export const sessionOf = (p?: Partial<SessionPrefs> | null): SessionPrefs => ({ ...DEFAULT_SESSION, ...(p || {}) });

export function resolvedScheme(theme: string): "light" | "dark" {
  return theme === "light" || theme === "dark" ? theme : darkQuery?.matches ? "dark" : "light";
}

export function applyAppearance(look?: Partial<Appearance> | null) {
  const a = lookOf(look);
  current = a;
  const root = document.documentElement;
  if (a.theme === "light" || a.theme === "dark") root.dataset.theme = a.theme;
  else delete root.dataset.theme;
  // The theme in use (System resolved), so the code palette for that theme applies.
  const scheme = resolvedScheme(a.theme);
  root.dataset.scheme = scheme;
  root.dataset.palette = paletteOf(scheme, a);
  root.dataset.code = scheme === "dark" ? a.code_dark : a.code_light;
  root.style.setProperty("--leading", LEADING[a.line_spacing] || LEADING.normal);
  root.classList.toggle("reduce-motion", motionReduced(a));
  root.classList.toggle("high-contrast", !!a.high_contrast);
  root.style.setProperty("--font-chat", fontStack("chat", a.chat_font));
  root.style.setProperty("--font-code", fontStack("code", a.code_font));
  root.style.setProperty("--size-chat", `${a.chat_size}px`);
  root.style.setProperty("--size-code", `${a.code_size}px`);
  try {
    localStorage.setItem("leeway-appearance", JSON.stringify(a));
  } catch {
    // storage can be off; the settings still carry the look
  }
  for (const fn of listeners) fn(a);
}

const listeners = new Set<(a: Appearance) => void>();
export function onAppearance(fn: (a: Appearance) => void) {
  listeners.add(fn);
  return () => void listeners.delete(fn);
}
export const currentLook = () => current;

darkQuery?.addEventListener?.("change", () => applyAppearance(current));
motionQuery?.addEventListener?.("change", () => applyAppearance(current));

// How wide the chat runs.
export function applyWidth(prefs?: Partial<SessionPrefs> | null) {
  const p = sessionOf(prefs);
  document.documentElement.style.setProperty("--measure", String(WIDTHS[p.width] || WIDTHS.medium));
  try {
    localStorage.setItem("leeway-session", JSON.stringify({ transcript: p.transcript, width: p.width }));
  } catch {
    // as above
  }
}

export function storedLook(): Partial<Appearance> | null {
  try {
    return JSON.parse(localStorage.getItem("leeway-appearance") || "null");
  } catch {
    return null;
  }
}

export function storedSession(): Partial<SessionPrefs> | null {
  try {
    return JSON.parse(localStorage.getItem("leeway-session") || "null");
  } catch {
    return null;
  }
}
