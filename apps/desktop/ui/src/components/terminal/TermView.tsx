import { ClipboardAddon } from "@xterm/addon-clipboard";
import { FitAddon } from "@xterm/addon-fit";
import { ImageAddon } from "@xterm/addon-image";
import { SearchAddon } from "@xterm/addon-search";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef, useState } from "react";
import { copyText } from "@/lib/format";
import { onAppearance } from "@/lib/appearance";
import { panelShortcut } from "@/lib/shortcuts";
import { invoke, IS_MAC, IS_WINDOWS } from "@/lib/transport";
import type { TerminalInfo } from "@/lib/types";
import { openLink } from "@/store/browser";
import { attach, decode, resize, sendKeys, setFolder, type Chunk } from "@/store/terminal";
import { FindBar } from "./FindBar";
import { Charset, charsetFor, folderOf, SYMBOLS_FONT, terminalLook } from "./look";

// One terminal, drawn by xterm.js. It stays mounted while the drawer is hidden or another tab is showing, so its
// screen and scrollback are kept; `visible` refits it to its box and gives it the keyboard.
//
// The terminal on show is drawn on the GPU (WebGL), which draws box lines, blocks and Powerline separators to fill
// their cells; the others keep their screen without a GPU context, as a window gets only a few. Where WebGL can't
// start, or the window takes its context back, the terminal is drawn with the page's own text until it shows again.
/** A link in the terminal, opened as the systems' terminals open one: clicked with Cmd held on a Mac, Ctrl elsewhere. */
function follow(e: MouseEvent, url: string) {
  if (!(IS_MAC ? e.metaKey : e.ctrlKey) || !/^https?:\/\//i.test(url)) return;
  e.preventDefault();
  void openLink(url);
}

export function TermView({ t, visible }: { t: TerminalInfo; visible: boolean }) {
  const box = useRef<HTMLDivElement>(null);
  const live = useRef<{ term: Terminal; fit: FitAddon; gpu: (on: boolean) => void; search: SearchAddon } | null>(null);
  const [finding, setFinding] = useState(false);

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const term = new Terminal({
      ...terminalLook(),
      macOptionIsMeta: true,
      allowTransparency: false,
      cols: t.cols,
      rows: t.rows,
      // For the Unicode version and the find bar's highlights below.
      allowProposedApi: true,
      // Links a program prints as links (OSC 8), opened as a plain address is: with Cmd or Ctrl held.
      linkHandler: { activate: (e, url) => follow(e, url), allowNonHttpProtocols: false },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    // Character widths as Unicode 11 and later give them (emoji two cells wide), as shells and prompt themes count.
    term.loadAddon(new Unicode11Addon());
    term.unicode.activeVersion = "11";
    // Addresses in the output open with Cmd+click on a Mac and Ctrl+click elsewhere, as in the systems' terminals.
    term.loadAddon(new WebLinksAddon((e, url) => follow(e, url)));
    const search = new SearchAddon();
    term.loadAddon(search);
    // A program may copy to the clipboard (OSC 52, as vim, tmux and ssh sessions do), never read it.
    term.loadAddon(
      new ClipboardAddon(undefined, {
        readText: () => "",
        writeText: (selection, text) => (String(selection) === "p" ? undefined : copyText(text)),
      }),
    );
    // The folder the shell is in, when it says (OSC 7, as zsh with oh-my-zsh, fish and macOS's shells do): a new
    // terminal opens there.
    term.parser.registerOscHandler(7, (data) => {
      const folder = folderOf(data);
      if (folder) setFolder(t.id, folder);
      return true;
    });
    term.open(el);
    // Pictures programs print (sixel, and iTerm's inline images), as in iTerm2, WezTerm and Windows Terminal. It
    // draws over the screen, so it comes once the terminal is on the page.
    term.loadAddon(new ImageAddon({ sixelSupport: true, iipSupport: true }));

    let webgl: WebglAddon | null = null;
    const gpu = (on: boolean) => {
      if (!on) {
        webgl?.dispose();
        webgl = null;
        return;
      }
      if (webgl) return;
      try {
        const addon = new WebglAddon();
        addon.onContextLoss(() => {
          if (webgl === addon) webgl = null;
          addon.dispose();
        });
        term.loadAddon(addon);
        webgl = addon;
      } catch {
        webgl = null;
      }
    };
    live.current = { term, fit, gpu, search };

    // The icon font loads when first needed, which a canvas doesn't ask for: load it, then draw again with it.
    let gone = false;
    void document.fonts
      ?.load(`${term.options.fontSize ?? 13}px "${SYMBOLS_FONT}"`, "\ue0a0\uf015")
      .then(() => {
        if (gone) return;
        term.clearTextureAtlas();
        term.refresh(0, term.rows - 1);
      })
      .catch(() => {});

    const refit = () => {
      if (!el.offsetWidth || !el.offsetHeight) return;
      try {
        fit.fit();
      } catch {
        // not laid out yet
      }
    };

    // Output: queued until the backend's buffer has been written, then only what the buffer didn't hold, read in the
    // terminal's character set.
    const charset = new Charset();
    charset.use(charsetFor(t));
    // A host's terminal fills itself again when its connection came back without all it printed meanwhile.
    let have = -1;
    const queue: Chunk[] = [];
    const write = (c: Chunk) => {
      if (c.end <= have) return;
      const start = c.end - c.data.length;
      term.write(charset.read(start < have ? c.data.subarray(have - start) : c.data));
      have = c.end;
    };
    const fill = (again: boolean) => {
      const was = have;
      have = -1;
      void invoke<{ data: string; end: number; screen?: boolean }>("terminal_buffer", { id: t.id })
        .then((b) => {
          if (again) term.reset();
          // Its screen, drawn in UTF-8 whatever the terminal's character set, or what it printed.
          term.write(b.screen ? decode(b.data) : charset.read(decode(b.data)));
          have = b.end;
        })
        .catch(() => {
          have = again ? was : 0;
        })
        .finally(() => queue.splice(0).forEach(write));
    };
    const detach = attach(
      t.id,
      (c) => (have < 0 ? queue.push(c) : write(c)),
      () => fill(true),
    );
    fill(false);

    // The side panel's keys belong to the window (lib/shortcuts.ts: Ctrl+` terminals, Ctrl+Shift+E files,
    // Ctrl+Shift+B browser). Copying is each system's own: Cmd+C on a Mac (the
    // browser's), Ctrl+Shift+C on Windows and Linux, and on Windows also Ctrl+C while text is selected, as in Windows
    // Terminal (without a selection it stops the running program).
    term.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown") return true;
      if (((e.ctrlKey || e.metaKey) && e.code === "Backquote") || panelShortcut(e, IS_MAC)) return false;
      // Find: Cmd+F on a Mac, Ctrl+Shift+F elsewhere (Ctrl+F belongs to the shell).
      if (e.code === "KeyF" && (IS_MAC ? e.metaKey && !e.ctrlKey : e.ctrlKey && e.shiftKey && !e.metaKey)) {
        e.preventDefault();
        setFinding(true);
        return false;
      }
      const copy = !IS_MAC && e.ctrlKey && e.code === "KeyC" && (e.shiftKey || (IS_WINDOWS && term.hasSelection()));
      if (copy) {
        const sel = term.getSelection();
        if (sel) void navigator.clipboard?.writeText(sel).catch(() => {});
        if (!e.shiftKey) term.clearSelection();
        return false;
      }
      return true;
    });
    const data = term.onData((d) => sendKeys(t.id, d));
    const sized = term.onResize(({ cols, rows }) => resize(t.id, cols, rows));

    // Follow Settings > Appearance as it changes (the dialog applies each change as it is made): light or dark,
    // contrast, motion, code size, and the Terminal section's scrollback and character set.
    const restyle = () => {
      const n = terminalLook();
      term.options.theme = n.theme;
      for (const k of [
        "fontFamily",
        "fontSize",
        "minimumContrastRatio",
        "cursorStyle",
        "cursorBlink",
        "scrollback",
      ] as const) {
        if (term.options[k] !== n[k]) (term.options as Record<string, unknown>)[k] = n[k];
      }
      charset.use(charsetFor(t));
      refit();
    };
    const off = onAppearance(restyle);
    const ro = new ResizeObserver(refit);
    ro.observe(el);
    refit();

    return () => {
      gone = true;
      gpu(false);
      detach();
      data.dispose();
      sized.dispose();
      off();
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
    live.current?.term.write(
      `\r\n\x1b[2m[${t.remote ? "connection closed" : "shell ended"}, exit code ${exited}]\x1b[0m\r\n`,
    );
  }, [exited, t.remote]);

  useEffect(() => {
    if (!live.current) return;
    const { term, fit, gpu } = live.current;
    gpu(visible);
    if (!visible) return;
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

  const closeFind = () => {
    setFinding(false);
    live.current?.term.focus();
  };
  return (
    <div className="absolute inset-0" style={{ display: visible ? undefined : "none" }}>
      <div ref={box} className="absolute inset-0 px-2 pt-1.5" />
      {finding && live.current && <FindBar search={live.current.search} onClose={closeFind} />}
    </div>
  );
}
