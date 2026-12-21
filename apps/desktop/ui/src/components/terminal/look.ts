// How a terminal looks: like the terminal app of the computer the window runs on (its font unless Settings >
// Appearance > Terminal picks another, its sixteen colors and its cursor), drawn on the window's own background and text colors, so it follows Settings > Appearance (light or dark,
// increased contrast, reduced motion) and changes with them as they change.

import type { ITheme, ITerminalOptions } from "@xterm/xterm";
import { cleanFontName, currentLook, FONTS, motionReduced } from "@/lib/appearance";
import { IS_MAC, IS_WINDOWS } from "@/lib/transport";

type Palette = Pick<
  ITheme,
  | "black"
  | "red"
  | "green"
  | "yellow"
  | "blue"
  | "magenta"
  | "cyan"
  | "white"
  | "brightBlack"
  | "brightRed"
  | "brightGreen"
  | "brightYellow"
  | "brightBlue"
  | "brightMagenta"
  | "brightCyan"
  | "brightWhite"
>;

// macOS Terminal's Basic profile.
const MAC: Palette = {
  black: "#000000",
  red: "#990000",
  green: "#00a600",
  yellow: "#999900",
  blue: "#0000b2",
  magenta: "#b200b2",
  cyan: "#00a6b2",
  white: "#bfbfbf",
  brightBlack: "#666666",
  brightRed: "#e50000",
  brightGreen: "#00d900",
  brightYellow: "#e5e500",
  brightBlue: "#0000ff",
  brightMagenta: "#e500e5",
  brightCyan: "#00e5e5",
  brightWhite: "#e5e5e5",
};

// Windows Terminal's Campbell scheme.
const WINDOWS: Palette = {
  black: "#0c0c0c",
  red: "#c50f1f",
  green: "#13a10e",
  yellow: "#c19c00",
  blue: "#0037da",
  magenta: "#881798",
  cyan: "#3a96dd",
  white: "#cccccc",
  brightBlack: "#767676",
  brightRed: "#e74856",
  brightGreen: "#16c60c",
  brightYellow: "#f9f1a5",
  brightBlue: "#3b78ff",
  brightMagenta: "#b4009e",
  brightCyan: "#61d6d6",
  brightWhite: "#f2f2f2",
};

// GNOME Terminal's own palette (also the one most Linux desktops' terminals start with).
const LINUX: Palette = {
  black: "#171421",
  red: "#c01c28",
  green: "#26a269",
  yellow: "#a2734c",
  blue: "#12488b",
  magenta: "#a347ba",
  cyan: "#2aa1b3",
  white: "#d0cfcc",
  brightBlack: "#5e5c64",
  brightRed: "#f66151",
  brightGreen: "#33d17a",
  brightYellow: "#e9ad0c",
  brightBlue: "#2a7bde",
  brightMagenta: "#c061cb",
  brightCyan: "#33c7de",
  brightWhite: "#ffffff",
};

// Each system's terminal font: SF Mono in a Mac's Terminal, Cascadia Mono in Windows Terminal, and on Linux the
// monospace font the desktop is set to.
const MAC_FONT = 'ui-monospace, "SF Mono", Menlo, Monaco, monospace';
const WINDOWS_FONT = '"Cascadia Mono", Consolas, "Courier New", monospace';
const LINUX_FONT = "monospace";

const SYSTEM = IS_MAC ? "mac" : IS_WINDOWS ? "windows" : "linux";
const PALETTE = { mac: MAC, windows: WINDOWS, linux: LINUX }[SYSTEM];
const TERMINAL_FONT = { mac: MAC_FONT, windows: WINDOWS_FONT, linux: LINUX_FONT }[SYSTEM];
/** The system terminal's font by name, for Settings. */
export const TERMINAL_FONT_NAME = { mac: "SF Mono", windows: "Cascadia Mono", linux: "monospace" }[SYSTEM];

/** The font the terminal draws icon glyphs with (Nerd Font icons, Powerline symbols) when its own font lacks them. */
export const SYMBOLS_FONT = "Leeway Symbols";

/**
 * `stack` with the icon font before its closing generic family, so a font named in the stack that has its own icons
 * (a Nerd Font such as MesloLGS NF) draws them, and any other gets them from the icon font.
 */
export function withSymbols(stack: string): string {
  const fonts = stack
    .split(",")
    .map((f) => f.trim())
    .filter(Boolean);
  const last = fonts.length && /^(monospace|ui-monospace)$/.test(fonts[fonts.length - 1]) ? fonts.pop() : "monospace";
  return [...fonts, `"${SYMBOLS_FONT}"`, last].join(", ");
}

// Settings > Appearance > Terminal > Font: the system terminal's font, the code font, one of the window's monospace
// fonts or an installed font by name.
export function terminalFont(choice: string): string {
  return withSymbols(chosenFont(choice));
}

function chosenFont(choice: string): string {
  if (!choice || choice === "system") return TERMINAL_FONT;
  if (choice === "code") return cssVar("--font-code") || TERMINAL_FONT;
  const known = FONTS.terminal.find((f) => f.id === choice);
  if (known?.stack) return known.stack;
  const name = cleanFontName(choice);
  return name ? `"${name}", ${TERMINAL_FONT}` : TERMINAL_FONT;
}

const cssVar = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();

/** `color` (#rrggbb) with some transparency, for selections and the scrollbar. */
function alpha(color: string, a: number) {
  const m = /^#([0-9a-f]{6})$/i.exec(color);
  if (!m) return color;
  const n = parseInt(m[1], 16);
  return `rgba(${n >> 16}, ${(n >> 8) & 255}, ${n & 255}, ${a})`;
}

/** What xterm.js takes, from the window's look right now. */
export function terminalLook(): ITerminalOptions & { theme: ITheme } {
  const dark = document.documentElement.dataset.scheme === "dark";
  const look = currentLook();
  const bg = cssVar("--bg") || (dark ? "#0e0e0e" : "#ffffff");
  const fg = cssVar("--text") || (dark ? "#ececec" : "#111111");
  const strong = cssVar("--border-strong") || (dark ? "#3a3a3a" : "#cccccc");
  const muted = cssVar("--text-3") || (dark ? "#8a8a8a" : "#6b6b6b");
  const theme: ITheme = {
    ...PALETTE,
    background: bg,
    foreground: fg,
    cursor: fg,
    cursorAccent: bg,
    selectionBackground: alpha(dark ? "#ffffff" : "#000000", dark ? 0.22 : 0.16),
    selectionInactiveBackground: alpha(dark ? "#ffffff" : "#000000", dark ? 0.12 : 0.08),
    scrollbarSliderBackground: alpha(strong, 0.9),
    scrollbarSliderHoverBackground: alpha(muted, 0.6),
    scrollbarSliderActiveBackground: alpha(muted, 0.8),
  };
  const reduce = motionReduced(look);
  return {
    theme,
    fontFamily: terminalFont(look.terminal_font),
    fontSize: look.terminal_size || 13,
    // The colors the shell and its programs pick (a prompt theme's, ls's) are drawn as picked, as in the system's
    // terminal. Only with Increase contrast are they made darker or lighter where they'd be hard to read.
    minimumContrastRatio: look.high_contrast ? 4.5 : 1,
    // Windows Terminal draws a blinking bar; macOS Terminal and Linux terminals a block, which blinks on Linux.
    cursorStyle: IS_WINDOWS ? "bar" : "block",
    cursorBlink: !reduce && !IS_MAC,
    cursorInactiveStyle: "outline",
    scrollback: look.terminal_scrollback || 10000,
    // Box lines, blocks and Powerline separators drawn to fill their cells, and an icon wider than its cell drawn to
    // fit it, as terminals that draw their own grid do (Ghostty, kitty, WezTerm, iTerm2).
    customGlyphs: true,
    rescaleOverlappingGlyphs: true,
  };
}

/**
 * The character set a terminal uses: the one from Settings > Appearance > Terminal, except for shells on this
 * computer under Windows, whose console always speaks UTF-8.
 */
export function charsetFor(t: { remote: boolean }) {
  return IS_WINDOWS && !t.remote ? "utf-8" : currentLook().terminal_charset || "utf-8";
}

/** Turns what a terminal prints into text, in the character set from Settings > Appearance > Terminal. */
export class Charset {
  private name = "";
  private decoder: TextDecoder | null = null;

  /** The set in use: UTF-8 bytes go straight to xterm.js (it reads UTF-8 itself); others are decoded here. */
  get current() {
    return this.name;
  }

  /** Switch to `name`; returns whether it changed. */
  use(name: string) {
    const n = (name || "utf-8").toLowerCase();
    if (n === this.name) return false;
    this.name = n;
    try {
      this.decoder = n === "utf-8" ? null : new TextDecoder(n);
    } catch {
      this.decoder = null;
    }
    return true;
  }

  /** `bytes` as xterm.js should get them. */
  read(bytes: Uint8Array): Uint8Array | string {
    return this.decoder ? this.decoder.decode(bytes, { stream: true }) : bytes;
  }
}

/**
 * The folder in a shell's OSC 7 report (`file://host/path`, the path percent-encoded), or null when it isn't one. The
 * path is on the computer the shell runs on, whatever host it names.
 */
export function folderOf(report: string): string | null {
  const m = /^file:\/\/[^/]*(\/.*)$/i.exec(report.trim());
  if (!m) return null;
  try {
    const path = decodeURIComponent(m[1]);
    return path.includes("\0") ? null : path;
  } catch {
    return null;
  }
}
