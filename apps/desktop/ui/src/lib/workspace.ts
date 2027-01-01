import type { WorkspaceScope } from "./types";

type Owner = { spaceId: string | null; projectId: string | null };

/** Explicit owner arguments, never a project ID fabricated from a Space. */
export function workspaceScope(owner: Owner): WorkspaceScope | null {
  if (owner.spaceId && owner.projectId) throw new Error("A session cannot have both Space and Project owners.");
  if (owner.spaceId) return { space: owner.spaceId };
  if (owner.projectId) return { project: owner.projectId };
  return null;
}

/** Cache namespace only. Legacy project keys remain readable; a Space never reuses them. */
export function workspaceKey(owner: Owner): string {
  return owner.spaceId ? `space:${owner.spaceId}` : owner.projectId || "";
}
