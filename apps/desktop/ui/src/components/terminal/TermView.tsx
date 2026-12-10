import { FitAddon } from "@xterm/addon-fit";
import { Terminal, type ITheme } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef } from "react";
import { invoke, IS_MAC } from "@/lib/transport";
import type { TerminalInfo } from "@/lib/types";
import { attach, decode, resize, sendKeys, type Chunk } from "@/store/terminal";

// ANSI colours that read on the app's light and dark backgrounds. The rest of the theme (background, text, cursor,
// selection) comes from the app's own colours, so the terminal follows Settings > Appearance.
const LIGHT: ITheme = {
  black: "#1f1f1f",
  red: "#b3261e",
  green: "#2e7d32",
  yellow: "#8a6100",
  blue: "#1f5fbf",
  magenta: "#8e3fa6",
  cyan: "#0e7480",
  white: "#5c5c5c",
  brightBlack: "#7a7a7a",
  brightRed: "#d93025",
  brightGreen: "#388e3c",
  brightYellow: "#a87700",
  brightBlue: "#2f6fdf",
  brightMagenta: "#a54cbf",
  brightCyan: "#11929d",
  brightWhite: "#111111",
};

const DARK: ITheme = {
  black: "#2a2a2a",
  red: "#f28b82",
  green: "#81c995",
  yellow: "#fdd663",
  blue: "#8ab4f8",
  magenta: "#d7aefb",
  cyan: "#78d9ec",
  white: "#d0d0d0",
  brightBlack: "#767676",
  brightRed: "#f6aea9",
  brightGreen: "#a8dab5",
  brightYellow: "#fde293",
  brightBlue: "#aecbfa",
  brightMagenta: "#e9d2fd",
  brightCyan: "#a1e4f2",
  brightWhite: "#ffffff",
};

const cssVar = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();

function look() {
  const dark = document.documentElement.dataset.scheme === "dark";
  const theme: ITheme = {
    background: cssVar("--bg") || (dark ? "#0e0e0e" : "#ffffff"),
    foreground: cssVar("--text") || (dark ? "#ececec" : "#111111"),
    cursor: cssVar("--text"),
    cursorAccent: cssVar("--bg"),
    selectionBackground: cssVar("--select"),
    ...(dark ? DARK : LIGHT),
  };
  const size = parseFloat(cssVar("--size-code")) || 13;
  return { theme, fontFamily: cssVar("--font-code") || "monospace", fontSize: size };
}

// One terminal, drawn by xterm.js. It stays mounted while the drawer is hidden or another tab is showing, so its
// screen and scrollback are kept; `visible` refits it to its box and gives it the keyboard.
export function TermView({ t, visible }: { t: TerminalInfo; visible: boolean }) {
  const box = useRef<HTMLDivElement>(null);
  const live = useRef<{ term: Terminal; fit: FitAddon } | null>(null);

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const l = look();
    const term = new Terminal({
      ...l,
      cursorBlink: true,
      scrollback: 5000,
      macOptionIsMeta: true,
      allowTransparency: false,
      cols: t.cols,
      rows: t.rows,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(el);
    live.current = { term, fit };

    const refit = () => {
      if (!el.offsetWidth || !el.offsetHeight) return;
      try {
        fit.fit();
      } catch {
        // not laid out yet
      }
    };

    // Output: queued until the backend's buffer has been written, then only what the buffer didn't hold.
    let have = -1;
    const queue: Chunk[] = [];
    const write = (c: Chunk) => {
      if (c.end <= have) return;
      const start = c.end - c.data.length;
      term.write(start < have ? c.data.subarray(have - start) : c.data);
      have = c.end;
    };
    const detach = attach(t.id, (c) => (have < 0 ? queue.push(c) : write(c)));
    void invoke<{ data: string; end: number }>("terminal_buffer", { id: t.id })
      .then((b) => {
        term.write(decode(b.data));
        have = b.end;
      })
      .catch(() => {
        have = 0;
      })
      .finally(() => queue.splice(0).forEach(write));

    // Ctrl+` belongs to the window (show or hide the drawer); Ctrl+Shift+C copies on Windows and Linux.
    term.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown") return true;
      if ((e.ctrlKey || e.metaKey) && e.code === "Backquote") return false;
      if (!IS_MAC && e.ctrlKey && e.shiftKey && e.code === "KeyC") {
        const sel = term.getSelection();
        if (sel) void navigator.clipboard?.writeText(sel).catch(() => {});
        return false;
      }
      return true;
    });
    const data = term.onData((d) => sendKeys(t.id, d));
    const sized = term.onResize(({ cols, rows }) => resize(t.id, cols, rows));

    // Follow the app's theme and code font as Settings change them.
    const restyle = () => {
      const n = look();
      term.options.theme = n.theme;
      if (term.options.fontFamily !== n.fontFamily) term.options.fontFamily = n.fontFamily;
      if (term.options.fontSize !== n.fontSize) term.options.fontSize = n.fontSize;
      refit();
    };
    const mo = new MutationObserver(restyle);
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-scheme", "data-theme", "style", "class"] });
    const ro = new ResizeObserver(refit);
    ro.observe(el);
    // The bundled code font may load after the terminal measured its cells.
    void document.fonts?.ready.then(() => {
      term.options.fontFamily = look().fontFamily;
      refit();
    });
    refit();

    return () => {
      detach();
      data.dispose();
      sized.dispose();
      mo.disconnect();
      ro.disconnect();
      live.current = null;
      term.dispose();
    };
    // A terminal view is made once per terminal.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [t.id]);

  // A shell that ended says so at the end of its output.
  const exited = t.exited;
  useEffect(() => {
    if (exited === undefined) return;
    live.current?.term.write(`\r\n\x1b[2m[${t.remote ? "connection closed" : "shell ended"}, exit code ${exited}]\x1b[0m\r\n`);
  }, [exited, t.remote]);

  useEffect(() => {
    if (!visible || !live.current) return;
    const { term, fit } = live.current;
    const id = requestAnimationFrame(() => {
      try {
        fit.fit();
      } catch {
        // not laid out yet
      }
      term.focus();
    });
    return () => cancelAnimationFrame(id);
  }, [visible]);

  return <div ref={box} className="absolute inset-0 px-2 pt-1.5" style={{ display: visible ? undefined : "none" }} />;
}
