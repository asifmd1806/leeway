// One current activity line. Never echo shell text, arbitrary search queries, payloads, URLs or credentials.
import type { Doing } from "@/lib/types";
import { safeActivity } from "./toolPresentation";

export function toolActivity(tool: string, args: unknown): string {
  return safeActivity(tool, args);
}

export function activityLine(doing: Doing | null | undefined): string {
  return doing?.tool ? toolActivity(doing.tool, doing.args) : "Waiting for the model";
}
