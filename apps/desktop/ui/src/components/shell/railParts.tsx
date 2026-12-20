import { useSyncExternalStore, type ReactNode } from "react";
import { cn } from "@/lib/cn";
import { load, save, type Kept } from "@/lib/persisted";

// The pieces every rail button shares, the rail's own and the waiting-on-you one in Threads.

// Whether the rail shows each icon's name beside it. The window keeps the choice between launches. The bars beside the
// rail read it too: on a Mac they make room for the traffic lights only while the rail is narrow (see WindowButtons).
const EXPANDED: Kept<boolean> = { key: "leeway-rail-expanded", fallback: false, read: (raw) => (typeof raw === "boolean" ? raw : undefined) };
let expanded: boolean | null = null;
const listeners = new Set<() => void>();
const current = () => (expanded ??= load(EXPANDED));
function setExpanded(next: boolean | ((cur: boolean) => boolean)) {
  const v = typeof next === "function" ? next(current()) : next;
  if (v === current()) return;
  expanded = v;
  save(EXPANDED, v);
  for (const l of listeners) l();
}
export function useRailExpanded(): [boolean, typeof setExpanded] {
  const v = useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => void listeners.delete(cb);
    },
    current,
  );
  return [v, setExpanded];
}

// Rail tooltips come quicker than the window's others: they're the only way to read an icon while the rail is narrow.
export const RAIL_TIP_DELAY = 150;

/** A tooltip's words: the name, and a short extra (its keys, a count) in a lighter tone. */
export function railTip(name: string, extra?: string): ReactNode {
  return extra ? (
    <>
      {name}
      <span className="ml-2 opacity-60">{extra}</span>
    </>
  ) : (
    name
  );
}

/** The look of a rail button: an icon in a square, or with the rail expanded, a row with the icon and its name. */
export const railButtonClass = (expanded: boolean, active?: boolean) =>
  cn("rounded-sm", expanded && "w-full justify-start gap-2.5 px-[9px] font-normal", active && "bg-surface-2 text-text");

/** The name beside a rail icon, shown only while the rail is expanded. */
export function RailName({ name, extra }: { name: string; extra?: ReactNode }) {
  return (
    <>
      <span className="min-w-0 truncate text-[13px]">{name}</span>
      {extra != null && <span className="ml-auto shrink-0 text-[12px] text-text-3">{extra}</span>}
    </>
  );
}
