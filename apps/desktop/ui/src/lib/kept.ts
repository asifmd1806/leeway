import { useRef } from "react";

// The last value that wasn't null: a dialog keeps showing what it showed while it fades out after closing, instead of
// emptying first.
export function useKept<T>(value: T | null | undefined): T | null {
  const kept = useRef<T | null>(value ?? null);
  if (value != null) kept.current = value;
  return kept.current;
}
