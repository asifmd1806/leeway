import type { Option } from "@/components/ui/select";
import type { ModelList } from "@/lib/types";

// Every effort level an API takes, weakest first. Each model takes some of them, and its details list which.
export const EFFORT_LEVELS = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];

const NAMES: Record<string, string> = {
  none: "None",
  minimal: "Minimal",
  low: "Low",
  medium: "Medium",
  high: "High",
  xhigh: "Extra high",
  max: "Max",
};

export const effortName = (level: string) => NAMES[level] || level;

export const isEffort = (v: unknown): v is string => typeof v === "string" && EFFORT_LEVELS.includes(v);

// The levels `model` takes, from its provider's list; null while the list is loading.
export function levelsOf(list: ModelList | null, model: string): string[] | null {
  if (!list) return null;
  return list.models.find((m) => m.id === model)?.efforts ?? [];
}

// The level a model takes nearest to `wanted` (the higher one on a tie), as the backend fits it.
export function fitEffort(levels: string[], wanted: string): string {
  if (!wanted || levels.includes(wanted)) return wanted;
  const want = EFFORT_LEVELS.indexOf(wanted);
  let best = "";
  let gap = Infinity;
  for (const l of levels) {
    const d = Math.abs(EFFORT_LEVELS.indexOf(l) - want);
    if (d < gap || (d === gap && EFFORT_LEVELS.indexOf(l) > EFFORT_LEVELS.indexOf(best))) [best, gap] = [l, d];
  }
  return best;
}

export function effortOptions(levels: string[]): Option[] {
  return [{ value: "", label: "The model's default" }, ...levels.map((l) => ({ value: l, label: effortName(l) }))];
}
