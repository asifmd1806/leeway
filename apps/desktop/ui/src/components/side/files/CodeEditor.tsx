// The file editor, written for Leeway rather than taken from an editor library: a plain textarea, whose text is
// see-through, over a layer that draws the same text highlighted (lib/syntax.ts), with line numbers beside it. The
// textarea does the typing, selection, copy and paste, undo and the input methods, so they behave as everywhere else
// on the system; the layer under it draws only the lines on screen, so long files stay quick. Colours come from the
// theme and the code palette picked in Settings > Appearance > Code; the font and size from Settings > Appearance.
//
// Keys: Tab and Shift+Tab indent and outdent (the selected lines, when several are selected), Enter keeps the
// line's indent, Ctrl/Cmd+/ comments lines out and in, Ctrl/Cmd+S saves, Esc leaves the editor so Tab moves on.

import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Highlighter, languageOf, type Tok } from "@/lib/syntax";
import { useApp } from "@/store/app";

const PAD = 8; // space above the first line and left of the text
const BUFFER = 30; // lines drawn beyond the screen, above and below

interface Props {
  path: string;
  value: string;
  onChange: (v: string) => void;
  onSave?: () => void;
  readOnly?: boolean;
  label: string;
}

// How wide one character is and how tall a line, in the code font at its size.
function useMetrics() {
  const look = useApp((s) => s.info?.settings.appearance);
  const [m, setM] = useState({ cw: 7.8, lh: 20, size: 13 });
  useLayoutEffect(() => {
    const measure = () => {
      const span = document.createElement("span");
      span.className = "font-code";
      const size = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--size-code")) || 13;
      Object.assign(span.style, { position: "absolute", visibility: "hidden", whiteSpace: "pre", fontSize: `${size}px`, fontVariantLigatures: "none" });
      span.textContent = "M".repeat(200);
      document.body.appendChild(span);
      const cw = span.getBoundingClientRect().width / 200 || size * 0.6;
      span.remove();
      setM({ cw, lh: Math.round(size * 1.6), size });
    };
    measure();
    void document.fonts?.ready.then(measure);
  }, [look]);
  return m;
}

const Line = memo(function Line({ toks, h }: { toks: Tok[]; h: number }) {
  return (
    <div style={{ height: h }}>
      {toks.map(([t, c], i) => (c ? <span key={i} className={c}>{t}</span> : t))}
    </div>
  );
});

// Columns a line takes, with tabs four wide.
function cols(s: string): number {
  let n = 0;
  for (const ch of s) n = ch === "\t" ? n + 4 - (n % 4) : n + 1;
  return n;
}

function detectIndent(text: string, path: string): string {
  let tabs = 0;
  let spaces = 0;
  let unit = 0;
  for (const line of text.split("\n", 2000)) {
    if (line.startsWith("\t")) tabs++;
    else {
      const m = /^( +)\S/.exec(line);
      if (m) {
        spaces++;
        if (!unit || m[1].length < unit) unit = m[1].length;
      }
    }
  }
  if (tabs > spaces) return "\t";
  if (unit >= 2 && unit <= 8) return " ".repeat(unit);
  return /\.(go)$/i.test(path) || /makefile$/i.test(path) ? "\t" : /\.(rs|py|java|kt|c|h|cpp|cs|swift)$/i.test(path) ? "    " : "  ";
}

export function CodeEditor({ path, value, onChange, onSave, readOnly, label }: Props) {
  const { cw, lh, size } = useMetrics();
  const scroller = useRef<HTMLDivElement>(null);
  const area = useRef<HTMLTextAreaElement>(null);
  const [view, setView] = useState({ top: 0, height: 600 });
  const [caretLine, setCaretLine] = useState(0);
  const [focused, setFocused] = useState(false);

  const lang = useMemo(() => languageOf(path), [path]);
  const hl = useMemo(() => new Highlighter(lang), [lang]);
  const lines = useMemo(() => value.split("\n"), [value]);
  hl.setLines(lines);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const indent = useMemo(() => detectIndent(value, path), [path]);
  const widest = useMemo(() => lines.reduce((w, l) => Math.max(w, l.length > 2000 ? l.length : cols(l)), 0), [lines]);

  const gutter = Math.max(3, String(lines.length).length) * cw + 22;
  const height = lines.length * lh + 2 * PAD;
  const width = (widest + 4) * cw + 2 * PAD;

  // Keep the drawn lines in step with the scroll position and the editor's size.
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    let frame = 0;
    const update = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => setView({ top: el.scrollTop, height: el.clientHeight }));
    };
    update();
    el.addEventListener("scroll", update, { passive: true });
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => {
      cancelAnimationFrame(frame);
      el.removeEventListener("scroll", update);
      ro.disconnect();
    };
  }, []);

  // A newly opened file starts at its top.
  useEffect(() => {
    scroller.current?.scrollTo({ top: 0, left: 0 });
    area.current?.setSelectionRange(0, 0);
    setCaretLine(0);
  }, [path]);

  // Scroll the caret into view and note its line, after a key, a click or an edit.
  const follow = useCallback(() => {
    const ta = area.current;
    const el = scroller.current;
    if (!ta || !el) return;
    const before = ta.value.slice(0, ta.selectionEnd);
    const line = before.split("\n").length - 1;
    setCaretLine(line);
    const col = cols(before.slice(before.lastIndexOf("\n") + 1));
    const y = PAD + line * lh;
    if (y < el.scrollTop) el.scrollTop = y - lh;
    else if (y + 2 * lh > el.scrollTop + el.clientHeight) el.scrollTop = y + 2 * lh - el.clientHeight;
    const x = gutter + PAD + col * cw;
    if (x < el.scrollLeft + gutter + cw) el.scrollLeft = Math.max(0, x - gutter - 4 * cw);
    else if (x + 2 * cw > el.scrollLeft + el.clientWidth) el.scrollLeft = x + 6 * cw - el.clientWidth;
  }, [lh, cw, gutter]);

  // Replaces the selection (or the range given) with `text` through the browser's own editing, so undo keeps it.
  const insert = (text: string, from?: number, to?: number, select?: [number, number]) => {
    const ta = area.current;
    if (!ta) return;
    if (from != null) ta.setSelectionRange(from, to ?? from);
    const ok = document.execCommand?.("insertText", false, text);
    if (!ok) {
      ta.setRangeText(text, ta.selectionStart, ta.selectionEnd, "end");
      onChange(ta.value);
    }
    if (select) ta.setSelectionRange(select[0], select[1]);
    requestAnimationFrame(follow);
  };

  // The selected lines: where the first starts and the last ends.
  const selectedLines = (ta: HTMLTextAreaElement) => {
    const v = ta.value;
    const start = v.lastIndexOf("\n", ta.selectionStart - 1) + 1;
    let endAt = ta.selectionEnd;
    if (endAt > ta.selectionStart && v[endAt - 1] === "\n") endAt--;
    let end = v.indexOf("\n", endAt);
    if (end < 0) end = v.length;
    return { start, end, text: v.slice(start, end) };
  };

  const onKey = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    const ta = e.currentTarget;
    const mod = e.ctrlKey || e.metaKey;
    if (mod && !e.altKey && e.key.toLowerCase() === "s") {
      e.preventDefault();
      onSave?.();
      return;
    }
    if (e.key === "Escape") {
      ta.blur();
      return;
    }
    if (readOnly || e.nativeEvent.isComposing) return;
    const v = ta.value;
    if (e.key === "Tab" && !mod && !e.altKey) {
      e.preventDefault();
      const multi = v.slice(ta.selectionStart, ta.selectionEnd).includes("\n");
      if (!multi && !e.shiftKey) {
        insert(indent);
        return;
      }
      const { start, end, text } = selectedLines(ta);
      const out = text
        .split("\n")
        .map((l) => {
          if (!e.shiftKey) return l ? indent + l : l;
          if (l.startsWith("\t")) return l.slice(1);
          const n = Math.min(indent === "\t" ? 4 : indent.length, /^ */.exec(l)![0].length);
          return l.slice(n);
        })
        .join("\n");
      if (out !== text) insert(out, start, end, multi ? [start, start + out.length] : undefined);
      return;
    }
    if (e.key === "Enter" && !mod && !e.altKey && !e.shiftKey) {
      e.preventDefault();
      const at = ta.selectionStart;
      const lineStart = v.lastIndexOf("\n", at - 1) + 1;
      const lead = /^[ \t]*/.exec(v.slice(lineStart, at))![0];
      const prev = v.slice(lineStart, at).trimEnd().slice(-1);
      const next = v.slice(ta.selectionEnd, ta.selectionEnd + 1);
      const opens = "{[(".includes(prev) && prev !== "" ? true : prev === ":" && lang.name === "Python";
      const closes = (prev === "{" && next === "}") || (prev === "[" && next === "]") || (prev === "(" && next === ")");
      if (closes) {
        const mid = at + 1 + lead.length + indent.length;
        insert(`\n${lead}${indent}\n${lead}`, at, ta.selectionEnd, [mid, mid]);
      } else insert(`\n${lead}${opens ? indent : ""}`);
      return;
    }
    if (mod && e.key === "/") {
      const mark = lang.line[0];
      if (!mark) return;
      e.preventDefault();
      const { start, end, text } = selectedLines(ta);
      const ls = text.split("\n");
      const full = ls.filter((l) => l.trim());
      const commented = full.length > 0 && full.every((l) => l.trimStart().startsWith(mark));
      const at = Math.min(...full.map((l) => /^[ \t]*/.exec(l)![0].length), Infinity);
      const out = ls
        .map((l) => {
          if (!l.trim()) return l;
          if (commented) {
            const i = l.indexOf(mark);
            return l.slice(0, i) + l.slice(i + mark.length).replace(/^ /, "");
          }
          return `${l.slice(0, at)}${mark} ${l.slice(at)}`;
        })
        .join("\n");
      insert(out, start, end, [start, start + out.length]);
      return;
    }
    if (e.key.startsWith("Arrow") || e.key === "Home" || e.key === "End" || e.key.startsWith("Page")) requestAnimationFrame(follow);
  };

  const first = Math.max(0, Math.floor((view.top - PAD) / lh) - BUFFER);
  const last = Math.min(lines.length, Math.ceil((view.top + view.height) / lh) + BUFFER);
  const shown: number[] = [];
  for (let i = first; i < last; i++) shown.push(i);
  const font = { fontSize: size, lineHeight: `${lh}px`, tabSize: 4, fontVariantLigatures: "none" } as const;

  return (
    <div
      ref={scroller}
      className="relative h-full min-h-0 overflow-auto bg-[var(--code-bg,var(--bg))] font-code text-[var(--code-fg,var(--text))]"
      style={font}
    >
      <div className="flex" style={{ height, width: gutter + width, minWidth: "100%" }}>
        <div
          aria-hidden
          className="sticky left-0 z-[2] shrink-0 select-none border-r border-[var(--code-border,var(--border))] bg-[var(--code-bg,var(--bg))] text-right text-text-3"
          style={{ width: gutter, height }}
        >
          {shown.map((i) => (
            <div
              key={i}
              className={i === caretLine && focused ? "text-text" : undefined}
              style={{ position: "absolute", top: PAD + i * lh, right: 10, height: lh }}
            >
              {i + 1}
            </div>
          ))}
        </div>
        <div className="relative min-w-0 flex-1" style={{ height }}>
          {focused && (
            <div aria-hidden className="absolute inset-x-0 bg-[var(--code-border,var(--surface))] opacity-60" style={{ top: PAD + caretLine * lh, height: lh }} />
          )}
          <pre aria-hidden className="pointer-events-none absolute m-0 whitespace-pre" style={{ font: "inherit", ...font, top: PAD + first * lh, left: PAD }}>
            {shown.map((i) => (
              <Line key={i} toks={hl.line(i)} h={lh} />
            ))}
          </pre>
          <textarea
            ref={area}
            aria-label={label}
            value={value}
            readOnly={readOnly}
            wrap="off"
            spellCheck={false}
            autoCapitalize="off"
            autoComplete="off"
            autoCorrect="off"
            onChange={(e) => onChange(e.target.value)}
            onKeyDown={onKey}
            onSelect={() => requestAnimationFrame(follow)}
            onFocus={() => {
              setFocused(true);
              requestAnimationFrame(follow);
            }}
            onBlur={() => setFocused(false)}
            className="editor-input absolute inset-0 m-0 block resize-none overflow-hidden whitespace-pre border-0 bg-transparent outline-none"
            style={{ font: "inherit", ...font, padding: PAD, width: "100%", height: "100%" }}
          />
        </div>
      </div>
    </div>
  );
}
