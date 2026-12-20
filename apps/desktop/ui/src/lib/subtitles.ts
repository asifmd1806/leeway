// Subtitle files (.srt and .vtt) read as a list of timed lines, for the Files view's preview.

export interface Cue {
  start: number; // microseconds
  end: number;
  text: string;
}

export const isSubtitles = (name: string) => /\.(srt|vtt)$/i.test(name);

// "00:01:02,500", "01:02.500" or "1:02:03.25" in microseconds; NaN when it isn't a time.
function time(s: string): number {
  const m = /^(?:(\d+):)?(\d{1,2}):(\d{1,2})(?:[.,](\d{1,3}))?$/.exec(s.trim());
  if (!m) return NaN;
  const [, h, mm, ss, frac] = m;
  const ms = frac ? Number(frac.padEnd(3, "0")) : 0;
  return ((Number(h || 0) * 3600 + Number(mm) * 60 + Number(ss)) * 1000 + ms) * 1000;
}

// Every block with a "start --> end" line becomes a cue; numbers, the WEBVTT header, NOTE and STYLE blocks and tags
// such as <i> are left out.
export function parseSubtitles(text: string): Cue[] {
  const cues: Cue[] = [];
  for (const block of text
    .replace(/^﻿/, "")
    .replace(/\r\n?/g, "\n")
    .split(/\n\s*\n/)) {
    const lines = block.split("\n");
    const at = lines.findIndex((l) => l.includes("-->"));
    if (at < 0) continue;
    const [a, b] = lines[at].split("-->");
    const start = time(a);
    const end = time(b.trim().split(/\s+/)[0] || "");
    if (Number.isNaN(start) || Number.isNaN(end)) continue;
    const words = lines
      .slice(at + 1)
      .map((l) => l.replace(/<[^>]*>/g, "").trim())
      .filter(Boolean)
      .join("\n");
    cues.push({ start, end, text: words });
  }
  return cues;
}
