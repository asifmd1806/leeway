// Review changes: the main column shows what differs between two sides of a repository, file by file. The header
// picks the folder (the session's working folder or a project source folder), the base and the side to compare,
// whether to start from where the two parted (as a pull request does) and a unified or split layout. The list on the
// left jumps to a file; each file's diff loads when it comes into view.

import {
  ArrowLeftRight,
  ChevronDown,
  ChevronRight,
  FoldVertical,
  GitCompareArrows,
  RotateCw,
  UnfoldVertical,
  X,
} from "lucide-react";
import { useEffect, useMemo, useRef } from "react";
import { Button } from "@/components/ui/button";
import { CopyButton, Segmented, Tag } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { plural } from "@/lib/format";
import {
  closeReview,
  INDEX,
  loadFile,
  selectFile,
  setLayout,
  setSides,
  sideLabel,
  startReview,
  swapSides,
  toggleCollapsed,
  useReview,
  WORKTREE,
  type FileChange,
} from "@/store/compare";
import { useReviewAddons, type ReviewContext } from "./addons";
import { DiffView } from "./DiffView";
import { RefPicker } from "./RefPicker";
import { Select } from "@/components/ui/select";

export const STATUS_WORD: Record<string, string> = {
  added: "added",
  modified: "changed",
  deleted: "deleted",
  renamed: "renamed",
  copied: "copied",
  type: "kind changed",
  untracked: "new",
};

export function Counts({ f }: { f: Pick<FileChange, "additions" | "deletions" | "binary"> }) {
  if (f.binary) return <span className="text-[11.5px] text-text-3">binary</span>;
  return (
    <span className="whitespace-nowrap font-code text-[11.5px]">
      {f.additions != null && <span className="review-plus">+{f.additions}</span>}
      {f.deletions != null && f.deletions > 0 && <span className="review-minus ml-1.5">−{f.deletions}</span>}
    </span>
  );
}

export function useReviewContext(): ReviewContext | null {
  const c = useReview((s) => s.compared);
  const folder = useReview((s) => s.folder);
  return useMemo(
    () => (c && folder ? { folder, root: c.root, base: c.base, target: c.target, mergeBase: c.merge_base } : null),
    [c, folder],
  );
}

export function ReviewPage() {
  const s = useReview();
  const scroller = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!s.ready && !s.loading && !s.error) void startReview();
  }, [s.ready, s.loading, s.error]);
  const ctx = useReviewContext();
  const files = s.compared?.files || [];
  const jump = (path: string) => {
    selectFile(path);
    const el = scroller.current?.querySelector(`[data-file="${CSS.escape(path)}"]`);
    el?.scrollIntoView({ block: "start", behavior: "smooth" });
  };
  const local = s.target === WORKTREE || s.target === INDEX;
  const usable = s.folders.filter((f) => f.root);
  return (
    <div className="flex min-h-0 flex-1 flex-col" aria-label="Review changes">
      <header className="flex flex-col gap-2.5 border-b border-border px-5 pb-3 pt-3">
        <div className="flex min-w-0 items-center gap-2">
          <GitCompareArrows className="size-[18px] shrink-0 text-text-3" />
          <h1 className="m-0 text-[16px] font-semibold">Review changes</h1>
          {usable.length > 1 ? (
            <Select
              label="Repository"
              size="sm"
              className="ml-1 max-w-[340px]"
              value={s.folder || ""}
              onChange={(v) => void startReview(v)}
              options={usable.map((f) => ({ value: f.path, label: f.root }))}
            />
          ) : (
            s.refs && (
              <code
                className="tail-cut ml-1 min-w-0 max-w-[420px] font-code text-[12px] text-text-3"
                title={s.refs.root}
              >
                <bdi>{s.refs.root}</bdi>
              </code>
            )
          )}
          {s.refs && s.refs.host !== "this computer" && (
            <Tag title={`The repository is on ${s.refs.host}`}>{s.refs.host}</Tag>
          )}
          <span className="flex-1" />
          <Segmented
            label="Layout"
            value={s.layout}
            onChange={setLayout}
            className="text-[12px] [&_button]:px-2.5 [&_button]:py-[3px]"
            options={[
              { value: "unified", label: "Unified" },
              { value: "split", label: "Split" },
            ]}
          />
          <Tip label="Read the changes again">
            <Button
              variant="ghost"
              size="icon"
              aria-label="Refresh"
              onClick={() => void startReview(s.folder || undefined)}
            >
              <RotateCw className={cn(s.loading && "animate-spin")} />
            </Button>
          </Tip>
          <Tip label="Close the review">
            <Button variant="ghost" size="icon" aria-label="Close the review" onClick={closeReview}>
              <X />
            </Button>
          </Tip>
        </div>
        <div className="flex flex-wrap items-end gap-2">
          <RefPicker label="Base" value={s.base} refs={s.refs} onChange={(base) => setSides({ base })} />
          <Tip label={local ? "The working tree and staged changes can only be compared to" : "Swap base and compare"}>
            <Button variant="ghost" size="icon" aria-label="Swap base and compare" disabled={local} onClick={swapSides}>
              <ArrowLeftRight />
            </Button>
          </Tip>
          <RefPicker
            label="Compare"
            value={s.target}
            refs={s.refs}
            local={{ changed: s.refs?.changed || 0 }}
            onChange={(target) => setSides({ target })}
          />
          <label
            className="mb-1.5 ml-2 flex cursor-pointer items-center gap-1.5 text-[12.5px] text-text-2"
            title="Like a pull request: leave out what the base gained after the two parted"
          >
            <input type="checkbox" checked={s.mergeBase} onChange={(e) => setSides({ mergeBase: e.target.checked })} />
            Only the compared side's changes
          </label>
          <span className="flex-1" />
          {s.compared && (
            <span className="mb-1.5 text-[12.5px] text-text-2">
              {plural(files.length, "file", "files")}
              {s.compared.truncated && " (first ones)"} ·{" "}
              <Counts f={{ additions: s.compared.additions, deletions: s.compared.deletions, binary: false }} />
            </span>
          )}
        </div>
        {s.compared?.note && <p className="m-0 text-[12.5px] text-text-3">{s.compared.note}</p>}
      </header>
      {s.error ? (
        <div className="px-5 py-4">
          <p className="m-0 whitespace-pre-wrap rounded-sm border border-border-strong px-3 py-2 font-code text-[12px]">
            {s.error}
          </p>
        </div>
      ) : !s.compared ? (
        <p className="m-0 px-5 py-4 text-[13px] text-text-3">{s.loading ? "Reading the repository…" : ""}</p>
      ) : !files.length ? (
        <p className="m-0 px-5 py-4 text-[13px] text-text-3">
          Nothing differs between {sidePhrase(s.base)} and {sidePhrase(s.target)}.
        </p>
      ) : (
        <div className="flex min-h-0 flex-1">
          <nav
            aria-label="Changed files"
            className="w-[260px] shrink-0 overflow-y-auto border-r border-border bg-side py-1.5 max-[1000px]:hidden"
          >
            {files.map((f) => (
              <button
                key={f.path}
                type="button"
                onClick={() => jump(f.path)}
                className={cn(
                  "flex w-full min-w-0 items-center gap-2 px-3 py-[5px] text-left text-[12.5px] hover:bg-surface-2",
                  s.selected === f.path && "bg-surface-2 font-semibold",
                )}
                title={f.old_path ? `${f.old_path} → ${f.path}` : f.path}
              >
                <StatusLetter status={f.status} />
                <span className="tail-cut min-w-0 flex-1 font-code text-[12px]">
                  <bdi>{f.path}</bdi>
                </span>
                <Counts f={f} />
              </button>
            ))}
          </nav>
          <div ref={scroller} className="min-w-0 flex-1 overflow-y-auto px-4 pb-10 pt-3">
            {ctx && <Toolbars ctx={ctx} files={files} />}
            <div className="flex flex-col gap-3">
              {ctx &&
                files.map((f) => (
                  <FileCard
                    key={`${s.compared!.base.commit}-${s.compared!.target.ref}-${f.path}`}
                    f={f}
                    ctx={ctx}
                    root={scroller}
                  />
                ))}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

export function StatusLetter({ status }: { status: string }) {
  const letter =
    (
      { added: "A", modified: "M", deleted: "D", renamed: "R", copied: "C", type: "T", untracked: "U" } as Record<
        string,
        string
      >
    )[status] || "?";
  return (
    <span
      title={STATUS_WORD[status] || status}
      className={cn(
        "inline-flex size-[18px] shrink-0 items-center justify-center rounded-[4px] border font-code text-[10.5px] font-semibold",
        status === "deleted"
          ? "border-border-strong text-text-3"
          : status === "added" || status === "untracked"
            ? "border-invert bg-invert text-invert-text"
            : "border-border-strong text-text-2",
      )}
    >
      {letter}
    </span>
  );
}

function FileCard({
  f,
  ctx,
  root,
}: {
  f: FileChange;
  ctx: ReviewContext;
  root: React.RefObject<HTMLDivElement | null>;
}) {
  const state = useReview((s) => s.files[f.path]);
  const collapsed = useReview((s) => !!s.collapsed[f.path]);
  const layout = useReview((s) => s.layout);
  const addons = useReviewAddons();
  const el = useRef<HTMLElement>(null);
  // Read the diff when the card first comes near the screen.
  useEffect(() => {
    const node = el.current;
    if (!node || state?.diff || state?.loading || state?.error) return;
    if (typeof IntersectionObserver !== "function") {
      void loadFile(f.path);
      return;
    }
    const io = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          io.disconnect();
          void loadFile(f.path);
        }
      },
      { root: root.current, rootMargin: "600px 0px" },
    );
    io.observe(node);
    return () => io.disconnect();
  }, [f.path, state?.diff, state?.loading, state?.error, root]);
  const whole = !!state?.whole;
  return (
    <section ref={el} data-file={f.path} className="min-w-0 rounded-md border border-border bg-bg">
      <div className="sticky top-[-12px] z-[1] flex min-w-0 items-center gap-2 rounded-t-md border-b border-border bg-bg px-2.5 py-1.5">
        <button
          type="button"
          aria-expanded={!collapsed}
          aria-label={collapsed ? `Show ${f.path}` : `Hide ${f.path}`}
          onClick={() => toggleCollapsed(f.path)}
          className="inline-flex size-6 shrink-0 items-center justify-center rounded-sm text-text-3 hover:bg-surface-2 hover:text-text [&_svg]:size-4"
        >
          {collapsed ? <ChevronRight /> : <ChevronDown />}
        </button>
        <span className="min-w-0 flex-1 truncate font-code text-[12.5px] font-medium" title={f.path}>
          {f.old_path ? (
            <>
              <span className="text-text-3">{f.old_path}</span> → {f.path}
            </>
          ) : (
            f.path
          )}
        </span>
        <Tag>{STATUS_WORD[f.status] || f.status}</Tag>
        <Counts f={f} />
        {addons.map((a) => (a.fileHeader ? <span key={a.id}>{a.fileHeader(f.path, ctx)}</span> : null))}
        {!f.binary && (
          <Tip label={whole ? "Show only the lines around the changes" : "Show the whole file"}>
            <Button
              variant="ghost"
              size="act"
              aria-label={whole ? "Show only the changes" : "Show the whole file"}
              onClick={() => void loadFile(f.path, !whole)}
            >
              {whole ? <FoldVertical /> : <UnfoldVertical />}
            </Button>
          </Tip>
        )}
        <CopyButton value={f.path} what="path" />
      </div>
      {!collapsed && (
        <div className="overflow-hidden rounded-b-md">
          {state?.error ? (
            <p className="m-0 whitespace-pre-wrap px-3 py-2.5 font-code text-[12px]">{state.error}</p>
          ) : state?.diff ? (
            <>
              <DiffView
                diff={state.diff}
                layout={layout}
                ctx={ctx}
                whole={whole}
                onShowAll={() => void loadFile(f.path, true)}
              />
              {addons.map((a) => {
                const node = a.afterFile?.(f.path, ctx);
                return node == null || node === false ? null : <div key={a.id}>{node}</div>;
              })}
            </>
          ) : (
            <p className="m-0 px-3 py-2.5 text-[12.5px] text-text-3">Loading…</p>
          )}
        </div>
      )}
    </section>
  );
}

// The addons' bars above the files, such as the review comments' Send to agent.
export function Toolbars({ ctx, files }: { ctx: ReviewContext; files: FileChange[] }) {
  const addons = useReviewAddons();
  const paths = files.flatMap((f) => (f.old_path ? [f.path, f.old_path] : [f.path]));
  const bars = addons
    .map((a) => ({ id: a.id, node: a.toolbar?.(ctx, paths) }))
    .filter((b) => b.node != null && b.node !== false);
  if (!bars.length) return null;
  return (
    <div className="mb-3 flex flex-col gap-2">
      {bars.map((b) => (
        <div key={b.id}>{b.node}</div>
      ))}
    </div>
  );
}

// A side as it reads inside a sentence.
export const sidePhrase = (ref: string) =>
  ref === WORKTREE ? "the working tree" : ref === INDEX ? "the staged changes" : sideLabel(ref);
