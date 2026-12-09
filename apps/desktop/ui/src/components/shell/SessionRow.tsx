import { Archive, ArchiveRestore, Pin } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import type { SessionRow as Row } from "@/lib/types";
import { archiveRow } from "@/store/app";

// The hover button that archives a chat, or brings an archived one back.
export function ArchiveRowButton({ row, className }: { row: Row; className?: string }) {
  const what = row.archived ? "Bring back" : "Archive";
  return (
    <Tip label={what}>
      <Button
        variant="ghost"
        size="icon"
        aria-label={`${what} ${row.title || row.id}`}
        className={cn("absolute right-1 top-1/2 -translate-y-1/2 p-[5px] opacity-0 focus-visible:opacity-100 group-hover:opacity-100", className)}
        onClick={(e) => {
          e.stopPropagation();
          void archiveRow(row);
        }}
      >
        {row.archived ? <ArchiveRestore /> : <Archive />}
      </Button>
    </Tip>
  );
}

export const PinMark = ({ className }: { className?: string }) => (
  <Pin aria-label="Pinned" className={cn("inline size-[11px] shrink-0 align-[-1px] text-text-2", className)} />
);
