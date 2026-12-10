import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef } from "react";
import { onAppearance } from "@/lib/appearance";
import { SYSTEM, terminalLook } from "./look";

const PROMPT = { mac: "leeway % ", windows: "PS C:\\leeway> ", linux: "~/leeway$ " }[SYSTEM];
const DIM = "\x1b[2m";
const OFF = "\x1b[0m";
const fg = (n: number) => `\x1b[${n}m`;

// A few lines a shell might print, in the terminal's own colors, then its sixteen colors as blocks.
const SAMPLE = [
  `${PROMPT}ls`,
  `${fg(1)}${fg(34)}crates${OFF}  ${fg(1)}${fg(34)}docs${OFF}  Cargo.toml  README.md  ${fg(1)}${fg(32)}run.sh${OFF}`,
  `${PROMPT}git status --short`,
  ` ${fg(31)}M${OFF} src/main.rs`,
  `${fg(32)}A${OFF}  src/term.rs`,
  `${PROMPT}cargo test`,
  `test result: ${fg(32)}ok${OFF}. 42 passed; ${fg(31)}0 failed${OFF}; ${fg(33)}1 ignored${OFF} ${DIM}(0.42s)${OFF}`,
  [0, 1, 2, 3, 4, 5, 6, 7].map((n) => `\x1b[4${n}m   `).join("") + OFF + " " + [0, 1, 2, 3, 4, 5, 6, 7].map((n) => `\x1b[10${n}m   `).join("") + OFF,
  PROMPT,
].join("\r\n");

// Settings > Appearance > Terminal's preview: a real terminal, not typed into, drawn as the terminal tabs are.
export function TerminalPreview() {
  const box = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const term = new Terminal({ ...terminalLook(), cursorBlink: false, disableStdin: true, rows: 12, cols: 80, scrollback: 0 });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(el);
    term.write(SAMPLE);
    const refit = () => {
      if (!el.offsetWidth) return;
      const d = fit.proposeDimensions();
      if (d?.cols) term.resize(d.cols, 12);
    };
    const off = onAppearance(() => {
      const n = terminalLook();
      term.options.theme = n.theme;
      term.options.fontFamily = n.fontFamily;
      term.options.fontSize = n.fontSize;
      term.options.minimumContrastRatio = n.minimumContrastRatio;
      term.options.cursorStyle = n.cursorStyle;
      refit();
    });
    const ro = new ResizeObserver(refit);
    ro.observe(el);
    refit();
    return () => {
      off();
      ro.disconnect();
      term.dispose();
    };
  }, []);

  return (
    <div aria-label="Terminal preview" className="overflow-hidden rounded-md border border-border bg-bg px-3.5 py-3">
      <div ref={box} aria-hidden className="pointer-events-none min-h-[200px]" />
    </div>
  );
}
