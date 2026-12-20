// The review's extension point: what other features hang on a diff, such as comments on a line.
//
// Every line of a diff has an anchor: the file's path, a side and the line's number on that side. An added line is
// on the "new" side, a removed one on the "old" side, and an unchanged line on both (its anchor is the "new" one,
// with `other` giving its "old" number). With the commits both sides resolved to (`ReviewContext`), an anchor
// pins a line of a revision exactly; for the working tree or the index there is no commit, so the anchor holds for
// the files as they are now.
//
// An addon can:
// * put a button in a line's gutter (shown on hover and focus): `gutter`;
// * draw something under a line, such as a comment thread: `belowLine`;
// * add something to a file card's header, such as a count of comments: `fileHeader`;
// * draw something under a file's diff, such as threads on lines the diff doesn't show: `afterFile`;
// * draw a bar above the files, such as the comments' Send to agent: `toolbar`.
//
// `belowLine`, `afterFile` and `toolbar` return null when they have nothing to draw, so no empty row is added. An addon
// whose output depends on state of its own registers again when that state changes, which redraws the views.
//
// Register one with `registerReviewAddon` (it returns a function that takes it off again); the diff view redraws.

import { useSyncExternalStore, type ReactNode } from "react";
import type { DiffLine, Side } from "@/store/compare";

export type LineSide = "old" | "new";

export interface LineAnchor {
  path: string;
  side: LineSide;
  line: number;
  // An unchanged line's number on the other side.
  other?: number;
}

export interface ReviewContext {
  folder: string;
  root: string;
  base: Side;
  target: Side;
  mergeBase: string | null;
}

export interface ReviewAddon {
  id: string;
  gutter?: { label: string; icon?: ReactNode; onSelect: (a: LineAnchor, ctx: ReviewContext, line: DiffLine) => void };
  belowLine?: (a: LineAnchor, ctx: ReviewContext, line: DiffLine) => ReactNode;
  fileHeader?: (path: string, ctx: ReviewContext) => ReactNode;
  afterFile?: (path: string, ctx: ReviewContext) => ReactNode;
  toolbar?: (ctx: ReviewContext, files: string[]) => ReactNode;
}

// The anchor of a diff line in a file.
export function anchorOf(path: string, l: DiffLine): LineAnchor {
  if (l.kind === "del") return { path, side: "old", line: l.old ?? 0 };
  return { path, side: "new", line: l.new ?? 0, other: l.kind === "context" ? l.old : undefined };
}

// The anchor as text, for element ids and maps: "src/app.rs:new:12".
export const anchorKey = (a: LineAnchor) => `${a.path}:${a.side}:${a.line}`;

let addons: ReviewAddon[] = [];
const listeners = new Set<() => void>();
const emit = () => {
  for (const l of listeners) l();
};

export function registerReviewAddon(addon: ReviewAddon): () => void {
  addons = [...addons.filter((a) => a.id !== addon.id), addon];
  emit();
  return () => {
    addons = addons.filter((a) => a !== addon);
    emit();
  };
}

export function useReviewAddons(): ReviewAddon[] {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => void listeners.delete(l);
    },
    () => addons,
  );
}
