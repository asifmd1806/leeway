// The file editor, written for Leeway rather than taken from an editor library: a plain textarea, whose text is
// see-through, over a layer that draws the same text highlighted (lib/syntax.ts), with line numbers beside it. The
// textarea does the typing, selection, copy and paste, undo and the input methods, so they behave as everywhere else
// on the system; the layer under it draws only the lines on screen, so long files stay quick. Colours come from the
// theme and the code palette picked in Settings > Appearance > Code; the font and size from Settings > Appearance.
//
// Keys: Tab and Shift+Tab indent and outdent (the selected lines, when several are selected), Enter keeps the
// line's indent, Ctrl/Cmd+/ comments lines out and in, Ctrl/Cmd+S saves, Esc leaves the editor so Tab moves on.
// An editor given `complete` shows what it offers under the caret as the person types (a LaTeX paper's `\cite{`
// keys): Up and Down pick, Enter or Tab puts it in, Esc closes the list.

import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Highlighter, languageOf, type Tok } from "@/lib/syntax";
import { useUi } from "@/store/ui";

const PAD = 8; // space above the first line and left of the text
const BUFFER = 30; // lines drawn beyond the screen, above and below

interface Props {
  path: string;
  value: string;
  onChange: (v: string) => void;
  onSave?: () => void;
  readOnly?: boolean;
  label: string;
  // What to offer at the caret: the text it replaces starts at `from`.
  complete?: (text: string, caret: number) => Completion | null;
  // Put the caret at the start of this line (1-based) when `n` changes.
  jump?: { line: number; n: number };
}

export interface Completion {
  from: number;
  title?: string;
  items: { value: string; label: string; detail?: string }[];
}

// How wide one character is and how tall a line, in the code font at its size.
function useMetrics() {
  const look = useUi((s) => s.look);
  const [m, setM] = useState({ cw: 7.8, lh: 20, size: 13 });
  useLayoutEffect(() => {
    const measure = () => {
      const span = document.createElement("span");
      span.className = "font-code";
      const size = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--size-code")) || 13;
      Object.assign(span.style, {
        position: "absolute",
        visibility: "hidden",
        whiteSpace: "pre",
        fontSize: `${size}px`,
        fontVariantLigatures: "none",
      });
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
      {toks.map(([t, c], i) =>
        c ? (
          <span key={i} className={c}>
            {t}
          </span>
        ) : (
          t
        ),
      )}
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
  return /\.(go)$/i.test(path) || /makefile$/i.test(path)
    ? "\t"
    : /\.(rs|py|java|kt|c|h|cpp|cs|swift)$/i.test(path)
      ? "    "
      : "  ";
}

export function CodeEditor({ path, value, onChange, onSave, readOnly, label, complete, jump }: Props) {
  const { cw, lh, size } = useMetrics();
  const scroller = useRef<HTMLDivElement>(null);
  const area = useRef<HTMLTextAreaElement>(null);
  const [view, setView] = useState({ top: 0, height: 600 });
  const [caretLine, setCaretLine] = useState(0);
  const [focused, setFocused] = useState(false);
  const [offer, setOffer] = useState<(Completion & { at: number; pick: number }) | null>(null);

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

  // Go to a line when asked (a build's error).
  useEffect(() => {
    const ta = area.current;
    if (!jump || !ta) return;
    const ls = ta.value.split("\n");
    const line = Math.min(Math.max(1, jump.line), ls.length) - 1;
    const at = ls.slice(0, line).reduce((n, l) => n + l.length + 1, 0);
    ta.focus();
    ta.setSelectionRange(at, at);
    requestAnimationFrame(() => {
      follow();
      const el = scroller.current;
      if (el) el.scrollTop = Math.max(0, PAD + line * lh - el.clientHeight / 3);
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [jump?.n]);

  // What `complete` offers at the caret now, or nothing.
  const offerAt = (ta: HTMLTextAreaElement) => {
    if (!complete || readOnly || ta.selectionStart !== ta.selectionEnd) return setOffer(null);
    const c = complete(ta.value, ta.selectionStart);
    setOffer(c?.items.length ? { ...c, at: ta.selectionStart, pick: 0 } : null);
  };

  const take = (value: string) => {
    const ta = area.current;
    if (!ta || !offer) return;
    setOffer(null);
    insert(value, offer.from, ta.selectionStart);
  };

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
    if (offer && !e.nativeEvent.isComposing) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const n = offer.items.length;
        setOffer({ ...offer, pick: (offer.pick + (e.key === "ArrowDown" ? 1 : n - 1)) % n });
        return;
      }
      if ((e.key === "Enter" || e.key === "Tab") && !mod && !e.shiftKey) {
        e.preventDefault();
        take(offer.items[offer.pick].value);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        setOffer(null);
        return;
      }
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
    if (e.key.startsWith("Arrow") || e.key === "Home" || e.key === "End" || e.key.startsWith("Page"))
      requestAnimationFrame(follow);
  };

  const first = Math.max(0, Math.floor((view.top - PAD) / lh) - BUFFER);
  const last = Math.min(lines.length, Math.ceil((view.top + view.height) / lh) + BUFFER);
  const shown: number[] = [];
  for (let i = first; i < last; i++) shown.push(i);
  const font = { fontSize: size, lineHeight: `${lh}px`, tabSize: 4, fontVariantLigatures: "none" } as const;

  // Where the list goes: under the caret's line, or over it when there's no room below, and always inside the part of
  // the editor that shows (an editor scrolled sideways keeps it in view, and a narrow one makes it narrower).
  const offerBox = (o: Completion) => {
    const box = scroller.current;
    const shownWidth = box ? box.clientWidth - gutter : 420;
    const scrolled = box?.scrollLeft || 0;
    const w = Math.max(200, Math.min(420, shownWidth - 8));
    const caret = PAD + cols(value.slice(value.lastIndexOf("\n", o.from - 1) + 1, o.from)) * cw - 8;
    const left = Math.max(scrolled + 4, Math.min(caret, scrolled + shownWidth - w - 4));
    const line = value.slice(0, o.from).split("\n").length; // 1-based
    const tall = o.items.length * 44 + (o.title ? 28 : 0) + 12;
    const below = PAD + line * lh + 2;
    const above = PAD + (line - 1) * lh - tall - 2;
    const top = below + tall > view.top + view.height && above >= view.top ? above : below;
    return { top, left, width: w };
  };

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
            <div
              aria-hidden
              className="absolute inset-x-0 bg-[var(--code-border,var(--surface))] opacity-60"
              style={{ top: PAD + caretLine * lh, height: lh }}
            />
          )}
          <pre
            aria-hidden
            className="pointer-events-none absolute m-0 whitespace-pre"
            style={{ font: "inherit", ...font, top: PAD + first * lh, left: PAD }}
          >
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
            onChange={(e) => {
              onChange(e.target.value);
              offerAt(e.target);
            }}
            onKeyDown={onKey}
            onSelect={(e) => {
              requestAnimationFrame(follow);
              if (offer && e.currentTarget.selectionStart !== offer.at) offerAt(e.currentTarget);
            }}
            onFocus={() => {
              setFocused(true);
              requestAnimationFrame(follow);
            }}
            onBlur={() => {
              setFocused(false);
              setOffer(null);
            }}
            className="editor-input absolute inset-0 m-0 block resize-none overflow-hidden whitespace-pre border-0 bg-transparent outline-none"
            style={{ font: "inherit", ...font, padding: PAD, width: "100%", height: "100%" }}
          />
          {offer && <Offer offer={offer} {...offerBox(offer)} onTake={take} />}
        </div>
      </div>
    </div>
  );
}

// What `complete` offers, under the caret. Pressing an item puts it in (the textarea keeps the focus).
function Offer({
  offer,
  top,
  left,
  width,
  onTake,
}: {
  offer: Completion & { pick: number };
  top: number;
  left: number;
  width: number;
  onTake: (v: string) => void;
}) {
  return (
    <div
      role="listbox"
      aria-label={offer.title || "Suggestions"}
      className="absolute z-[3] overflow-hidden rounded-md border border-border-strong bg-bg p-[5px] font-ui text-[12.5px] shadow-pop"
      style={{ top, left, width }}
      onMouseDown={(e) => e.preventDefault()}
    >
      {offer.title && (
        <div className="px-2.5 pt-2 pb-1 text-[10.5px] font-semibold tracking-wide text-text-3 uppercase">
          {offer.title}
        </div>
      )}
      {offer.items.map((it, i) => (
        <div
          key={it.value}
          role="option"
          aria-selected={i === offer.pick}
          className={`cursor-pointer rounded-sm px-2.5 py-1.5 ${i === offer.pick ? "bg-surface-2" : ""}`}
          onClick={() => onTake(it.value)}
        >
          <div className="truncate font-code text-text">{it.label}</div>
          {it.detail && <div className="truncate text-[11.5px] text-text-3">{it.detail}</div>}
        </div>
      ))}
    </div>
  );
}
