// Small text helpers shared by the screens.

import type { Folder } from "./types";

/** A size on disk as a person reads it: "48 MB". */
export function bytes(n: number): string {
  if (n < 1024) return `${n} bytes`;
  if (n < 1024 * 1024) return `${Math.round(n / 1024)} KB`;
  if (n < 1024 * 1024 * 1024) return `${Math.round(n / (1024 * 1024))} MB`;
  return `${(n / (1024 * 1024 * 1024)).toFixed(1)} GB`;
}

export function ago(ts: number): string {
  const s = Date.now() / 1000 - ts;
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  return shortDate(ts);
}

// How long ago, in words: "30 seconds ago", "1 minute ago", "10 minutes ago", "an hour ago", "a day ago", "2 days ago",
// then "a month ago" and "a year ago" counts. Under five seconds it's "just now".
export function agoWords(ts: number): string {
  const s = Math.max(0, Math.floor(Date.now() / 1000 - ts));
  const say = (n: number, one: string, unit: string) => (n === 1 ? `${one} ago` : `${n} ${unit}s ago`);
  if (s < 5) return "just now";
  if (s < 60) return `${s} seconds ago`;
  if (s < 3600) return say(Math.floor(s / 60), "1 minute", "minute");
  if (s < 86400) return say(Math.floor(s / 3600), "an hour", "hour");
  if (s < 30 * 86400) return say(Math.floor(s / 86400), "a day", "day");
  if (s < 365 * 86400) return say(Math.floor(s / (30 * 86400)), "a month", "month");
  return say(Math.floor(s / (365 * 86400)), "a year", "year");
}

// A day as its month's short name and the day, "Dec 10" (or "10 Dec", by the reader's locale), with the year only
// when it isn't this one: never all numbers, which read differently from one country to the next. On this window's
// clock, or in the time zone given.
export function shortDate(ts: number, timeZone?: string): string {
  const d = new Date(ts * 1000);
  const yearOf = (t: Date) => t.toLocaleDateString("en-US", { year: "numeric", timeZone });
  const year = yearOf(d) === yearOf(new Date()) ? undefined : "numeric";
  return d.toLocaleDateString(undefined, { month: "short", day: "numeric", year, timeZone });
}

// A moment as a date and time, on this window's clock, or in the time zone given (a schedule's runs use the
// computer's zone, which for the web app is the server's, not the browser's).
export function when(seconds: number, timeZone?: string): string {
  return fmt(seconds, { dateStyle: "medium", timeStyle: "short" }, timeZone);
}

function fmt(seconds: number, opts: Intl.DateTimeFormatOptions, timeZone?: string): string {
  try {
    return new Date(seconds * 1000).toLocaleString(undefined, timeZone ? { ...opts, timeZone } : opts);
  } catch {
    return new Date(seconds * 1000).toLocaleString(undefined, opts);
  }
}

// A scheduled run's time, the one way the window shows them all: "Thu, 10 Dec, 9:00 AM" (in the reader's locale).
export function runTime(seconds: number, timeZone?: string): string {
  return fmt(
    seconds,
    { weekday: "short", day: "numeric", month: "short", hour: "numeric", minute: "2-digit" },
    timeZone,
  );
}

// A time of day, "HH:MM", in the reader's locale: "9:00 AM" or "09:00".
export function clock(hhmm: string): string {
  const [h, m] = hhmm.split(":").map(Number);
  if (!Number.isFinite(h) || !Number.isFinite(m)) return hhmm;
  return new Date(2000, 0, 1, h, m).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
}

export const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;
export const cap = (w: string) => (w ? w[0].toUpperCase() + w.slice(1) : w);

export function tokens(n: number | null | undefined): string {
  if (n == null) return "–";
  if (n < 1000) return String(n);
  if (n < 10000) return `${(n / 1000).toFixed(1)}k`;
  if (n < 1e6) return `${Math.round(n / 1000)}k`;
  return `${(n / 1e6).toFixed(2)}M`;
}

// A share of the window: whole percents from 10% up, one decimal below that, and "<0.1%" for a sliver.
export function pct(n: number, of: number | null | undefined): string {
  if (!of) return "";
  const p = (100 * n) / of;
  if (!n) return "0%";
  if (p < 0.1) return "<0.1%";
  return p < 10 ? `${p.toFixed(1)}%` : `${Math.round(p)}%`;
}

export function ms(v: number): string {
  if (v >= 1000) return `${(v / 1000).toFixed(v >= 10000 ? 0 : 1)} s`;
  if (v >= 10) return `${Math.round(v)} ms`;
  return `${v.toFixed(1)} ms`;
}

// The folder a file is in: "/a/b/c.md" → "/a/b", "C:\a\c.md" → "C:\a", "C:\c.md" → "C:\".
export function parentDir(path: string): string {
  const s = String(path);
  const i = Math.max(s.lastIndexOf("/"), s.lastIndexOf("\\"));
  if (i < 0) return s;
  if (i === 0) return s.slice(0, 1);
  const dir = s.slice(0, i);
  return /^[A-Za-z]:$/.test(dir) ? `${dir}\\` : dir;
}

export const baseName = (p: string) => String(p).split(/[\\/]/).filter(Boolean).pop() || p;

export const folderLabel = (f: Folder | null | undefined) =>
  !f ? "" : f.kind === "ssh" ? `${f.host}:${f.path}` : f.path;

// The key of a reply's text, the same as leeway_core::hooks::reply_key: FNV-1a over its UTF-16 code units.
export function replyKey(text: string): string {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, "0");
}

// Markdown as plain text: the words and the code, without the marks around them.
export function markdownToText(md: string): string {
  const out: string[] = [];
  let fence: string | null = null;
  for (const line of md.replace(/\r\n?/g, "\n").split("\n")) {
    const f = line.match(/^\s*(```|~~~)/);
    if (f) {
      fence = fence ? null : f[1];
      continue;
    }
    if (fence) {
      out.push(line);
      continue;
    }
    if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(line)) continue; // a rule
    if (/^\s*\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)*\|?\s*$/.test(line)) continue; // a table's header line
    let t = line
      .replace(/^(\s*)#{1,6}\s+/, "$1")
      .replace(/^(\s*)>\s?/, "$1")
      .replace(/^(\s*)[-*+]\s+\[( |x|X)\]\s+/, "$1- ")
      .replace(/^(\s*)[*+]\s+/, "$1- ")
      .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
      .replace(/\[([^\]]+)\]\(([^)\s]+)[^)]*\)/g, (_, label: string, href: string) =>
        label === href ? href : `${label} (${href})`,
      )
      .replace(/`([^`]+)`/g, "$1")
      .replace(/(\*\*|__)(?=\S)([\s\S]*?\S)\1/g, "$2")
      .replace(/(^|[^\w*])\*(?=\S)([^*\n]*?\S)\*(?!\w)/g, "$1$2")
      .replace(/(^|[^\w])_(?=\S)([^_\n]*?\S)_(?![\w])/g, "$1$2")
      .replace(/~~(?=\S)([\s\S]*?\S)~~/g, "$1");
    if (/^\s*\|.*\|\s*$/.test(t))
      t = t
        .trim()
        .slice(1, -1)
        .split("|")
        .map((c) => c.trim())
        .join("\t");
    out.push(t);
  }
  return out
    .join("\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

export async function copyText(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    const t = document.createElement("textarea");
    t.value = text;
    t.style.position = "fixed";
    t.style.opacity = "0";
    document.body.appendChild(t);
    t.select();
    document.execCommand("copy");
    t.remove();
  }
}

// Anything but `command` and `description` is shown as JSON in the Verbose view.
export function extraArgs(args: unknown): string {
  if (!args || typeof args !== "object") return "";
  const rest = Object.keys(args).filter((k) => k !== "command" && k !== "description");
  return rest.length ? JSON.stringify(args, null, 2) : "";
}

export function describeArgs(args: unknown): string {
  if (args && typeof args === "object") {
    const a = args as Record<string, unknown>;
    if (typeof a.description === "string" && a.description) return a.description;
    if (typeof a.command === "string") return a.command;
    const s = JSON.stringify(args);
    return s === "{}" ? "" : s;
  }
  return String(args ?? "");
}

export const meterText = (line: string) => (line || "").replace(/^\[harness\] /, "");
