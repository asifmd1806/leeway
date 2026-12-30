import type { Project, SpaceMode } from "@/lib/types";

export function effectiveSpaceMode(project: Pick<Project, "kind" | "space_mode">): SpaceMode | null {
  return project.kind === "bot" ? null : (project.space_mode ?? "collaborative");
}

export const SPACE_MODES = [
  {
    id: "collaborative",
    title: "Collaborative",
    summary: "You lead the work.",
    detail:
      "Create separate conversations whenever you need them. Keep your project's memory, artifacts and canvases together.",
    points: [
      "Multiple user-created conversations",
      "Shared project context and files",
      "You decide how and when work runs",
    ],
    available: true,
  },
  {
    id: "managed",
    title: "Managed",
    summary: "Leeway coordinates the work.",
    detail:
      "A single primary conversation follows your objective and coordinates background work with independent specialist bots.",
    points: ["One primary conversation", "Coordinated tasks, routines and outcomes", "Specialists invoked as needed"],
    available: false,
  },
] as const;

export function canCreateSpace(mode: SpaceMode | ""): mode is "collaborative" {
  return mode === "collaborative";
}
