// The words that changed between a removed line and the added line that replaces it, for "Highlight changed words".
// Lines are cut into words, runs of spaces and single marks, and the longest run they share is kept; what is left on
// each side is what changed. A pair that shares too little is left unmarked, since marking a whole line says nothing.

import type { DiffLine } from "@/store/compare";

export interface Piece {
  text: string;
  changed: boolean;
}

const TOKEN = /\w+|\s+|[^\w\s]/g;
const MAX_TOKENS = 400;

const tokens = (s: string) => s.match(TOKEN) || [];

// Each line's pieces, or null when the pair is too long or shares too little to be worth marking.
export function changedWords(oldText: string, newText: string): [Piece[], Piece[]] | null {
  const a = tokens(oldText);
  const b = tokens(newText);
  if (!a.length || !b.length || a.length > MAX_TOKENS || b.length > MAX_TOKENS) return null;
  // Longest common subsequence, by table.
  const w = b.length + 1;
  const t = new Uint16Array((a.length + 1) * w);
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--)
      t[i * w + j] = a[i] === b[j] ? t[(i + 1) * w + j + 1] + 1 : Math.max(t[(i + 1) * w + j], t[i * w + j + 1]);
  const keepA = new Array<boolean>(a.length).fill(false);
  const keepB = new Array<boolean>(b.length).fill(false);
  let shared = 0;
  for (let i = 0, j = 0; i < a.length && j < b.length; ) {
    if (a[i] === b[j]) {
      keepA[i++] = true;
      keepB[j++] = true;
      shared += a[i - 1].trim() ? a[i - 1].length : 0;
    } else if (t[(i + 1) * w + j] >= t[i * w + j + 1]) i++;
    else j++;
  }
  const visible = (s: string) => s.replace(/\s+/g, "").length || 1;
  if (shared / Math.max(visible(oldText), visible(newText)) < 0.35) return null;
  return [pieces(a, keepA), pieces(b, keepB)];
}

function pieces(toks: string[], keep: boolean[]): Piece[] {
  const out: Piece[] = [];
  toks.forEach((text, i) => {
    // A space between two changed words is part of the change, so the mark doesn't break up.
    const changed = !keep[i] || (/^\s+$/.test(text) && i > 0 && i < toks.length - 1 && !keep[i - 1] && !keep[i + 1]);
    const last = out[out.length - 1];
    if (last && last.changed === changed) last.text += text;
    else out.push({ text, changed });
  });
  return out;
}

// Pairs each removed line with the added line in the same place of the run that replaces it, both ways, so either
// line can find its partner.
export function partners(lines: DiffLine[]): Map<DiffLine, DiffLine> {
  const m = new Map<DiffLine, DiffLine>();
  let i = 0;
  while (i < lines.length) {
    if (lines[i].kind === "context") {
      i++;
      continue;
    }
    const dels: DiffLine[] = [];
    const adds: DiffLine[] = [];
    while (i < lines.length && lines[i].kind === "del") dels.push(lines[i++]);
    while (i < lines.length && lines[i].kind === "add") adds.push(lines[i++]);
    for (let k = 0; k < Math.min(dels.length, adds.length); k++) {
      m.set(dels[k], adds[k]);
      m.set(adds[k], dels[k]);
    }
  }
  return m;
}
