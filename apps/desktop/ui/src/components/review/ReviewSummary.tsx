// The Dev workbench's Review panel beside the chat: which two sides are compared, the files that differ, and the
// Review changes button that opens the whole review in the main column. Clicking a file opens the review at it.

import { GitCompareArrows } from "lucide-react";
import { useEffect } from "react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/cn";
import { plural } from "@/lib/format";
import { openReview, selectFile, sideLabel, startReview, useReview } from "@/store/compare";
import { Counts, STATUS_WORD } from "./ReviewPage";

const SHOWN = 40;

export function ReviewSummary() {
  const s = useReview();
  useEffect(() => {
    if (!s.ready && !s.loading && !s.error) void startReview();
  }, [s.ready, s.loading, s.error]);
  const files = s.compared?.files || [];
  const open = (path?: string) => {
    if (path) selectFile(path);
    openReview();
    if (path) {
      // The page draws the cards first; then bring this one up.
      setTimeout(() => document.querySelector(`[data-file="${CSS.escape(path)}"]`)?.scrollIntoView({ block: "start" }), 80);
    }
  };
  return (
    <div className="flex flex-col gap-2">
      <Button variant="primary" size="sm" className="self-start" onClick={() => open()}>
        <GitCompareArrows />
        Review changes
      </Button>
      {s.error ? (
        <p className="m-0 whitespace-pre-wrap rounded-sm border border-border-strong px-2.5 py-2 font-code text-[11.5px]">{s.error}</p>
      ) : !s.compared ? (
        <p className="my-0.5 text-[12.5px] text-text-3">{s.loading ? "Reading the repository…" : ""}</p>
      ) : (
        <>
          <p className="m-0 text-[12px] text-text-2">
            <span className="font-code">{sideLabel(s.base)}</span> → <span className="font-code">{sideLabel(s.target)}</span>:{" "}
            {files.length ? (
              <>
                {plural(files.length, "file", "files")}, <Counts f={{ additions: s.compared.additions, deletions: s.compared.deletions, binary: false }} />
              </>
            ) : (
              "nothing differs"
            )}
          </p>
          <div className="flex flex-col">
            {files.slice(0, SHOWN).map((f) => (
              <button
                key={f.path}
                type="button"
                onClick={() => open(f.path)}
                title={`${f.path} (${STATUS_WORD[f.status] || f.status})`}
                className={cn("flex min-w-0 items-center gap-2 rounded-sm px-1.5 py-1 text-left hover:bg-surface-2", f.status === "deleted" && "text-text-3")}
              >
                <span className="tail-cut min-w-0 flex-1 font-code text-[12px]">
                  <bdi>{f.path}</bdi>
                </span>
                <Counts f={f} />
              </button>
            ))}
            {files.length > SHOWN && <p className="m-0 px-1.5 py-1 text-[12px] text-text-3">and {files.length - SHOWN} more</p>}
          </div>
        </>
      )}
    </div>
  );
}
