// One file's diff in a tab of the side panel, in the Changes view's comparison: the lines around
// the changes, or with Whole file the whole file with its changes marked. Review comments work here as on the review
// page.

import { GitCompareArrows } from "lucide-react";
import { useEffect } from "react";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/misc";
import { loadFile, openReview, selectFile, sideLabel, startReview, useReview } from "@/store/compare";
import { useReviewAddons } from "./addons";
import { DiffView } from "./DiffView";
import { Counts, sidePhrase, STATUS_WORD, StatusLetter, Toolbars, useReviewContext } from "./ReviewPage";

export function FileDiffTab({ path }: { path: string }) {
  const s = useReview();
  const ctx = useReviewContext();
  const addons = useReviewAddons();
  const f = s.compared?.files.find((x) => x.path === path);
  const state = s.files[path];
  useEffect(() => {
    if (!s.ready && !s.loading && !s.error) void startReview();
  }, [s.ready, s.loading, s.error]);
  useEffect(() => {
    if (f && !state?.diff && !state?.loading && !state?.error) void loadFile(path);
  }, [f, path, state?.diff, state?.loading, state?.error]);
  const whole = !!state?.whole;
  const name = path.split("/").pop() || path;
  const dir = path.slice(0, path.length - name.length).replace(/\/$/, "");
  const all = () => {
    selectFile(path);
    openReview();
    setTimeout(
      () => document.querySelector(`[data-file="${CSS.escape(path)}"]`)?.scrollIntoView({ block: "start" }),
      80,
    );
  };
  return (
    <div className="flex h-full min-h-0 flex-col bg-bg">
      <div className="flex flex-col gap-1.5 border-b border-border px-3 py-2">
        <div className="flex min-w-0 items-center gap-2">
          {f && <StatusLetter status={f.status} />}
          <div className="min-w-0 flex-1" title={f?.old_path ? `${f.old_path} → ${path}` : path}>
            <div className="truncate font-code text-[12.5px] font-semibold">{name}</div>
            {dir && (
              <div className="tail-cut text-[11px] text-text-3">
                <bdi>{dir}</bdi>
              </div>
            )}
          </div>
          {f && <Counts f={f} />}
        </div>
        <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
          <span className="min-w-0 truncate text-[11.5px] text-text-3">
            {f ? `${STATUS_WORD[f.status] || f.status}, ` : ""}
            {sideLabel(s.base)} → {sideLabel(s.target)}
          </span>
          <span className="flex-1" />
          {f && !f.binary && (
            <Segmented
              label="Show"
              value={whole ? "whole" : "changes"}
              onChange={(v) => void loadFile(path, v === "whole")}
              className="text-[11.5px] [&_button]:px-2 [&_button]:py-[2px]"
              options={[
                { value: "changes", label: "Changes" },
                { value: "whole", label: "Whole file" },
              ]}
            />
          )}
          <Button size="sm" variant="ghost" onClick={all} title="Every changed file's diff, in the main column">
            <GitCompareArrows />
            All changes
          </Button>
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-auto">
        {s.error ? (
          <p className="m-0 whitespace-pre-wrap px-3 py-2.5 font-code text-[12px]">{s.error}</p>
        ) : !s.compared ? (
          <p className="m-0 px-3 py-2.5 text-[12.5px] text-text-3">{s.loading ? "Reading the repository…" : ""}</p>
        ) : !f ? (
          <p className="m-0 px-3 py-2.5 text-[12.5px] text-text-3">
            {path} doesn't differ between {sidePhrase(s.base)} and {sidePhrase(s.target)}.
          </p>
        ) : state?.error ? (
          <p className="m-0 whitespace-pre-wrap px-3 py-2.5 font-code text-[12px]">{state.error}</p>
        ) : state?.diff && ctx ? (
          <>
            <div className="px-3 pt-2 empty:hidden">
              <Toolbars ctx={ctx} files={[f]} />
            </div>
            <DiffView
              diff={state.diff}
              layout="unified"
              ctx={ctx}
              whole={whole}
              onShowAll={() => void loadFile(path, true)}
              nowrap
            />
            {addons.map((a) => {
              const node = a.afterFile?.(path, ctx);
              return node == null || node === false ? null : <div key={a.id}>{node}</div>;
            })}
          </>
        ) : (
          <p className="m-0 px-3 py-2.5 text-[12.5px] text-text-3">Loading…</p>
        )}
      </div>
    </div>
  );
}
