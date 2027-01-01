// Theme, fonts and sizes (Settings > Appearance) and the chat width (Settings > Session), applied through attributes and
// CSS variables on the root. The window keeps these choices itself (store/ui.ts).

import { useSyncExternalStore } from "react";
import type { Appearance, Detail, GlassSchemePrefs, Motion, ViewPrefs } from "./types";
import { cleanGlassColor, cleanGlassImage } from "./glassWallpaper";
import { IS_MAC, WEB } from "./transport";

const UI_SANS = 'system-ui, -apple-system, "Segoe UI", Roboto, Ubuntu, Cantarell, "Noto Sans", sans-serif';
const UI_SERIF = 'Charter, "Iowan Old Style", "Palatino Linotype", Georgia, "Times New Roman", serif';
const UI_MONO = 'ui-monospace, "SF Mono", Menlo, Consolas, "Cascadia Mono", "Liberation Mono", monospace';

const UI_FONTS = [
  { id: "geist", label: "Geist", stack: `"Leeway Geist", ${UI_SANS}` },
  { id: "manrope", label: "Manrope", stack: `"Leeway Manrope", ${UI_SANS}` },
  { id: "plus-jakarta-sans", label: "Plus Jakarta Sans", stack: `"Leeway Plus Jakarta Sans", ${UI_SANS}` },
  { id: "dm-sans", label: "DM Sans", stack: `"Leeway DM Sans", ${UI_SANS}` },
  { id: "figtree", label: "Figtree", stack: `"Leeway Figtree", ${UI_SANS}` },
  { id: "onest", label: "Onest", stack: `"Leeway Onest", ${UI_SANS}` },
  { id: "sora", label: "Sora", stack: `"Leeway Sora", ${UI_SANS}` },
  { id: "outfit", label: "Outfit", stack: `"Leeway Outfit", ${UI_SANS}` },
  { id: "space-grotesk", label: "Space Grotesk", stack: `"Leeway Space Grotesk", ${UI_SANS}` },
  { id: "urbanist", label: "Urbanist", stack: `"Leeway Urbanist", ${UI_SANS}` },
  { id: "rubik", label: "Rubik", stack: `"Leeway Rubik", ${UI_SANS}` },
  { id: "nunito-sans", label: "Nunito Sans", stack: `"Leeway Nunito Sans", ${UI_SANS}` },
  { id: "work-sans", label: "Work Sans", stack: `"Leeway Work Sans", ${UI_SANS}` },
  { id: "source-sans-3", label: "Source Sans 3", stack: `"Leeway Source Sans 3", ${UI_SANS}` },
  { id: "public-sans", label: "Public Sans", stack: `"Leeway Public Sans", ${UI_SANS}` },
  { id: "inter", label: "Inter", stack: `"Leeway Inter", ${UI_SANS}` },
  { id: "plex-sans", label: "IBM Plex Sans", stack: `"Leeway Plex Sans", ${UI_SANS}` },
  { id: "system", label: "System sans-serif", stack: UI_SANS },
] as const;

export const FONTS = {
  ui: UI_FONTS,
  chat: [
    ...UI_FONTS,
    { id: "source-serif", label: "Source Serif", stack: `"Leeway Source Serif", ${UI_SERIF}` },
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

// The accent: the color of main buttons, switches, ticks, links, focus rings and selected text (index.css,
// data-accent). Mono keeps them black and white.
export const ACCENTS = [
  { id: "mono", label: "Mono" },
  { id: "blue", label: "Blue" },
  { id: "violet", label: "Violet" },
  { id: "green", label: "Green" },
  { id: "orange", label: "Orange" },
  { id: "rose", label: "Rose" },
];

export const paletteOf = (scheme: "light" | "dark", a: Pick<Appearance, "light_theme" | "dark_theme">) => {
  const list = scheme === "dark" ? DARK_THEMES : LIGHT_THEMES;
  const id = scheme === "dark" ? a.dark_theme : a.light_theme;
  return `${scheme}-${list.some((t) => t.id === id) ? id : "leeway"}`;
};

export const SIZES = {
  chat: [13, 14, 15, 16, 17, 18, 20, 22],
  code: [11, 12, 13, 14, 15, 16, 18, 20],
  terminal: [10, 11, 12, 13, 14, 15, 16, 18, 20],
};

export const CLASSIC_BACKGROUNDS = [
  { id: "theme", label: "Follow theme" },
  { id: "warm", label: "Warm" },
  { id: "slate", label: "Slate" },
  { id: "plum", label: "Plum" },
];
export const GLASS_BACKGROUNDS = [
  { id: "sunset", label: "Mauve sunset" },
  { id: "ocean", label: "Blue hour" },
  { id: "forest", label: "Forest mist" },
  { id: "midnight", label: "Midnight ink" },
  { id: "violet", label: "Violet haze" },
  { id: "charcoal", label: "Graphite" },
  { id: "dusk", label: "Desert dusk" },
  { id: "aurora", label: "Aurora" },
  { id: "glacier", label: "Glacier" },
  { id: "rosewood", label: "Rosewood" },
  { id: "jade", label: "Jade tide" },
  { id: "lavender", label: "Lavender sky" },
];

export const DEFAULT_GLASS_SCHEME = (scheme: "light" | "dark"): GlassSchemePrefs => ({
  mode: "gradient",
  gradient: "sunset",
  color: scheme === "light" ? "#d5d8e5" : "#202b3d",
  image: null,
  transparency: 20,
});

export const DEFAULT_LOOK: Appearance = {
  theme: "dark",
  style: "glass",
  classic_background: "theme",
  glass_background: "sunset",
  glass_transparency: 20,
  glass_light: DEFAULT_GLASS_SCHEME("light"),
  glass_dark: DEFAULT_GLASS_SCHEME("dark"),
  reduce_transparency: false,
  light_theme: "leeway",
  dark_theme: "leeway",
  accent: "mono",
  ui_font: "geist",
  chat_font: "geist",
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

// Focused shows only the person's messages and the last reply of each turn; it is the default in a bot's chats.
export const DETAILS: Detail[] = ["focused", "normal", "thinking", "verbose"];
export const RANK: Record<Detail, number> = { focused: -1, normal: 0, thinking: 1, verbose: 2 };

export const DEFAULT_VIEW: ViewPrefs = { transcript: "normal", width: "medium" };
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

export function isKnownFont(kind: "ui" | "chat" | "code" | "terminal", value: string) {
  return FONTS[kind].some((f) => f.id === value);
}

export function fontStack(kind: "ui" | "chat" | "code", value: string): string {
  const known = FONTS[kind].find((f) => f.id === value);
  if (known) return known.stack;
  const name = cleanFontName(value);
  const fallback = kind === "code" ? UI_MONO : UI_SANS;
  return name ? `"${name}", ${fallback}` : fallback;
}

const darkQuery =
  typeof window !== "undefined" && window.matchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : null;
const motionQuery =
  typeof window !== "undefined" && window.matchMedia ? window.matchMedia("(prefers-reduced-motion: reduce)") : null;
const transparencyQuery =
  typeof window !== "undefined" && window.matchMedia
    ? window.matchMedia("(prefers-reduced-transparency: reduce)")
    : null;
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
// How the chat shows a session, with anything unknown put back to the default.
export const viewOf = (p?: Partial<ViewPrefs> | null): ViewPrefs => ({
  transcript: DETAILS.includes(p?.transcript as Detail) ? (p!.transcript as Detail) : DEFAULT_VIEW.transcript,
  width: p?.width && Object.hasOwn(WIDTHS, p.width) ? p.width : DEFAULT_VIEW.width,
});

const oneOf = (v: unknown, ids: readonly { id: string }[], fallback: string) =>
  ids.some((t) => t.id === v) ? String(v) : fallback;
const within = (v: unknown, lo: number, hi: number, fallback: number) => {
  const n = Math.round(Number(v));
  return Number.isFinite(n) && n > 0 ? Math.min(hi, Math.max(lo, n)) : fallback;
};
const font = (v: unknown, fallback: string) => cleanFontName(v) || fallback;

/** Glass transparency, bounded to keep text readable in both palettes. */
export function glassTransparency(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value)
    ? Math.round(Math.min(100, Math.max(0, value)))
    : DEFAULT_LOOK.glass_transparency;
}

export function glassFrostVariables(value: unknown) {
  const amount = glassTransparency(value) / 100;
  return {
    "--glass-wallpaper-alpha": (1 - amount).toFixed(3),
    "--frost-alpha-light": (0.96 - amount * 0.22).toFixed(3),
    "--frost-alpha-dark": (0.97 - amount * 0.32).toFixed(3),
  };
}

/** Migrate old shared gradient/transparency into each unsaved scheme, never override an existing scheme. */
export function glassSchemeOf(
  look: Partial<Appearance> | null | undefined,
  scheme: "light" | "dark",
): GlassSchemePrefs {
  const d = DEFAULT_GLASS_SCHEME(scheme);
  const p = scheme === "light" ? look?.glass_light : look?.glass_dark;
  const image = cleanGlassImage(p?.image);
  return {
    mode: p?.mode === "solid" || (p?.mode === "image" && image) ? p.mode : "gradient",
    gradient: oneOf(p?.gradient ?? look?.glass_background, GLASS_BACKGROUNDS, d.gradient),
    color: cleanGlassColor(p?.color, d.color),
    image,
    transparency: glassTransparency(p?.transparency ?? look?.glass_transparency),
  };
}

/** Only validated color and JPEG data reach the wallpaper CSS variables. */
export function glassStyleVariables(look: Partial<Appearance> | null | undefined, scheme: "light" | "dark") {
  const p = glassSchemeOf(look, scheme);
  return {
    ...glassFrostVariables(p.transparency),
    "--glass-custom-color": p.color,
    "--glass-custom-image": p.mode === "image" && p.image ? `url("${p.image}")` : "none",
  };
}

// A look as it may be kept: known values only, sizes in range, font names that can't break out of a CSS font list.
export function cleanLook(look?: Partial<Appearance> | null): Appearance {
  const a = lookOf(look);
  const d = DEFAULT_LOOK;
  return {
    theme: a.theme === "light" || a.theme === "dark" || a.theme === "system" ? a.theme : d.theme,
    style: a.style === "glass" || a.style === "classic" ? a.style : d.style,
    classic_background: oneOf(a.classic_background, CLASSIC_BACKGROUNDS, d.classic_background),
    glass_background: oneOf(a.glass_background, GLASS_BACKGROUNDS, d.glass_background),
    glass_transparency: glassTransparency(a.glass_transparency),
    glass_light: glassSchemeOf(look, "light"),
    glass_dark: glassSchemeOf(look, "dark"),
    reduce_transparency: !!a.reduce_transparency,
    light_theme: oneOf(a.light_theme, LIGHT_THEMES, d.light_theme),
    dark_theme: oneOf(a.dark_theme, DARK_THEMES, d.dark_theme),
    accent: oneOf(a.accent, ACCENTS, d.accent),
    ui_font: font(a.ui_font, d.ui_font),
    chat_font: font(a.chat_font, d.chat_font),
    chat_size: within(a.chat_size, 12, 22, d.chat_size),
    code_font: font(a.code_font, d.code_font),
    code_size: within(a.code_size, 11, 20, d.code_size),
    code_light: oneOf(a.code_light, CODE_THEMES, d.code_light),
    code_dark: oneOf(a.code_dark, CODE_THEMES, d.code_dark),
    line_spacing: a.line_spacing === "compact" || a.line_spacing === "relaxed" ? a.line_spacing : "normal",
    reduce_motion: a.reduce_motion,
    high_contrast: !!a.high_contrast,
    terminal_scrollback: within(a.terminal_scrollback, 100, 100000, d.terminal_scrollback),
    terminal_charset: oneOf(
      String(a.terminal_charset || "")
        .trim()
        .toLowerCase(),
      CHARSETS,
      d.terminal_charset,
    ),
    terminal_font: font(a.terminal_font, d.terminal_font),
    terminal_size: within(a.terminal_size, 9, 24, d.terminal_size),
  };
}

export function resolvedScheme(theme: string): "light" | "dark" {
  return theme === "light" || theme === "dark" ? theme : darkQuery?.matches ? "dark" : "light";
}

// Only supported gradients and validated custom backgrounds are applied. A requested glass mode falls back to Classic when
// contrast or transparency preferences demand it, without overwriting the stored selection.
export function appearanceStyle(
  look?: Partial<Appearance> | null,
  osReduced = !!transparencyQuery?.matches,
  scheme?: "light" | "dark",
) {
  const a = cleanLook(look);
  const glass = a.style === "glass" && !a.reduce_transparency && !a.high_contrast && !osReduced;
  const p = glassSchemeOf(a, scheme ?? resolvedScheme(a.theme));
  const background = p.mode === "solid" ? "custom-solid" : p.mode === "image" ? "custom-image" : p.gradient;
  return {
    "data-appearance": glass ? "glass" : "classic",
    "data-background": glass ? background : a.style === "classic" ? a.classic_background : "theme",
  };
}

// Only the macOS main window is configured for native alpha compositing. Browsers
// and other desktop builds retain the existing in-app wallpaper treatment.
export const DESKTOP_GLASS_SUPPORTED = !WEB && IS_MAC;

export function desktopGlassActive(style: ReturnType<typeof appearanceStyle>, supported = DESKTOP_GLASS_SUPPORTED) {
  return supported && style["data-appearance"] === "glass";
}

// Whether glass is actually active, including OS accessibility preferences, not just the saved choice.
export function useGlassAppearance() {
  return useSyncExternalStore(onAppearance, () => appearanceStyle(current)["data-appearance"] === "glass");
}

export function applyAppearance(look?: Partial<Appearance> | null) {
  const a = cleanLook(look);
  current = a;
  const root = document.documentElement;
  if (a.theme === "light" || a.theme === "dark") root.dataset.theme = a.theme;
  else delete root.dataset.theme;
  // The theme in use (System resolved), so the code palette for that theme applies.
  const scheme = resolvedScheme(a.theme);
  root.dataset.scheme = scheme;
  const style = appearanceStyle(a);
  root.dataset.appearance = style["data-appearance"];
  root.dataset.background = style["data-background"];
  if (desktopGlassActive(style)) root.dataset.desktopGlass = "true";
  else delete root.dataset.desktopGlass;
  for (const [key, value] of Object.entries(glassStyleVariables(a, scheme))) root.style.setProperty(key, value);
  root.dataset.palette = paletteOf(scheme, a);
  root.dataset.accent = oneOf(a.accent, ACCENTS, "mono");
  root.dataset.code = scheme === "dark" ? a.code_dark : a.code_light;
  root.style.setProperty("--leading", LEADING[a.line_spacing] || LEADING.normal);
  root.classList.toggle("reduce-motion", motionReduced(a));
  root.classList.toggle("high-contrast", !!a.high_contrast);
  root.style.setProperty("--font-ui", fontStack("ui", a.ui_font));
  root.style.setProperty("--font-chat", fontStack("chat", a.chat_font));
  root.style.setProperty("--font-code", fontStack("code", a.code_font));
  root.style.setProperty("--size-chat", `${a.chat_size}px`);
  root.style.setProperty("--size-code", `${a.code_size}px`);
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
transparencyQuery?.addEventListener?.("change", () => applyAppearance(current));

// How wide the chat runs.
export function applyWidth(prefs?: Partial<ViewPrefs> | null) {
  document.documentElement.style.setProperty("--measure", String(WIDTHS[viewOf(prefs).width]));
}

// The copies of the look and the view that versions before the window kept its own choices left in its storage.
export function oldCopies(): { look: Partial<Appearance> | null; view: Partial<ViewPrefs> | null } {
  const read = (k: string) => {
    try {
      const v = JSON.parse(localStorage.getItem(k) || "null");
      return v && typeof v === "object" ? v : null;
    } catch {
      return null;
    }
  };
  return { look: read("leeway-appearance"), view: read("leeway-session") };
}
