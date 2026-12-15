// Markdown in the message box (chat/Composer). The box stays plain text: what is typed is what is sent. Two things
// help while typing it:
//
// - `mdLines` splits the text into pieces with a look each (a marker, bold, a heading, inline code...), which the box
//   draws under its see-through textarea. Every piece keeps the textarea's font, size and letter widths, so the caret
//   stays on the text: bold is drawn thicker without getting wider, and italic is told apart by colour, not slant.
// - `onEnter`, `onTab` and `wrap` work out the edit a key makes: Enter carries a list or a quote on to the next line
//   (and ends it on an empty item) and adds lines inside a ``` block, Tab and Shift+Tab move list items in and out,
//   and Ctrl/Cmd+B, I and K make the selection bold, italic or a link. Each returns null when the key should do what
//   it does anyway (Enter sends).

export type MdCls = "mk" | "b" | "i" | "c" | "s" | "a" | "h" | "q" | "f";
// One piece of a line and its looks ("" for none).
export type MdTok = [text: string, cls: string];

export const FENCE = /^ {0,3}(`{3,}|~{3,})/;
const HEADING = /^( {0,3}#{1,6})(\s+)(.*)$/;
const RULE = /^ {0,3}([-*_])(?:\s*\1){2,}\s*$/;
const QUOTE = /^( {0,3}>\s?)(.*)$/;
const ITEM = /^(\s*)([-*+]|\d{1,9}[.)])(\s+)(\[[ xX]\]\s+)?(.*)$/;

const INLINE = new RegExp(
  [
    String.raw`(\x60+)([^\x60]|[\s\S]*?[^\x60])\1(?!\x60)`, //   1, 2: code
    String.raw`(\*\*|__)(?=\S)(.+?)\3`, //                      3, 4: bold
    String.raw`(~~)(?=\S)(.+?)~~`, //                           5, 6: struck out
    String.raw`\[([^\]\n]+)\]\(([^)\s]+)\)`, //                 7, 8: link
    String.raw`([*_])(?=[^\s*_])([^*_\n]+?)\9`, //              9, 10: italic
  ].join("|"),
  "g",
);

const add = (cls: string, more: string) => (cls ? (more ? `${cls} ${more}` : cls) : more);

function inline(text: string, base: string): MdTok[] {
  const out: MdTok[] = [];
  const re = new RegExp(INLINE.source, "g");
  let last = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text))) {
    // `_` and `*` inside a word (snake_case, 2*3) are not emphasis.
    const prev = text[m.index - 1] || "";
    const after = text[re.lastIndex] || "";
    if (((m[3] === "__" || m[9] === "_") && (/\w/.test(prev) || /\w/.test(after))) || (m[9] === "*" && /[\w*]/.test(prev))) {
      re.lastIndex = m.index + 1;
      continue;
    }
    if (m.index > last) out.push([text.slice(last, m.index), base]);
    if (m[1]) {
      out.push([m[1], add(base, "c mk")], [m[2], add(base, "c")], [m[1], add(base, "c mk")]);
    } else if (m[3]) {
      out.push([m[3], add(base, "mk")], ...inline(m[4], add(base, "b")), [m[3], add(base, "mk")]);
    } else if (m[5]) {
      out.push([m[5], add(base, "mk")], ...inline(m[6], add(base, "s")), [m[5], add(base, "mk")]);
    } else if (m[7] !== undefined) {
      out.push(["[", add(base, "mk")], ...inline(m[7], add(base, "a")), ["](", add(base, "mk")], [m[8], add(base, "mk")], [")", add(base, "mk")]);
    } else if (m[9]) {
      out.push([m[9], add(base, "mk")], ...inline(m[10], add(base, "i")), [m[9], add(base, "mk")]);
    }
    last = re.lastIndex;
  }
  if (last < text.length) out.push([text.slice(last), base]);
  return out;
}

/** The text's lines, each as its pieces. Joined back they give the text exactly. */
export function mdLines(text: string): MdTok[][] {
  const lines = text.split("\n");
  const out: MdTok[][] = [];
  let fence: string | null = null; // the open ``` block's fence, while in one
  for (const line of lines) {
    let m: RegExpExecArray | null;
    if (fence) {
      const f = FENCE.exec(line);
      if (f && f[1][0] === fence[0] && f[1].length >= fence.length && !line.slice(f[0].length).trim()) {
        fence = null;
        out.push([[line, "mk"]]);
      } else out.push(line ? [[line, "f"]] : []);
    } else if ((m = FENCE.exec(line))) {
      fence = m[1];
      out.push([[line, "mk"]]);
    } else if ((m = HEADING.exec(line))) {
      out.push([[m[1], "h mk"], [m[2], "h"], ...inline(m[3], "h")]);
    } else if (RULE.test(line)) {
      out.push([[line, "mk"]]);
    } else if ((m = QUOTE.exec(line))) {
      out.push([[m[1], "mk"], ...inline(m[2], "q")]);
    } else if ((m = ITEM.exec(line))) {
      const head: MdTok[] = [];
      if (m[1]) head.push([m[1], ""]);
      head.push([m[2], "mk"], [m[3], ""]);
      if (m[4]) head.push([m[4], "mk"]);
      out.push([...head, ...inline(m[5], "")]);
    } else out.push(line ? inline(line, "") : []);
  }
  return out;
}

/** An edit a key makes: put `insert` in place of `from`..`to`, then select `select` (or put the caret after it). */
export interface Edit {
  from: number;
  to: number;
  insert: string;
  select?: [number, number];
}

const lineAt = (text: string, at: number) => {
  const start = text.lastIndexOf("\n", at - 1) + 1;
  let end = text.indexOf("\n", at);
  if (end < 0) end = text.length;
  return { start, end, line: text.slice(start, end) };
};

// Whether `at` (the start of a line) is inside a ``` block opened above it.
function inFence(text: string, at: number): boolean {
  let fence: string | null = null;
  for (const line of text.slice(0, at).split("\n").slice(0, -1)) {
    const f = FENCE.exec(line);
    if (!f) continue;
    if (!fence) fence = f[1];
    else if (f[1][0] === fence[0] && f[1].length >= fence.length && !line.slice(f[0].length).trim()) fence = null;
  }
  return fence !== null;
}

/** What Enter does with the caret at `start` (nothing selected when `end` is the same); null when it sends. */
export function onEnter(text: string, start: number, end: number): Edit | null {
  if (start !== end) return null;
  const { start: ls, end: le, line } = lineAt(text, start);
  const indent = /^\s*/.exec(line)![0];
  const fence = FENCE.exec(line);
  if (inFence(text, ls)) {
    // On the line that closes the block Enter sends, as after any other line.
    if (fence && !line.slice(fence[0].length).trim()) return null;
    return { from: start, to: start, insert: `\n${indent}` };
  }
  if (fence) return start >= ls + fence[0].length ? { from: start, to: start, insert: `\n${indent}` } : null;
  let m = ITEM.exec(line);
  if (m) {
    const head = m[1].length + m[2].length + m[3].length + (m[4]?.length ?? 0);
    if (start < ls + head) return null;
    if (!m[5].trim()) return { from: ls, to: le, insert: "" }; // an empty item ends the list
    const n = /\d+/.exec(m[2]);
    const marker = n ? `${parseInt(n[0], 10) + 1}${m[2].slice(-1)}` : m[2];
    const task = m[4] ? "[ ] " : "";
    return { from: start, to: start, insert: `\n${m[1]}${marker} ${task}` };
  }
  m = QUOTE.exec(line);
  if (m) {
    if (start < ls + m[1].length) return null;
    if (!m[2].trim()) return { from: ls, to: le, insert: "" };
    return { from: start, to: start, insert: `\n${m[1].endsWith(" ") ? m[1] : `${m[1]} `}` };
  }
  return null;
}

/** What Tab (`out`: Shift+Tab) does to the selected lines: moves list items in or out; null when not on list items. */
export function onTab(text: string, start: number, end: number, out: boolean): Edit | null {
  const first = lineAt(text, start);
  const last = lineAt(text, end > start && text[end - 1] === "\n" ? end - 1 : end);
  const lines = text.slice(first.start, last.end).split("\n");
  if (!lines.every((l) => ITEM.test(l))) return null;
  const before = text.slice(0, first.start).split("\n").slice(0, -1);
  const moved = lines.map((l) => {
    const lead = /^\s*/.exec(l)![0].length;
    if (out) {
      // Back to the indent of the nearest item above with less of it.
      let to = 0;
      for (let i = before.length - 1; i >= 0; i--) {
        const m = ITEM.exec(before[i]);
        if (m && m[1].length < lead) {
          to = m[1].length;
          break;
        }
      }
      return l.slice(lead - to);
    }
    // Under the item above: as far in as its text starts.
    const above = ITEM.exec(before[before.length - 1] ?? "");
    const step = above && above[1].length === lead ? above[2].length + 1 : 2;
    return " ".repeat(step) + l;
  });
  const insert = moved.join("\n");
  if (insert === lines.join("\n")) return null;
  if (start === end && lines.length === 1) {
    const caret = Math.max(first.start, start + insert.length - lines[0].length);
    return { from: first.start, to: last.end, insert, select: [caret, caret] };
  }
  return { from: first.start, to: last.end, insert, select: [first.start, first.start + insert.length] };
}

// What Ctrl/Cmd+B (bold), I (italic) or K (link) does to the selection; null to leave the key to the window.
export function wrap(text: string, start: number, end: number, kind: "bold" | "italic" | "link"): Edit | null {
  // A selection's spaces at either end stay outside the markers.
  while (start < end && /\s/.test(text[start])) start++;
  while (end > start && /\s/.test(text[end - 1])) end--;
  const sel = text.slice(start, end);
  if (kind === "link") {
    if (!sel) return null;
    if (/^https?:\/\/\S+$/.test(sel)) return { from: start, to: end, insert: `[](${sel})`, select: [start + 1, start + 1] };
    const insert = `[${sel}](url)`;
    const at = start + sel.length + 3;
    return { from: start, to: end, insert, select: [at, at + 3] };
  }
  const mk = kind === "bold" ? "**" : "*";
  if (!sel) {
    if (kind === "bold") return null;
    return { from: start, to: end, insert: "**", select: [start + 1, start + 1] };
  }
  // Italic's `*` is not the edge of a bold `**` (unless both are there, as in `***`).
  const edge = (s: string, atEnd: boolean) => {
    if (kind === "bold") return atEnd ? s.endsWith("**") : s.startsWith("**");
    const two = atEnd ? s.endsWith("**") : s.startsWith("**");
    const three = atEnd ? s.endsWith("***") : s.startsWith("***");
    return (atEnd ? s.endsWith("*") : s.startsWith("*")) && (!two || three);
  };
  // Already marked: take the markers off, inside the selection or just around it.
  if (sel.length >= 2 * mk.length && edge(sel, false) && edge(sel, true)) {
    const inner = sel.slice(mk.length, -mk.length);
    return { from: start, to: end, insert: inner, select: [start, start + inner.length] };
  }
  const left = text.slice(Math.max(0, start - 3), start);
  const right = text.slice(end, end + 3);
  if (edge(left, true) && edge(right, false)) {
    return { from: start - mk.length, to: end + mk.length, insert: sel, select: [start - mk.length, end - mk.length] };
  }
  return { from: start, to: end, insert: `${mk}${sel}${mk}`, select: [start + mk.length, end + mk.length] };
}
