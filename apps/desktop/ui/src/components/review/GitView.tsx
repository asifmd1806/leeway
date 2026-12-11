// The Git view in the side panel, for a workbench that names it (Dev does) (view "review"), laid out like GitLens' sidebar: three sections
// that fold, all shown at once.
//
// * Uncommitted changes: the files changed since the last commit (staged, unstaged and new).
// * Commits: a branch picked from a dropdown (the checked-out one first), its commits newest first. Picking a commit
//   opens it in place and lists the files it changed.
// * Compare branches: two branches picked as From and To, and the files that differ, as a pull request shows them.
//
// Each section reads its own comparison. Clicking a file makes that comparison the one on screen and opens the
// file's diff in a tab of its own; Review all opens every file's diff of that comparison in the main column. The
// panel bar's refresh button reads everything again.

import { ArrowLeftRight, ChevronRight, GitBranch, GitCommitHorizontal, GitCompareArrows, Pencil } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/select";
import { Tip } from "@/components/ui/tip";
import { Reveal } from "@/components/ui/reveal";
import { cn } from "@/lib/cn";
import { ago } from "@/lib/format";
import {
  commitSides,
  openReview,
  readCompare,
  readLog,
  setSides,
  startReview,
  useReview,
  WORKTREE,
  type Commit,
  type Compared,
  type FileChange,
} from "@/store/compare";
import { openDiffTab, useWb } from "@/store/workbench";
import { Counts, StatusLetter } from "./ReviewPage";
import { RefPicker } from "./RefPicker";

interface Sides {
  base: string;
  target: string;
  mergeBase: boolean;
}

interface Read<T> {
  data?: T;
  error?: string;
  loading?: boolean;
}

const UNCOMMITTED: Sides = { base: "HEAD", target: WORKTREE, mergeBase: false };
const PAGE = 50;
const FOLD_KEY = "leeway-git-folded";

// One comparison, read again whenever `tick` changes (the panel's refresh, or a turn of the agent).
function useCompared(folder: string | null, sides: Sides | null, tick: unknown): Read<Compared> {
  const [state, setState] = useState<Read<Compared>>({ loading: true });
  useEffect(() => {
    if (!folder || !sides) return;
    let live = true;
    setState((s) => ({ ...s, loading: true }));
    readCompare(folder, sides.base, sides.target, sides.mergeBase)
      .then((data) => live && setState({ data }))
      .catch((e) => live && setState({ error: String(e) }));
    return () => {
      live = false;
    };
  }, [folder, sides?.base, sides?.target, sides?.mergeBase, tick]);
  return state;
}

export function GitView() {
  const s = useReview();
  const diffOpen = useWb((w) => (w.active?.startsWith("d:") ? w.active.slice(2) : null));
  useEffect(() => {
    if (!s.ready && !s.loading && !s.error) void startReview();
  }, [s.ready, s.loading, s.error]);
  const refs = s.refs;
  const folder = refs ? s.folder : null;
  const tick = s.compared; // the refresh reads the comparison on screen again; the sections follow it
  const current = refs?.current || "HEAD";
  const onScreen = (x: Sides) => s.base === x.base && s.target === x.target && s.mergeBase === x.mergeBase;
  const open = (x: Sides, path: string) => {
    if (!onScreen(x)) setSides(x);
    openDiffTab(path);
  };
  const usable = s.folders.filter((f) => f.root);
  const unc = useCompared(folder, refs?.head ? UNCOMMITTED : null, tick);
  if (s.error && !refs) return <p className="m-3 whitespace-pre-wrap text-[12.5px] text-text-3">{s.error}</p>;
  return (
    <div className="flex h-full min-h-0 flex-col">
      {usable.length > 1 && (
        <div className="border-b border-border px-3 py-2">
          <Select label="Repository" size="sm" value={s.folder || ""} onChange={(v) => void startReview(v)} options={usable.map((f) => ({ value: f.path, label: f.root || f.path }))} />
        </div>
      )}
      <div className="min-h-0 flex-1 overflow-y-auto">
        <Section id="uncommitted" icon={<Pencil />} title="Uncommitted changes" detail={`on ${current}`} count={unc.data?.files.length}>
          <Files read={unc} empty={refs && !refs.head ? "No commits yet." : "Nothing has changed since the last commit."} on={(p) => diffOpen === p && onScreen(UNCOMMITTED)} onPick={(p) => open(UNCOMMITTED, p)} />
        </Section>
        <Commits folder={folder} tick={tick} current={refs?.current || null} isOn={(x, p) => diffOpen === p && onScreen(x)} onPick={open} />
        <CompareBranches folder={folder} tick={tick} isOn={(x, p) => diffOpen === p && onScreen(x)} onPick={open} />
      </div>
      <div className="flex items-center border-t border-border px-2 py-1.5">
        <span className="flex-1" />
        <Button size="sm" variant="ghost" onClick={openReview} title="Every file's diff of the comparison last opened, in the main column">
          <GitCompareArrows />
          Review all
        </Button>
      </div>
    </div>
  );
}

type Pick = (x: Sides, path: string) => void;

// A branch's commits. Picking one opens it in place with the files it changed.
function Commits({ folder, tick, current, isOn, onPick }: { folder: string | null; tick: unknown; current: string | null; isOn: (x: Sides, p: string) => boolean; onPick: Pick }) {
  const refs = useReview((r) => r.refs);
  const [branch, setBranch] = useState<string | null>(null);
  const [log, setLog] = useState<Read<Commit[]>>({ loading: true });
  const [more, setMore] = useState(false);
  const [openCommit, setOpenCommit] = useState<string | null>(null);
  const shown = branch || current || refs?.branches[0]?.name || "HEAD";
  useEffect(() => {
    if (!folder || !refs?.head) return;
    let live = true;
    setLog((l) => ({ ...l, loading: true }));
    readLog(folder, shown, 0, PAGE)
      .then((data) => {
        if (!live) return;
        setLog({ data });
        setMore(data.length === PAGE);
      })
      .catch((e) => live && setLog({ error: String(e) }));
    return () => {
      live = false;
    };
  }, [folder, shown, tick, refs?.head]);
  const loadMore = async () => {
    if (!folder || !log.data) return;
    const next = await readLog(folder, shown, log.data.length, PAGE);
    setLog({ data: [...log.data, ...next] });
    setMore(next.length === PAGE);
  };
  const branches = refs?.branches || [];
  return (
    <Section id="commits" icon={<GitCommitHorizontal />} title="Commits" detail={shown} count={log.data?.length} more={more}>
      {branches.length > 0 && (
        <div className="px-3 pb-1.5 pt-0.5">
          <Select
            label="Branch"
            size="sm"
            value={shown}
            onChange={(b) => {
              setBranch(b);
              setOpenCommit(null);
            }}
            className="w-full"
            options={branches.map((b) => ({
              value: b.name,
              label: (
                <span className="flex items-center gap-1.5">
                  <GitBranch className="size-3.5 shrink-0 text-text-3" />
                  {b.name}
                  {b.name === current && <span className="text-text-3">(checked out)</span>}
                </span>
              ),
              hint: b.subject,
            }))}
          />
        </div>
      )}
      {!refs?.head ? (
        <Note>No commits yet.</Note>
      ) : log.error ? (
        <Note>{log.error}</Note>
      ) : !log.data ? (
        <Note>Reading the history…</Note>
      ) : (
        <div className="pb-1">
          {log.data.map((c) => (
            <CommitRow key={c.commit} c={c} folder={folder} tick={tick} open={openCommit === c.commit} onToggle={() => setOpenCommit(openCommit === c.commit ? null : c.commit)} isOn={isOn} onPick={onPick} />
          ))}
          {more && (
            <button type="button" onClick={() => void loadMore()} className="mx-3 my-1 text-[12px] text-text-2 underline decoration-border-strong underline-offset-2 hover:text-text">
              Show older commits
            </button>
          )}
        </div>
      )}
    </Section>
  );
}

function CommitRow({ c, folder, tick, open, onToggle, isOn, onPick }: { c: Commit; folder: string | null; tick: unknown; open: boolean; onToggle: () => void; isOn: (x: Sides, p: string) => boolean; onPick: Pick }) {
  const sides = commitSides(c);
  const read = useCompared(open ? folder : null, open ? sides : null, tick);
  return (
    <div>
      <button
        type="button"
        aria-expanded={open}
        onClick={onToggle}
        title={`${c.subject}\n${c.short} · ${c.author}`}
        className={cn("flex w-full min-w-0 items-center gap-1.5 py-[5px] pl-3 pr-3 text-left hover:bg-surface-2 [&>svg]:size-3 [&>svg]:shrink-0", open && "bg-surface-2")}
      >
        <ChevronRight className={cn("text-text-3 transition-transform", open && "rotate-90")} />
        <span className="min-w-0 flex-1 truncate text-[12.5px]">{c.subject || "(no message)"}</span>
        <span className="shrink-0 text-[11px] text-text-3">
          <span className="font-code">{c.short}</span> · {ago(c.date)}
        </span>
      </button>
      <Reveal open={open}>
        <div className="pb-1 pl-4">
          <p className="m-0 truncate px-3 pb-0.5 pt-0.5 text-[11.5px] text-text-3">
            By {c.author}, {ago(c.date)}
            {c.parents.length > 1 && ". A merge, shown against its first parent"}
            {!c.parents.length && ". The first commit"}
          </p>
          <Files read={read} empty="This commit changed no files." on={(p) => isOn(sides, p)} onPick={(p) => onPick(sides, p)} />
        </div>
      </Reveal>
    </div>
  );
}

// Two branches, from one to the other, as a pull request shows them.
function CompareBranches({ folder, tick, isOn, onPick }: { folder: string | null; tick: unknown; isOn: (x: Sides, p: string) => boolean; onPick: Pick }) {
  const refs = useReview((r) => r.refs);
  const [sides, setSidesHere] = useState<Sides | null>(null);
  useEffect(() => {
    if (!refs || sides) return;
    const to = refs.current || "HEAD";
    const from = refs.default_base && refs.default_base !== to ? refs.default_base : refs.branches.find((b) => !b.remote && b.name !== to)?.name || to;
    setSidesHere({ base: from, target: to, mergeBase: true });
  }, [refs, sides]);
  const read = useCompared(refs?.head ? folder : null, sides, tick);
  return (
    <Section id="compare" icon={<GitBranch />} title="Compare branches" detail={sides ? `${sides.base} → ${sides.target}` : undefined} count={read.data?.files.length}>
      {sides && (
        <div className="flex items-end gap-1.5 px-3 pb-2 pt-0.5">
          <RefPicker narrow label="From" value={sides.base} refs={refs} onChange={(base) => setSidesHere({ ...sides, base })} />
          <Tip label="Swap from and to">
            <Button variant="ghost" size="icon" aria-label="Swap from and to" disabled={sides.target === WORKTREE} onClick={() => setSidesHere({ ...sides, base: sides.target, target: sides.base })}>
              <ArrowLeftRight />
            </Button>
          </Tip>
          <RefPicker narrow label="To" value={sides.target} refs={refs} local={{ changed: refs?.changed || 0 }} onChange={(target) => setSidesHere({ ...sides, target })} />
        </div>
      )}
      {sides && <Files read={read} empty="Nothing differs between the two." on={(p) => isOn(sides, p)} onPick={(p) => onPick(sides, p)} />}
    </Section>
  );
}

// A section that folds; whether it is folded is kept between launches.
function Section({ id, icon, title, detail, count, more, children }: { id: string; icon: ReactNode; title: string; detail?: string; count?: number; more?: boolean; children: ReactNode }) {
  const [folded, setFolded] = useState<boolean>(() => {
    try {
      return !!JSON.parse(localStorage.getItem(FOLD_KEY) || "{}")[id];
    } catch {
      return false;
    }
  });
  const toggle = () => {
    const next = !folded;
    setFolded(next);
    try {
      const all = JSON.parse(localStorage.getItem(FOLD_KEY) || "{}");
      localStorage.setItem(FOLD_KEY, JSON.stringify({ ...all, [id]: next }));
    } catch {
      // storage full or blocked: the fold just isn't kept
    }
  };
  return (
    <section className="border-b border-border">
      <button
        type="button"
        aria-expanded={!folded}
        onClick={toggle}
        className="flex w-full min-w-0 items-center gap-1.5 px-2 py-2 text-left hover:bg-surface-2 [&_svg]:size-3.5 [&_svg]:shrink-0"
      >
        <ChevronRight className={cn("text-text-3 transition-transform", !folded && "rotate-90")} />
        <span className="text-text-2">{icon}</span>
        <span className="shrink-0 text-[12.5px] font-semibold">{title}</span>
        {detail && <span className="min-w-0 truncate text-[12px] text-text-3">{detail}</span>}
        <span className="flex-1" />
        {!!count && (
          <span className="shrink-0 text-[11.5px] text-text-3">
            {count}
            {more && "+"}
          </span>
        )}
      </button>
      <Reveal open={!folded}>
        <div className="pb-1.5">{children}</div>
      </Reveal>
    </section>
  );
}

function Note({ children }: { children: ReactNode }) {
  return <p className="mx-3 my-1 whitespace-pre-wrap text-[12px] text-text-3">{children}</p>;
}

function Files({ read, empty, on, onPick }: { read: Read<Compared>; empty: string; on: (path: string) => boolean; onPick: (path: string) => void }) {
  const c = read.data;
  if (read.error) return <Note>{read.error}</Note>;
  if (!c) return <Note>{read.loading ? "Reading the repository…" : ""}</Note>;
  if (!c.files.length) return <Note>{empty}</Note>;
  return (
    <div className="px-1.5">
      {c.note && <Note>{c.note}</Note>}
      {c.files.map((f) => (
        <FileRow key={f.path} f={f} on={on(f.path)} onClick={() => onPick(f.path)} />
      ))}
      {c.truncated && <Note>Only the first files are listed.</Note>}
    </div>
  );
}

// A file's name, then its folder in grey, cut from the left when there is no room.
function FileRow({ f, on, onClick }: { f: FileChange; on: boolean; onClick: () => void }) {
  const name = f.path.split("/").pop() || f.path;
  const dir = f.path.slice(0, f.path.length - name.length).replace(/\/$/, "");
  return (
    <button
      type="button"
      onClick={onClick}
      title={f.old_path ? `${f.old_path} → ${f.path}` : f.path}
      className={cn("flex w-full min-w-0 items-center gap-2 rounded-sm py-[5px] pl-6 pr-1.5 text-left hover:bg-surface-2", on && "bg-surface-2", f.status === "deleted" && "text-text-3")}
    >
      <StatusLetter status={f.status} />
      <span className="flex min-w-0 flex-1 items-baseline gap-1.5">
        <span className="shrink-0 font-code text-[12px]">{name}</span>
        {dir && (
          <span className="tail-cut min-w-0 text-[11.5px] text-text-3">
            <bdi>{dir}</bdi>
          </span>
        )}
      </span>
      <Counts f={f} />
    </button>
  );
}
