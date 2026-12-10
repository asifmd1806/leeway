// The Dev workbench's Git view in the side panel (view "review"): what to compare, then the files that differ. The
// comparison is one of three: the uncommitted changes (the last commit to the working tree), the last commit (its
// parent to it), or two branches, from one to the other, picked from the repository's branches (the "to" side can
// also be the working tree). Clicking a file opens its diff in a tab of its own; Review all opens every file's diff
// in the main column.

import { ArrowLeftRight, GitCompareArrows, RotateCw } from "lucide-react";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Segmented, Tag } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { plural } from "@/lib/format";
import { INDEX, openReview, setSides, startReview, swapSides, useReview, WORKTREE, type Refs } from "@/store/compare";
import { openDiffTab, useWb } from "@/store/workbench";
import { Counts, sidePhrase, StatusLetter } from "./ReviewPage";
import { RefPicker } from "./RefPicker";

type Mode = "uncommitted" | "last" | "branches";

const LAST_BASE = "HEAD~1";

function modeOf(base: string, target: string): Mode {
  if (base === "HEAD" && (target === WORKTREE || target === INDEX)) return "uncommitted";
  if (base === LAST_BASE && target === "HEAD") return "last";
  return "branches";
}

function setMode(mode: Mode, refs: Refs | null) {
  if (mode === "uncommitted") return setSides({ base: "HEAD", target: WORKTREE, mergeBase: false });
  if (mode === "last") return setSides({ base: LAST_BASE, target: "HEAD", mergeBase: false });
  // Two branches: from the repository's main branch to the one checked out, as a pull request would show it.
  const to = refs?.current || "HEAD";
  const from = refs?.default_base && refs.default_base !== to ? refs.default_base : refs?.branches.find((b) => !b.remote && b.name !== to)?.name || to;
  setSides({ base: from, target: to, mergeBase: true });
}

export function GitView() {
  const s = useReview();
  const diffOpen = useWb((w) => w.active?.startsWith("d:") ? w.active.slice(2) : null);
  const [picking, setPicking] = useState(false); // Branches chosen, even while its two sides match another mode
  useEffect(() => {
    if (!s.ready && !s.loading && !s.error) void startReview();
  }, [s.ready, s.loading, s.error]);
  const derived = modeOf(s.base, s.target);
  const mode: Mode = picking ? "branches" : derived;
  const files = s.compared?.files || [];
  const usable = s.folders.filter((f) => f.root);
  const subject = s.refs?.branches.find((b) => b.name === s.refs?.current)?.subject;
  const local = s.target === WORKTREE || s.target === INDEX;
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex flex-col gap-2 border-b border-border px-3 pb-2.5 pt-2.5">
        {usable.length > 1 && (
          <Select
            label="Repository"
            size="sm"
            value={s.folder || ""}
            onChange={(v) => void startReview(v)}
            options={usable.map((f) => ({ value: f.path, label: f.root || f.path }))}
          />
        )}
        <Segmented
          label="Compare"
          value={mode}
          onChange={(m) => {
            setPicking(m === "branches");
            setMode(m, s.refs);
          }}
          className="flex w-full text-[12px] [&_button]:min-w-0 [&_button]:flex-1 [&_button]:truncate [&_button]:whitespace-nowrap [&_button]:px-1.5 [&_button]:py-[3px]"
          options={[
            { value: "uncommitted", label: "Uncommitted" },
            { value: "last", label: "Last commit" },
            { value: "branches", label: "Branches" },
          ]}
        />
        {/* What is compared, with the button that reads it again on the right. */}
        <div className="flex items-end gap-1.5">
          {mode === "branches" ? (
            <div className="flex min-w-0 flex-1 flex-wrap items-end gap-1.5">
              <RefPicker narrow label="From" value={s.base} refs={s.refs} onChange={(base) => setSides({ base })} />
              <Tip label={local ? "The working tree can only be compared to" : "Swap from and to"}>
                <Button variant="ghost" size="icon" aria-label="Swap from and to" disabled={local} onClick={swapSides}>
                  <ArrowLeftRight />
                </Button>
              </Tip>
              <RefPicker narrow label="To" value={s.target} refs={s.refs} local={{ changed: s.refs?.changed || 0 }} onChange={(target) => setSides({ target })} />
            </div>
          ) : mode === "last" ? (
            <p className="m-0 min-w-0 flex-1 truncate text-[12px] text-text-2" title={subject}>
              {subject ? <>The last commit on {s.refs?.current || "HEAD"}: {subject}</> : "The last commit."}
            </p>
          ) : (
            <p className="m-0 min-w-0 flex-1 text-[12px] text-text-2">
              {s.target === INDEX ? "Staged changes" : "Staged, unstaged and new files"} since the last commit{s.refs?.current ? ` on ${s.refs.current}` : ""}.
            </p>
          )}
          <Tip label="Read the changes again">
            <Button variant="ghost" size="act" aria-label="Read the changes again" onClick={() => void startReview(s.folder || undefined)}>
              <RotateCw className={cn(s.loading && "animate-spin")} />
            </Button>
          </Tip>
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto px-1.5 py-1.5">
        {s.error ? (
          <p className="m-1.5 whitespace-pre-wrap rounded-sm border border-border-strong px-2.5 py-2 font-code text-[11.5px]">
            {mode === "last" && /HEAD~1/.test(s.error) ? "This repository has only one commit, so there is no earlier one to compare it with." : s.error}
          </p>
        ) : !s.compared ? (
          <p className="m-1.5 text-[12.5px] text-text-3">{s.loading ? "Reading the repository…" : ""}</p>
        ) : !files.length ? (
          <p className="m-1.5 text-[12.5px] text-text-3">
            {mode === "uncommitted" ? "Nothing has changed since the last commit." : `Nothing differs between ${sidePhrase(s.base)} and ${sidePhrase(s.target)}.`}
          </p>
        ) : (
          <>
            <div className="flex items-center gap-2 px-1.5 pb-1.5 pt-0.5 text-[12px] text-text-2">
              <span>
                {plural(files.length, "file", "files")}
                {s.compared.truncated && " (the first ones)"}, <Counts f={{ additions: s.compared.additions, deletions: s.compared.deletions, binary: false }} />
              </span>
              {s.refs && s.refs.host !== "this computer" && <Tag title={`The repository is on ${s.refs.host}`}>{s.refs.host}</Tag>}
              <span className="flex-1" />
              <Button size="sm" variant="ghost" onClick={openReview} title="Every file's diff, in the main column">
                <GitCompareArrows />
                Review all
              </Button>
            </div>
            {s.compared.note && <p className="m-0 px-1.5 pb-1.5 text-[12px] text-text-3">{s.compared.note}</p>}
            {files.map((f) => (
              <button
                key={f.path}
                type="button"
                onClick={() => openDiffTab(f.path)}
                title={f.old_path ? `${f.old_path} → ${f.path}` : f.path}
                className={cn(
                  "flex w-full min-w-0 items-center gap-2 rounded-sm px-1.5 py-[5px] text-left hover:bg-surface-2",
                  diffOpen === f.path && "bg-surface-2",
                  f.status === "deleted" && "text-text-3",
                )}
              >
                <StatusLetter status={f.status} />
                <FileName path={f.path} />
                <Counts f={f} />
              </button>
            ))}
          </>
        )}
      </div>
    </div>
  );
}

// A file's name, then its folder in grey, cut from the left when there is no room.
function FileName({ path }: { path: string }) {
  const name = path.split("/").pop() || path;
  const dir = path.slice(0, path.length - name.length).replace(/\/$/, "");
  return (
    <span className="flex min-w-0 flex-1 items-baseline gap-1.5">
      <span className="shrink-0 font-code text-[12px]">{name}</span>
      {dir && (
        <span className="tail-cut min-w-0 text-[11.5px] text-text-3">
          <bdi>{dir}</bdi>
        </span>
      )}
    </span>
  );
}
