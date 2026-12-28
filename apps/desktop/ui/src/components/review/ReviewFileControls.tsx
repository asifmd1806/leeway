// Shared file-level controls. The full review and compact Changes panel have deliberately different typography and
// zero-count policies; their actions and data semantics are identical.
import { FoldVertical, UnfoldVertical } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { loadFile, type FileChange } from "@/store/compare";

type Variant = "page" | "changes";

export function FileCounts({
  f,
  variant,
}: {
  f: Pick<FileChange, "additions" | "deletions" | "binary">;
  variant: Variant;
}) {
  const compact = variant === "changes";
  if (f.binary)
    return <span className={compact ? "shrink-0 text-[11px] text-text-3" : "text-[11.5px] text-text-3"}>binary</span>;
  // Full review (and the dedicated file tab) displays known +0 additions; the compact panel omits them.
  // Both omit unknown counts and zero deletions.
  return (
    <span
      className={
        compact
          ? "shrink-0 whitespace-nowrap font-code text-[11px] font-semibold"
          : "whitespace-nowrap font-code text-[11.5px]"
      }
    >
      {f.additions != null && (!compact || f.additions > 0) && (
        <span className={compact ? "change-plus" : "review-plus"}>+{f.additions}</span>
      )}
      {f.deletions != null && f.deletions > 0 && (
        <span className={compact ? "change-minus ml-1" : "review-minus ml-1.5"}>−{f.deletions}</span>
      )}
    </span>
  );
}

export function WholeFileButton({
  f,
  whole,
  variant,
}: {
  f: Pick<FileChange, "path" | "binary">;
  whole: boolean;
  variant: Variant;
}) {
  if (f.binary) return null;
  const label = whole ? "Show only the changes" : "Show the whole file";
  const tip = whole && variant === "page" ? "Show only the lines around the changes" : label;
  return (
    <Tip label={tip}>
      <Button variant="ghost" size="act" aria-label={label} onClick={() => void loadFile(f.path, !whole)}>
        {whole ? <FoldVertical /> : <UnfoldVertical />}
      </Button>
    </Tip>
  );
}
