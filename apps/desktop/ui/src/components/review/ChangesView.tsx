// The Changes view in the side panel (view "review"): Dev's, or the app's own in a project's chat inside a repository.
// Under the panel's tabs, a bar: a button that shows or hides the file list, the comparison (the uncommitted changes,
// all the changes against the base branch, or two sides picked by hand) and three menus: the file list (show it, where
// it sits, go to a file, find in the changes), the diff (fold or open every file, side by side, word wrap, hide
// whitespace) and more (refresh, group files by folder, highlight changed words, the repository). In a narrow panel the
// first two menus fold into the third and the pickers take less room.
//
// Below the bar, the changed files and the diff. A click on a file shows its diff alone; a double click shows every
// file's diff one after another, scrolled to that file. Each file is coloured by its kind of change and shows the
// lines it adds and removes.

import {
  ArrowLeftRight,
  ArrowUpDown,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  Columns2,
  Ellipsis,
  Files,
  FoldVertical,
  ListTree,
  Search,
  UnfoldVertical,
  X,
} from "lucide-react";
import {
  createContext,
  Fragment,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { Button } from "@/components/ui/button";
import {
  Menu,
  MenuCheck,
  MenuContent,
  MenuHeading,
  MenuItem,
  MenuSep,
  MenuSub,
  MenuTrigger,
} from "@/components/ui/menu";
import { CopyButton } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { objectOf, usePersisted, type Kept } from "@/lib/persisted";
import {
  loadAll,
  loadFile,
  selectFile,
  setAllCollapsed,
  setIgnoreWhitespace,
  setLayout,
  setSides,
  startReview,
  toggleCollapsed,
  useReview,
  EMPTY,
  WORKTREE,
  type FileChange,
  type Refs,
} from "@/store/compare";
import {
  discard,
  lineAction,
  lineState,
  loadLines,
  refreshStatus,
  stage,
  redo,
  stageAll,
  together,
  undo,
  undoLabel,
  toggleLine,
  unstage,
  unstageAll,
  useGit,
  type Staged,
} from "@/store/git";
import type { DiffLine, Hunk } from "@/store/compare";
import { closeCommit, setAll, useHistory } from "@/store/history";
import { UnderwayBar } from "./Branches";
import { CommitHead, HistoryList } from "./History";
import { CommitBox, StageBox, StageMenu, toggleStaged } from "./Commit";
import type { ReviewContext } from "./addons";
import { useReviewAddons } from "./addons";
import { DiffView } from "./DiffView";
import { RefPicker } from "./RefPicker";
import { STATUS_WORD, Toolbars, useReviewContext } from "./ReviewPage";

type Mode = "uncommitted" | "base" | "compare" | "history";
type ListPos = "left" | "right" | "auto";

interface Prefs {
  showFiles: boolean;
  listPos: ListPos;
  wrap: boolean;
  group: boolean;
  words: boolean;
}

const DEFAULTS: Prefs = { showFiles: true, listPos: "auto", wrap: true, group: true, words: true };
const PREFS: Kept<Prefs> = { key: "leeway-changes-view", fallback: DEFAULTS, read: objectOf(DEFAULTS) };
// With the file list on Automatic, it sits beside the diff when the view is at least this wide, and above it otherwise.
const BESIDE_MIN = 600;
// Below this width the bar's menus fold into one and the pickers show short labels, so they keep room to be read.
const TIGHT_MAX = 340;

function usePrefs(): [Prefs, (p: Partial<Prefs>) => void] {
  const [prefs, setPrefs] = usePersisted(PREFS);
  return [prefs, (p: Partial<Prefs>) => setPrefs((cur) => ({ ...cur, ...p }))];
}

// Which of the three comparisons the sides on screen are.
function modeOf(base: string, target: string, mergeBase: boolean, refs: Refs | null): Mode {
  if (target === WORKTREE && (base === "HEAD" || base === EMPTY) && !mergeBase) return "uncommitted";
  if (target === WORKTREE && mergeBase && refs?.default_base && base === refs.default_base) return "base";
  return "compare";
}

// The kind of change a file has, as the class that colours it.
export function changeClass(status: string): string {
  if (status === "added" || status === "untracked") return "change-add";
  if (status === "deleted") return "change-del";
  if (status === "renamed" || status === "copied") return "change-ren";
  return "change-mod";
}

const LETTER: Record<string, string> = {
  added: "A",
  modified: "M",
  deleted: "D",
  renamed: "R",
  copied: "C",
  type: "T",
  untracked: "U",
};

function Kind({ status }: { status: string }) {
  return (
    <span
      title={STATUS_WORD[status] || status}
      className={cn("w-3 shrink-0 text-center font-code text-[11px] font-semibold", changeClass(status))}
    >
      {LETTER[status] || "?"}
    </span>
  );
}

function Counts({ f }: { f: Pick<FileChange, "additions" | "deletions" | "binary"> }) {
  if (f.binary) return <span className="shrink-0 text-[11px] text-text-3">binary</span>;
  return (
    <span className="shrink-0 whitespace-nowrap font-code text-[11px] font-semibold">
      {f.additions != null && f.additions > 0 && <span className="change-plus">+{f.additions}</span>}
      {f.deletions != null && f.deletions > 0 && <span className="change-minus ml-1">−{f.deletions}</span>}
    </span>
  );
}

// Set around the diffs while they show the uncommitted changes, so each changed line can be staged on its own.
const Staging = createContext(false);

const fullPath = (f: FileChange) => (f.old_path ? `${f.old_path} → ${f.path}` : f.path);
const baseName = (p: string) => p.split("/").pop() || p;
const dirName = (p: string) => p.slice(0, p.length - baseName(p).length).replace(/\/$/, "");

// Letters of `q` in order somewhere in `text`, for Go to file.
function fuzzy(text: string, q: string): boolean {
  const t = text.toLowerCase();
  let i = 0;
  for (const c of q.toLowerCase()) {
    i = t.indexOf(c, i);
    if (i < 0) return false;
    i++;
  }
  return true;
}

let lastMode: Mode | null = null;
let lastCompare: { base: string; target: string } | null = null;

export function ChangesView() {
  const s = useReview();
  const [prefs, setPrefs] = usePrefs();
  const refs = s.refs;
  const [mode, setModeState] = useState<Mode>(() => lastMode || modeOf(s.base, s.target, s.mergeBase, refs));
  const [view, setView] = useState<"one" | "all">("one");
  const [going, setGoing] = useState(false);
  // Set by a menu item that opens a search box (to the box's label), so the closing menu puts the focus in that box
  // and not back on the menu's button.
  const focusNext = useRef<string | null>(null);
  const leaveFocus = (e: Event) => {
    const label = focusNext.current;
    focusNext.current = null;
    if (!label) return;
    e.preventDefault();
    requestAnimationFrame(() => box.current?.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)?.focus());
  };
  const [filter, setFilter] = useState("");
  const [finding, setFinding] = useState(false);
  const [query, setQuery] = useState("");
  const [find, setFind] = useState("");
  const [folded, setFolded] = useState<Set<string>>(new Set());
  const box = useRef<HTMLDivElement>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const [wide, setWide] = useState(false);
  const [tight, setTight] = useState(false);

  useEffect(() => {
    if (!s.ready && !s.loading && !s.error) void startReview();
  }, [s.ready, s.loading, s.error]);

  // Another view (the review page, a workbench list) may have changed the sides; follow them unless they are still
  // the ones this view picked.
  useEffect(() => {
    if (!refs) return;
    const m = modeOf(s.base, s.target, s.mergeBase, refs);
    if (m !== mode && mode !== "history" && !(mode === "compare" && m !== "uncommitted")) setModeState(m);
  }, [s.base, s.target, s.mergeBase, refs]); // eslint-disable-line react-hooks/exhaustive-deps

  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const measure = () => {
      setWide(el.clientWidth >= BESIDE_MIN);
      setTight(el.clientWidth < TIGHT_MAX);
    };
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    measure();
    return () => ro.disconnect();
  }, []);

  // Find in changes: read every file's diff, then mark the lines that hold the text.
  useEffect(() => {
    const t = setTimeout(() => setFind(query.trim()), 200);
    return () => clearTimeout(t);
  }, [query]);
  useEffect(() => {
    if (!find) return;
    setView("all");
    void loadAll();
  }, [find, s.compared]);

  const setMode = (m: Mode) => {
    lastMode = m;
    setModeState(m);
    closeCommit();
    if (m === "history") return;
    if (m === "uncommitted") setSides({ base: refs?.head ? "HEAD" : EMPTY, target: WORKTREE, mergeBase: false });
    else if (m === "base" && refs?.default_base)
      setSides({ base: refs.default_base, target: WORKTREE, mergeBase: true });
    else if (m === "compare") {
      const to = refs?.current || "HEAD";
      const from =
        refs?.default_base && refs.default_base !== to
          ? refs.default_base
          : refs?.branches.find((b) => !b.remote && b.name !== to)?.name || to;
      const sides = lastCompare || { base: from, target: to };
      setSides({ ...sides, mergeBase: true });
    }
  };
  const pickSide = (side: { base?: string; target?: string }) => {
    lastCompare = { base: side.base ?? s.base, target: side.target ?? s.target };
    setSides({ ...lastCompare, mergeBase: true });
  };

  const files = s.compared?.files || [];
  // With the uncommitted changes, each file shows how much of it is staged, and the commit box sits under the list.
  const working = mode === "uncommitted" && s.target === WORKTREE;
  const git = useGit((g) => g.status);
  const undoable = useGit((g) => g.done[g.done.length - 1]);
  const redoable = useGit((g) => g.undone[g.undone.length - 1]);
  useEffect(() => {
    if (working && s.compared) void refreshStatus();
  }, [working, s.compared]);
  const stagedOf = (path: string): Staged | undefined => {
    if (!working || !git) return undefined;
    const e = git.files.find((x) => x.path === path);
    return e ? e.staged : "none";
  };
  const stagedCount = working && git ? git.files.filter((e) => e.staged !== "none").length : 0;
  const lowFind = find.toLowerCase();
  const matched = useMemo(() => {
    if (!lowFind) return null;
    const hit = new Set<string>();
    for (const f of files) {
      const d = s.files[f.path]?.diff;
      if (d?.hunks.some((h) => h.lines.some((l) => l.text.toLowerCase().includes(lowFind)))) hit.add(f.path);
    }
    return hit;
  }, [files, s.files, lowFind]);
  const listed = files.filter((f) => (!filter || fuzzy(f.path, filter)) && (!matched || matched.has(f.path)));
  const current = files.find((f) => f.path === s.selected) || files[0];

  const openOne = (path: string) => {
    selectFile(path);
    setView("one");
  };
  // With the uncommitted changes: j and k move between files, s and u stage and unstage the file, x discards it and
  // c goes to the commit message.
  const onKey = (e: React.KeyboardEvent) => {
    if ((e.target as HTMLElement).closest("input, textarea, select, [contenteditable='true']")) return;
    // Undo and redo what was done to the branches, in any of the view's comparisons.
    const mod = e.metaKey || e.ctrlKey;
    if (mod && !e.altKey && (e.key.toLowerCase() === "z" || e.key.toLowerCase() === "y")) {
      e.preventDefault();
      void (e.key.toLowerCase() === "y" || e.shiftKey ? redo() : undo());
      return;
    }
    if (!working || !git || mod || e.altKey) return;
    const at = listed.findIndex((f) => f.path === current?.path);
    const path = current?.path;
    const keys: Record<string, () => void> = {
      j: () => listed[at + 1] && openOne(listed[at + 1].path),
      k: () => at > 0 && openOne(listed[at - 1].path),
      s: () => path && void stage([path]),
      u: () => path && void unstage([path]),
      x: () => path && void discard([path]),
      c: () => box.current?.querySelector<HTMLTextAreaElement>('textarea[aria-label="Commit message"]')?.focus(),
    };
    const act = keys[e.key];
    if (!act) return;
    e.preventDefault();
    act();
  };
  const openAll = (path: string) => {
    selectFile(path);
    setView("all");
    requestAnimationFrame(() =>
      scroller.current?.querySelector(`[data-file="${CSS.escape(path)}"]`)?.scrollIntoView({ block: "start" }),
    );
  };
  const folders = (paths: string[]) => {
    const out = new Set<string>();
    for (const p of paths) {
      const parts = p.split("/");
      for (let i = 1; i < parts.length; i++) out.add(parts.slice(0, i).join("/"));
    }
    return out;
  };
  const collapseAll = () => {
    setAllCollapsed(
      files.map((f) => f.path),
      true,
    );
    setFolded(folders(files.map((f) => f.path)));
  };
  const expandAll = () => {
    setAllCollapsed([], false);
    setFolded(new Set());
  };
  const goToFile = () => {
    setPrefs({ showFiles: true });
    setGoing(true);
  };

  // The commits the From and To pickers offer: the history of the branch being compared, or else of the checked-out one.
  const histRev = refs?.branches.some((b) => b.name === s.target) ? s.target : refs?.current || "HEAD";
  const history = s.folder && refs?.head ? { folder: s.folder, rev: histRev } : undefined;
  const pos: "left" | "right" | "top" = prefs.listPos === "auto" ? (wide ? "left" : "top") : prefs.listPos;
  const usable = s.folders.filter((f) => f.root);
  const baseName_ = refs?.default_base || "main";
  const ctx = useReviewContext();
  const hist = useHistory();
  const browsing = mode === "history" && !hist.open;

  if (s.error && !refs) return <p className="m-3 whitespace-pre-wrap text-[12.5px] text-text-3">{s.error}</p>;

  const list = prefs.showFiles && (
    <FileList
      files={listed}
      total={files.length}
      compared={s.compared}
      group={prefs.group}
      folded={folded}
      onFold={(d) => setFolded((f) => (f.has(d) ? new Set([...f].filter((x) => x !== d)) : new Set([...f, d])))}
      on={(p) => (view === "one" ? current?.path === p : s.selected === p)}
      onOne={openOne}
      onAll={openAll}
      going={going}
      filter={filter}
      setFilter={setFilter}
      onGoDone={() => {
        setGoing(false);
        setFilter("");
      }}
      stagedOf={working && git ? stagedOf : undefined}
      footer={working && git ? <CommitBox staged={stagedCount} /> : undefined}
      className={cn(
        pos === "top" ? "max-h-[38%] border-b" : "w-[clamp(170px,34%,280px)]",
        pos === "left" && "border-r",
        pos === "right" && "order-2 border-l",
      )}
    />
  );

  // The bar's three menus. Below TIGHT_MAX the first two become submenus of the third, so the picker has room.
  const fileListItems = (
    <>
      <MenuCheck checked={prefs.showFiles} onSelect={() => setPrefs({ showFiles: !prefs.showFiles })}>
        Show files
      </MenuCheck>
      <MenuSub label="File list position">
        {(["left", "right", "auto"] as ListPos[]).map((p) => (
          <MenuCheck key={p} checked={prefs.listPos === p} onSelect={() => setPrefs({ listPos: p, showFiles: true })}>
            {p === "auto" ? "Automatic" : p === "left" ? "Left" : "Right"}
          </MenuCheck>
        ))}
      </MenuSub>
      <MenuSep />
      <MenuItem
        onSelect={() => {
          focusNext.current = "Go to file";
          goToFile();
        }}
      >
        Go to file…
      </MenuItem>
      <MenuItem
        onSelect={() => {
          focusNext.current = "Find in changes";
          setFinding(true);
        }}
      >
        Find in changes…
      </MenuItem>
    </>
  );
  const diffItems = (
    <>
      <MenuItem onSelect={collapseAll}>
        <FoldVertical />
        Collapse all files
      </MenuItem>
      <MenuItem onSelect={expandAll}>
        <UnfoldVertical />
        Expand all files
      </MenuItem>
      <MenuSep />
      <MenuCheck checked={s.layout === "split"} onSelect={() => setLayout(s.layout === "split" ? "unified" : "split")}>
        Side by side
      </MenuCheck>
      <MenuCheck checked={prefs.wrap} onSelect={() => setPrefs({ wrap: !prefs.wrap })}>
        Word wrap
      </MenuCheck>
      <MenuCheck checked={s.ignoreWhitespace} onSelect={() => setIgnoreWhitespace(!s.ignoreWhitespace)}>
        Hide whitespace
      </MenuCheck>
    </>
  );
  const moreItems = (
    <>
      <MenuItem onSelect={() => void startReview(s.folder || undefined)}>Refresh</MenuItem>
      {(undoable || redoable) && (
        <>
          <MenuItem disabled={!undoable} onSelect={() => void undo()}>
            {undoable ? `Undo ${undoLabel(undoable)}` : "Undo"}
          </MenuItem>
          <MenuItem disabled={!redoable} onSelect={() => void redo()}>
            {redoable ? `Redo ${undoLabel(redoable)}` : "Redo"}
          </MenuItem>
        </>
      )}
      {mode === "history" && (
        <MenuCheck checked={hist.all} onSelect={() => setAll(!hist.all)}>
          All branches
        </MenuCheck>
      )}
      <MenuSep />
      <MenuCheck checked={prefs.group} onSelect={() => setPrefs({ group: !prefs.group })}>
        Group files by folder
      </MenuCheck>
      <MenuCheck checked={prefs.words} onSelect={() => setPrefs({ words: !prefs.words })}>
        Highlight changed words
      </MenuCheck>
      {usable.length > 1 && (
        <>
          <MenuSep />
          <MenuHeading>Repository</MenuHeading>
          {usable.map((f) => (
            <MenuCheck key={f.path} checked={s.folder === f.path} onSelect={() => void startReview(f.path)}>
              {f.root || f.path}
            </MenuCheck>
          ))}
        </>
      )}
    </>
  );

  return (
    <div ref={box} onKeyDown={onKey} className="flex h-full min-h-0 flex-col bg-bg">
      <div className="flex h-10 shrink-0 items-center gap-1 border-b border-border px-1.5">
        <Tip label={prefs.showFiles ? "Hide files" : "Show files"}>
          <Button
            variant="ghost"
            size="icon"
            aria-label={prefs.showFiles ? "Hide files" : "Show files"}
            aria-pressed={prefs.showFiles}
            onClick={() => setPrefs({ showFiles: !prefs.showFiles })}
            className={cn(prefs.showFiles && "text-text")}
          >
            <Files />
          </Button>
        </Tip>
        <Select
          label="Changes to show"
          size="sm"
          value={mode}
          onChange={setMode}
          className="mr-auto h-[28px] min-w-0 max-w-[240px] flex-1"
          options={[
            {
              value: "uncommitted",
              label: "Uncommitted changes",
              short: tight ? "Uncommitted" : undefined,
            },
            {
              value: "base",
              label: `All changes vs ${baseName_}`,
              short: tight ? `vs ${baseName_}` : undefined,
              disabled: !refs?.default_base,
            },
            { value: "compare", label: "Compare…", short: tight ? "Compare" : undefined },
            { value: "history", label: "History", disabled: !!refs && !refs.head },
          ]}
        />
        {tight ? (
          <Menu>
            <Tip label="More settings">
              <MenuTrigger asChild>
                <Button variant="ghost" size="icon" aria-label="More settings">
                  <Ellipsis />
                </Button>
              </MenuTrigger>
            </Tip>
            <MenuContent onCloseAutoFocus={leaveFocus}>
              <MenuSub label="File list">{fileListItems}</MenuSub>
              <MenuSub label="Diff view">{diffItems}</MenuSub>
              <MenuSep />
              {moreItems}
            </MenuContent>
          </Menu>
        ) : (
          <>
            <Menu>
              <Tip label="File list">
                <MenuTrigger asChild>
                  <Button variant="ghost" size="icon" aria-label="File list">
                    <ListTree />
                  </Button>
                </MenuTrigger>
              </Tip>
              <MenuContent onCloseAutoFocus={leaveFocus}>{fileListItems}</MenuContent>
            </Menu>
            <Menu>
              <Tip label="Diff view">
                <MenuTrigger asChild>
                  <Button variant="ghost" size="icon" aria-label="Diff view">
                    <Columns2 />
                  </Button>
                </MenuTrigger>
              </Tip>
              <MenuContent>{diffItems}</MenuContent>
            </Menu>
            <Menu>
              <Tip label="More settings">
                <MenuTrigger asChild>
                  <Button variant="ghost" size="icon" aria-label="More settings">
                    <Ellipsis />
                  </Button>
                </MenuTrigger>
              </Tip>
              <MenuContent>{moreItems}</MenuContent>
            </Menu>
          </>
        )}
      </div>
      {mode === "compare" && refs && (
        <div
          className={cn(
            "shrink-0 gap-1 border-b border-border px-2 pb-2 pt-1.5",
            tight ? "grid grid-cols-[minmax(0,1fr)_auto] items-center" : "flex items-end",
          )}
        >
          <RefPicker
            narrow
            inline={tight}
            label="From"
            value={s.base}
            refs={refs}
            history={history}
            onChange={(base) => pickSide({ base })}
          />
          <Tip label="Swap">
            <Button
              variant="ghost"
              size="icon"
              aria-label="Swap from and to"
              disabled={s.target === WORKTREE}
              onClick={() => pickSide({ base: s.target, target: s.base })}
              className={cn(tight && "row-span-2")}
            >
              {tight ? <ArrowUpDown /> : <ArrowLeftRight />}
            </Button>
          </Tip>
          <RefPicker
            narrow
            inline={tight}
            label="To"
            value={s.target}
            refs={refs}
            history={history}
            local={{ changed: refs.changed || 0 }}
            onChange={(target) => pickSide({ target })}
          />
        </div>
      )}
      {finding && (
        <FindBar
          query={query}
          setQuery={setQuery}
          scroller={scroller}
          busy={!!find && files.some((f) => !f.binary && !s.files[f.path]?.diff && !s.files[f.path]?.error)}
          files={matched?.size}
          onClose={() => {
            setFinding(false);
            setQuery("");
            setFind("");
          }}
        />
      )}
      {working && <UnderwayBar />}
      {mode === "history" && hist.open && <CommitHead />}
      {s.compared?.note && (
        <p className="m-0 shrink-0 border-b border-border px-3 py-1.5 text-[12px] text-text-3">{s.compared.note}</p>
      )}
      <div className={cn("flex min-h-0 flex-1", pos === "top" ? "flex-col" : "flex-row")}>
        {browsing ? (
          <HistoryList />
        ) : s.error ? (
          <Note>{s.error}</Note>
        ) : !s.compared ? (
          <Note>{s.loading ? "Reading the repository…" : ""}</Note>
        ) : !files.length ? (
          <Note>{mode === "compare" ? "Nothing differs." : "No changes."}</Note>
        ) : (
          <>
            {list}
            <div ref={scroller} className="min-h-0 min-w-0 flex-1 overflow-auto">
              <Staging.Provider value={working && !!git}>
                {ctx &&
                  (view === "one" && current && !find ? (
                    <OneFile f={current} ctx={ctx} wrap={prefs.wrap} words={prefs.words} />
                  ) : (
                    <AllFiles
                      files={matched ? files.filter((f) => matched.has(f.path)) : files}
                      ctx={ctx}
                      wrap={prefs.wrap}
                      words={prefs.words}
                      find={find}
                      root={scroller}
                    />
                  ))}
              </Staging.Provider>
            </div>
          </>
        )}
      </div>
    </div>
  );
}

const Note = ({ children }: { children: ReactNode }) => (
  <p className="m-0 px-3 py-2.5 text-[12.5px] text-text-3">{children}</p>
);

// ---- the file list -----------------------------------------------------------------------------------------------

interface Folder {
  name: string; // one folder, or a chain of folders with nothing else in them ("src/lib")
  path: string;
  folders: Folder[];
  files: FileChange[];
}

// The files as a tree of folders, each chain of folders that holds only one folder shown as one row.
function tree(files: FileChange[]): Folder {
  const root: Folder = { name: "", path: "", folders: [], files: [] };
  for (const f of files) {
    const parts = f.path.split("/");
    let node = root;
    for (let i = 0; i < parts.length - 1; i++) {
      const path = parts.slice(0, i + 1).join("/");
      let next = node.folders.find((d) => d.path === path);
      if (!next) {
        next = { name: parts[i], path, folders: [], files: [] };
        node.folders.push(next);
      }
      node = next;
    }
    node.files.push(f);
  }
  const squash = (d: Folder): Folder => {
    let cur = d;
    while (cur !== root && cur.folders.length === 1 && !cur.files.length) {
      const only = cur.folders[0];
      cur = { ...only, name: `${cur.name}/${only.name}` };
    }
    return { ...cur, folders: cur.folders.map(squash) };
  };
  return squash(root);
}

function FileList({
  files,
  total,
  compared,
  group,
  folded,
  onFold,
  on,
  onOne,
  onAll,
  going,
  filter,
  setFilter,
  onGoDone,
  stagedOf,
  footer,
  className,
}: {
  files: FileChange[];
  total: number;
  compared: { additions: number; deletions: number; truncated: boolean } | null;
  group: boolean;
  folded: Set<string>;
  onFold: (dir: string) => void;
  on: (path: string) => boolean;
  onOne: (path: string) => void;
  onAll: (path: string) => void;
  going: boolean;
  filter: string;
  setFilter: (v: string) => void;
  onGoDone: () => void;
  stagedOf?: (path: string) => Staged | undefined;
  footer?: ReactNode;
  className?: string;
}) {
  const row = (f: FileChange, depth: number) => {
    const r = (
      <FileRow
        key={f.path}
        f={f}
        depth={depth}
        flat={!group}
        on={on(f.path)}
        onClick={() => onOne(f.path)}
        onDoubleClick={() => onAll(f.path)}
        staged={stagedOf?.(f.path)}
      />
    );
    const st = stagedOf?.(f.path);
    return st ? (
      <StageMenu key={f.path} paths={[f.path]} state={st}>
        {r}
      </StageMenu>
    ) : (
      r
    );
  };
  const filesUnder = (d: Folder): string[] => [...d.files.map((f) => f.path), ...d.folders.flatMap(filesUnder)];
  const folder = (d: Folder, depth: number): ReactNode => {
    const paths = stagedOf ? filesUnder(d) : [];
    const st = stagedOf ? together(paths.map(stagedOf)) : undefined;
    const head = (
      <div
        style={{ paddingLeft: 6 + depth * 12 }}
        className="flex w-full min-w-0 items-center gap-1 pr-2 text-[12px] text-text-2 hover:bg-surface-2"
      >
        <button
          type="button"
          aria-expanded={!folded.has(d.path)}
          onClick={() => onFold(d.path)}
          title={d.path}
          className="flex min-w-0 flex-1 items-center gap-1 py-[3px] text-left [&_svg]:size-3 [&_svg]:shrink-0"
        >
          <ChevronRight className={cn("text-text-3 transition-transform", !folded.has(d.path) && "rotate-90")} />
          <span className="truncate">{d.name}</span>
        </button>
        {st && <StageBox state={st} label={`Stage ${d.path}`} onToggle={() => toggleStaged(paths, st)} />}
      </div>
    );
    return (
      <Fragment key={d.path}>
        {st ? (
          <StageMenu paths={paths} state={st}>
            {head}
          </StageMenu>
        ) : (
          head
        )}
        {!folded.has(d.path) && (
          <>
            {d.folders.map((x) => folder(x, depth + 1))}
            {d.files.map((f) => row(f, depth + 1))}
          </>
        )}
      </Fragment>
    );
  };
  const all = stagedOf ? together(files.map((f) => stagedOf(f.path))) : undefined;
  const t = group ? tree(files) : null;
  return (
    <nav aria-label="Changed files" className={cn("flex min-h-0 shrink-0 flex-col border-border bg-side", className)}>
      {going ? (
        <div className="flex shrink-0 items-center gap-1 border-b border-border px-2 py-1">
          <Search className="size-3.5 shrink-0 text-text-3" />
          <input
            autoFocus
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") onGoDone();
              if (e.key === "Enter" && files[0]) {
                onOne(files[0].path);
                onGoDone();
              }
            }}
            placeholder="Go to file"
            aria-label="Go to file"
            className="min-w-0 flex-1 bg-transparent py-0.5 text-[12.5px] outline-none placeholder:text-text-3"
          />
          <button
            type="button"
            aria-label="Close"
            onClick={onGoDone}
            className="text-text-3 hover:text-text [&_svg]:size-3.5"
          >
            <X />
          </button>
        </div>
      ) : (
        <div className="flex shrink-0 items-center gap-2 px-2.5 pb-1 pt-1.5 text-[11.5px] text-text-3">
          {all && (
            <StageBox
              state={all}
              label="Stage all files"
              onToggle={() => void (all === "all" ? unstageAll() : stageAll())}
            />
          )}
          <span className="flex-1">
            {total} file{total === 1 ? "" : "s"}
            {compared?.truncated && "+"}
          </span>
          {compared && <Counts f={{ additions: compared.additions, deletions: compared.deletions, binary: false }} />}
        </div>
      )}
      <div className="min-h-0 flex-1 overflow-y-auto pb-1.5">
        {!files.length ? (
          <Note>No files match.</Note>
        ) : t ? (
          [...t.folders.map((d) => folder(d, 0)), ...t.files.map((f) => row(f, 0))]
        ) : (
          files.map((f) => row(f, 0))
        )}
      </div>
      {footer}
    </nav>
  );
}

function FileRow({
  f,
  depth,
  flat,
  on,
  onClick,
  onDoubleClick,
  staged,
  ...rest
}: {
  f: FileChange;
  depth: number;
  flat: boolean;
  on: boolean;
  onClick: () => void;
  onDoubleClick: () => void;
  staged?: Staged;
}) {
  const name = baseName(f.path);
  const dir = dirName(f.path);
  const conflicted = useGit((g) => !!staged && !!g.status?.files.find((e) => e.path === f.path)?.conflicted);
  const pad = 8 + depth * 12 + (flat ? 0 : 4);
  const body = (
    <>
      <Kind status={f.status} />
      <span className="flex min-w-0 flex-1 items-baseline gap-1.5">
        <span
          className={cn(
            "shrink-0 truncate font-code text-[12px]",
            changeClass(f.status),
            f.status === "deleted" && "line-through decoration-1",
            on && "font-semibold",
          )}
        >
          {name}
        </span>
        {conflicted && <span className="shrink-0 text-[11px] font-semibold text-text-2">conflict</span>}
        {flat && dir && (
          <span className="tail-cut min-w-0 text-[11px] text-text-3">
            <bdi>{dir}</bdi>
          </span>
        )}
      </span>
      <Counts f={f} />
    </>
  );
  const press = { onClick, onDoubleClick, title: fullPath(f), "aria-current": on || undefined } as const;
  if (!staged)
    return (
      <button
        {...rest}
        {...press}
        type="button"
        style={{ paddingLeft: pad }}
        className={cn(
          "flex w-full min-w-0 items-center gap-1.5 py-[4px] pr-2 text-left hover:bg-surface-2",
          on && "bg-surface-2",
        )}
      >
        {body}
      </button>
    );
  // With staging, the row holds two controls: the file, and the box that stages it.
  return (
    <div
      {...rest}
      style={{ paddingLeft: pad }}
      className={cn("flex w-full min-w-0 items-center gap-1.5 pr-2 hover:bg-surface-2", on && "bg-surface-2")}
    >
      <button {...press} type="button" className="flex min-w-0 flex-1 items-center gap-1.5 py-[4px] text-left">
        {body}
      </button>
      <StageBox state={staged} label={`Stage ${f.path}`} onToggle={() => toggleStaged([f.path], staged)} />
    </div>
  );
}

// ---- the diffs ---------------------------------------------------------------------------------------------------

function FileHead({ f, whole, children }: { f: FileChange; whole: boolean; children?: ReactNode }) {
  return (
    <div className="flex min-w-0 items-center gap-1.5 border-b border-border bg-bg px-2 py-1.5">
      {children}
      <Kind status={f.status} />
      <span className="min-w-0 flex-1 truncate font-code text-[12px] font-medium" title={fullPath(f)}>
        {f.old_path ? (
          <>
            <span className="text-text-3">{f.old_path}</span> → {f.path}
          </>
        ) : (
          f.path
        )}
      </span>
      <Counts f={f} />
      {!f.binary && (
        <Tip label={whole ? "Show only the changes" : "Show the whole file"}>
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
  );
}

function Body({
  f,
  ctx,
  wrap,
  words,
  find,
}: {
  f: FileChange;
  ctx: ReviewContext;
  wrap: boolean;
  words: boolean;
  find?: string;
}) {
  const state = useReview((s) => s.files[f.path]);
  const layout = useReview((s) => s.layout);
  const addons = useReviewAddons();
  const staging = useContext(Staging);
  const g = useGit();
  // A file with a conflict is staged whole once it's settled, never line by line.
  const lines = staging && !g.status?.files.find((e) => e.path === f.path)?.conflicted;
  useEffect(() => {
    if (lines) void loadLines(f);
  }, [lines, f, g.status]);
  const stageHooks = useMemo(() => {
    if (!lines || !state?.diff) return undefined;
    const all = state.diff.hunks.flatMap((h) => h.lines).filter((l) => l.kind !== "context");
    return {
      state: (l: DiffLine) => lineState(f.path, l, g),
      toggle: (l: DiffLine, range: boolean) => toggleLine(f, l, range, all),
      hunk: (h: Hunk) => <HunkActions f={f} h={h} g={g} />,
    };
  }, [lines, state?.diff, f, g]);
  if (state?.error) return <p className="m-0 whitespace-pre-wrap px-3 py-2.5 font-code text-[12px]">{state.error}</p>;
  if (!state?.diff) return <Note>Loading…</Note>;
  return (
    <>
      <DiffView
        diff={state.diff}
        layout={layout}
        ctx={ctx}
        whole={!!state.whole}
        onShowAll={() => void loadFile(f.path, true)}
        nowrap={!wrap}
        words={words}
        find={find}
        stage={stageHooks}
      />
      {addons.map((a) => {
        const node = a.afterFile?.(f.path, ctx);
        return node == null || node === false ? null : <div key={a.id}>{node}</div>;
      })}
    </>
  );
}

// What can be done to a whole hunk of the uncommitted changes: stage or unstage its lines, or throw away its unstaged
// ones.
function HunkActions({ f, h, g }: { f: FileChange; h: Hunk; g: ReturnType<typeof useGit.getState> }) {
  const changed = h.lines.filter((l) => l.kind !== "context");
  const states = changed.map((l) => lineState(f.path, l, g));
  if (states.some((s) => s === null)) return null;
  const unstaged = changed.filter((_, i) => states[i] === "unstaged");
  const link = "underline decoration-border-strong underline-offset-2 hover:text-text disabled:opacity-40";
  const busy = !!g.busy;
  const untracked = !!g.status?.files.find((e) => e.path === f.path)?.untracked;
  return (
    <>
      {unstaged.length > 0 && (
        <button type="button" disabled={busy} className={link} onClick={() => void lineAction(f, "stage", changed)}>
          Stage hunk
        </button>
      )}
      {unstaged.length < changed.length && (
        <button type="button" disabled={busy} className={link} onClick={() => void lineAction(f, "unstage", changed)}>
          Unstage hunk
        </button>
      )}
      {unstaged.length > 0 && !untracked && (
        <button type="button" disabled={busy} className={link} onClick={() => void lineAction(f, "discard", unstaged)}>
          Discard
        </button>
      )}
    </>
  );
}

function OneFile({ f, ctx, wrap, words }: { f: FileChange; ctx: ReviewContext; wrap: boolean; words: boolean }) {
  const state = useReview((s) => s.files[f.path]);
  useEffect(() => {
    if (!state?.diff && !state?.loading && !state?.error) void loadFile(f.path);
  }, [f.path, state?.diff, state?.loading, state?.error]);
  return (
    <div className="flex min-w-0 flex-col">
      <div className="sticky top-0 z-[1]">
        <FileHead f={f} whole={!!state?.whole} />
      </div>
      <div className="px-2 pt-2 empty:hidden">
        <Toolbars ctx={ctx} files={[f]} />
      </div>
      <Body f={f} ctx={ctx} wrap={wrap} words={words} />
    </div>
  );
}

function AllFiles({
  files,
  ctx,
  wrap,
  words,
  find,
  root,
}: {
  files: FileChange[];
  ctx: ReviewContext;
  wrap: boolean;
  words: boolean;
  find: string;
  root: React.RefObject<HTMLDivElement | null>;
}) {
  return (
    <div className="flex min-w-0 flex-col gap-2 p-2 pb-8">
      <div className="empty:hidden">
        <Toolbars ctx={ctx} files={files} />
      </div>
      {!files.length && <Note>No changes hold that text.</Note>}
      {files.map((f) => (
        <Card key={f.path} f={f} ctx={ctx} wrap={wrap} words={words} find={find} root={root} />
      ))}
    </div>
  );
}

function Card({
  f,
  ctx,
  wrap,
  words,
  find,
  root,
}: {
  f: FileChange;
  ctx: ReviewContext;
  wrap: boolean;
  words: boolean;
  find: string;
  root: React.RefObject<HTMLDivElement | null>;
}) {
  const state = useReview((s) => s.files[f.path]);
  const collapsed = useReview((s) => !!s.collapsed[f.path]);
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
  return (
    <section ref={el} data-file={f.path} className="min-w-0 rounded-md border border-border bg-bg">
      <div className="sticky top-[-8px] z-[1] overflow-hidden rounded-t-md">
        <FileHead f={f} whole={!!state?.whole}>
          <button
            type="button"
            aria-expanded={!collapsed}
            aria-label={collapsed ? `Show ${f.path}` : `Hide ${f.path}`}
            onClick={() => toggleCollapsed(f.path)}
            className="inline-flex size-5 shrink-0 items-center justify-center rounded-sm text-text-3 hover:bg-surface-2 hover:text-text [&_svg]:size-3.5"
          >
            {collapsed ? <ChevronRight /> : <ChevronDown />}
          </button>
        </FileHead>
      </div>
      {!collapsed && (
        <div className="overflow-hidden rounded-b-md">
          <Body f={f} ctx={ctx} wrap={wrap} words={words} find={find} />
        </div>
      )}
    </section>
  );
}

// ---- find in changes ---------------------------------------------------------------------------------------------

function FindBar({
  query,
  setQuery,
  scroller,
  busy,
  files,
  onClose,
}: {
  query: string;
  setQuery: (v: string) => void;
  scroller: React.RefObject<HTMLDivElement | null>;
  busy: boolean;
  files?: number;
  onClose: () => void;
}) {
  const [at, setAt] = useState(-1);
  const [count, setCount] = useState(0);
  // Count the marked lines after each draw.
  useEffect(() => {
    const n = scroller.current?.querySelectorAll("[data-match]").length || 0;
    if (n !== count) setCount(n);
  });
  useEffect(() => setAt(-1), [query]);
  const go = (step: number) => {
    const rows = Array.from(scroller.current?.querySelectorAll<HTMLElement>("[data-match]") || []);
    if (!rows.length) return;
    const next = (at + step + rows.length) % rows.length;
    for (const r of rows) r.classList.remove("review-match-on");
    rows[next].classList.add("review-match-on");
    rows[next].scrollIntoView({ block: "center" });
    setAt(next);
  };
  return (
    <div className="flex shrink-0 items-center gap-1 border-b border-border px-2 py-1">
      <Search className="size-3.5 shrink-0 text-text-3" />
      <input
        autoFocus
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape") onClose();
          if (e.key === "Enter") go(e.shiftKey ? -1 : 1);
        }}
        placeholder="Find in changes"
        aria-label="Find in changes"
        className="min-w-0 flex-1 bg-transparent py-0.5 text-[12.5px] outline-none placeholder:text-text-3"
      />
      {query.trim() && (
        <span className="shrink-0 text-[11.5px] text-text-3">
          {busy
            ? "Searching…"
            : count
              ? `${at >= 0 ? at + 1 : 0}/${count}${files ? ` · ${files} file${files === 1 ? "" : "s"}` : ""}`
              : "None"}
        </span>
      )}
      <Button variant="ghost" size="act" aria-label="Previous match" disabled={!count} onClick={() => go(-1)}>
        <ChevronUp />
      </Button>
      <Button variant="ghost" size="act" aria-label="Next match" disabled={!count} onClick={() => go(1)}>
        <ChevronDown />
      </Button>
      <Button variant="ghost" size="act" aria-label="Close find" onClick={onClose}>
        <X />
      </Button>
    </div>
  );
}
