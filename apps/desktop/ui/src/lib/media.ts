// Which files the window previews as pictures, recordings or videos, by their names (the same list the backend
// serves, see leeway_workbench_shared::files::media_type), and paths in Markdown resolved against a folder.

export type MediaKind = "image" | "audio" | "video";

const IMAGE = new Set([
  "png",
  "jpg",
  "jpeg",
  "jfif",
  "pjpeg",
  "pjp",
  "gif",
  "webp",
  "avif",
  "bmp",
  "ico",
  "cur",
  "svg",
  "apng",
]);
const AUDIO = new Set(["mp3", "wav", "ogg", "oga", "opus", "m4a", "aac", "flac", "weba"]);
const VIDEO = new Set(["mp4", "m4v", "webm", "ogv", "mov"]);

export function mediaKind(name: string): MediaKind | null {
  const ext = /\.([^./\\]+)$/.exec(name)?.[1]?.toLowerCase() || "";
  return IMAGE.has(ext) ? "image" : AUDIO.has(ext) ? "audio" : VIDEO.has(ext) ? "video" : null;
}

export const isAbsolute = (p: string) => p.startsWith("/") || /^[A-Za-z]:[\\/]/.test(p) || p.startsWith("\\\\");

// `rel` from the folder `dir`, with `.` and `..` worked out. A relative `dir` is inside a root ("" is the root
// itself), and the answer is null when `..` would leave it. An absolute `rel` is kept as it is.
export function joinPath(dir: string, rel: string): string | null {
  if (isAbsolute(rel)) return rel;
  const abs = isAbsolute(dir);
  const lead = abs ? (/^[A-Za-z]:/.exec(dir)?.[0] ?? "") : "";
  const out = dir.slice(lead.length).split(/[\\/]/).filter(Boolean);
  for (const part of rel.split(/[\\/]/)) {
    if (!part || part === ".") continue;
    if (part === "..") {
      if (!out.length) return null;
      out.pop();
    } else out.push(part);
  }
  return abs ? `${lead}/${out.join("/")}` : out.join("/");
}
