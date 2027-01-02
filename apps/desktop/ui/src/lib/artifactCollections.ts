import type { Artifact, ProjectArtifact } from "./types";
import type { CanvasPage } from "@/components/side/Canvas";

export type ArtifactCollection = "all" | "files" | "canvas";

// A title or an artifact ID alone is not a workspace identity. Two different
// chats/tasks can have the same title and (for imported histories) the same ID.
export const sourceArtifact = (session: string, id: string) => JSON.stringify([session, id]);
export const artifactIdentity = (a: Artifact) => sourceArtifact(a.made_by.session, a.id);

export function collectArtifacts(rows: ProjectArtifact[], collection: ArtifactCollection) {
  if (collection === "all") return rows;
  if (collection === "files") return rows.filter((a) => a.kind !== "canvas");
  return rows.filter((a) => a.kind === "canvas").sort((a, b) => (b.updated || b.created) - (a.updated || a.created));
}

export function ownArtifact(a: Artifact, session: string | null, list: Artifact[]) {
  return !!session && a.made_by.session === session && list.some((x) => artifactIdentity(x) === artifactIdentity(a));
}

export function canvasPreviewLines(page: CanvasPage): string[] {
  const lines: string[] = [];
  const add = (value?: string) => {
    for (const raw of value?.split(/\r?\n/) || []) {
      const line = raw
        .trim()
        .replace(/^#{1,6}\s+/, "")
        .trim();
      if (line && line !== page.title && !lines.includes(line) && lines.length < 3) lines.push(line);
      if (lines.length >= 3) break;
    }
  };
  for (const block of page.blocks) {
    if (lines.length >= 3) break;
    if (block.type === "checklist") {
      for (const it of block.items || [])
        if (it.text?.trim()) add(`${it.state === "done" || it.state === "pass" ? "✓" : "□"} ${it.text}`);
    } else if (block.type === "facts") {
      for (const it of block.items || []) add([it.label, it.value].filter(Boolean).join(" · "));
    } else if (block.type === "table") {
      add(block.title || block.columns?.join(" · "));
      for (const row of block.rows || []) add(row.join(" · "));
    } else {
      add(block.title);
      // Plain text only, no rendered Markdown, embedded media, or live actions in a thumbnail.
      if (block.type === "markdown" || block.type === "callout") add(block.text);
      else if (block.type === "plan") for (const step of block.steps || []) add(step.text);
    }
  }
  return lines;
}
