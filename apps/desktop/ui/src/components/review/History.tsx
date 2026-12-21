// The Changes view's History: the commit graph, one row per commit with the branches and tags at it, newest first.
// A click opens the commit's own changes under a header with its whole message; a right-click (or the header's menu)
// checks it out, makes a branch or a tag there, picks it onto the checked-out branch, reverts it or moves the branch
// to it.

import { ArrowLeft, Ellipsis } from "lucide-react";
import { ContextMenu } from "radix-ui";
import { Fragment, useEffect, useMemo, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuItem, MenuSep, MenuSub, MenuTrigger } from "@/components/ui/menu";
import { CopyButton } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { Markdown } from "@/lib/markdown";
import { agoWords, ago } from "@/lib/format";
import { useReview } from "@/store/compare";
import { useGit } from "@/store/git";
import {
  branchAt,
  checkoutCommit,
  cherryPick,
  closeCommit,
  deleteTag,
  dismissExplanation,
  explainCommit,
  pushTag,
  loadHistory,
  openCommit,
  resetTo,
  revertCommit,
  tagCommit,
  useHistory,
  type Logged,
  type ResetHow,
} from "@/store/history";
import { NameDialog } from "./Branches";
import { layout, type GraphRow, type Seg } from "./graph";

const LANE = 12;
const ROW = 28;
const x = (lane: number) => 7 + lane * LANE;
const y = (at: 0 | 1 | 2) => (at * ROW) / 2;

function segPath(s: Seg): string {
  const [x1, y1, x2, y2] = [x(s.from), y(s.fromY), x(s.to), y(s.toY)];
  if (x1 === x2) return `M${x1} ${y1}L${x2} ${y2}`;
  // Across lanes: level at the dot's height, then a rounded turn into the other lane.
  const ym = ROW / 2;
  return s.fromY === 1
    ? `M${x1} ${ym}C${x2} ${ym} ${x2} ${ym} ${x2} ${y2}`
    : `M${x1} ${y1}C${x1} ${ym} ${x1} ${ym} ${x2} ${ym}`;
}

function Graph({ row, width }: { row: GraphRow; width: number }) {
  const tone = (lane: number) => (lane === 0 ? "var(--text)" : "var(--text-3)");
  return (
    <svg width={x(width - 1) + 7} height={ROW} className="shrink-0" aria-hidden="true">
      {row.segs.map((s, i) => (
        <path key={i} d={segPath(s)} fill="none" stroke={tone(s.toY === 2 ? s.to : s.from)} strokeWidth={1.5} />
      ))}
      <circle
        cx={x(row.lane)}
        cy={ROW / 2}
        r={row.merge ? 3 : 3.5}
        fill={row.merge ? "var(--bg)" : tone(row.lane)}
        stroke={tone(row.lane)}
        strokeWidth={1.5}
      />
    </svg>
  );
}

const tagsOf = (c: Logged) => c.refs.filter((r) => r.startsWith("tag: ")).map((r) => r.slice(5));

function RefChip({ name }: { name: string }) {
  const head = name.startsWith("HEAD:");
  const tag = name.startsWith("tag: ");
  const label = head ? name.slice(5) : tag ? name.slice(5) : name;
  return (
    <span
      className={cn(
        "shrink-0 rounded-[4px] border px-1 font-code text-[10.5px] leading-[16px]",
        head ? "border-invert bg-invert text-invert-text" : "border-border-strong text-text-2",
      )}
      title={tag ? `Tag ${label}` : head ? `${label}, checked out` : label}
    >
      {tag ? `◆ ${label}` : label}
    </span>
  );
}

// The actions on a commit, as menu items of either kind of menu.
function useCommitActions(c: Logged, ask: (what: "branch" | "tag") => void) {
  const busy = useGit((g) => !!g.busy);
  const branch = useReview((s) => s.refs?.current);
  const resets: [ResetHow, string][] = [
    ["soft", "Keep the changes staged"],
    ["mixed", "Keep the changes unstaged"],
    ["hard", "Throw the changes away"],
  ];
  return { busy, branch, resets, ask, c };
}

function DropdownActions({ c, ask }: { c: Logged; ask: (what: "branch" | "tag") => void }) {
  const a = useCommitActions(c, ask);
  return (
    <>
      <MenuItem disabled={a.busy} onSelect={() => void checkoutCommit(c)}>
        Check out
      </MenuItem>
      <MenuItem disabled={a.busy} onSelect={() => ask("branch")}>
        New branch here…
      </MenuItem>
      <MenuItem disabled={a.busy} onSelect={() => ask("tag")}>
        New tag…
      </MenuItem>
      <MenuItem onSelect={() => void explainCommit(c)}>Explain with AI</MenuItem>
      <MenuSep />
      <MenuItem disabled={a.busy || !a.branch} onSelect={() => void cherryPick(c)}>
        Pick onto {a.branch || "the branch"}
      </MenuItem>
      <MenuItem disabled={a.busy} onSelect={() => void revertCommit(c)}>
        Revert
      </MenuItem>
      {a.branch && (
        <MenuSub label={`Move ${a.branch} here`}>
          {a.resets.map(([how, label]) => (
            <MenuItem key={how} disabled={a.busy} onSelect={() => void resetTo(c, how)}>
              {label}
            </MenuItem>
          ))}
        </MenuSub>
      )}
      {tagsOf(c).map((t) => (
        <MenuSub key={t} label={`Tag ${t}`}>
          <MenuItem disabled={a.busy} onSelect={() => void pushTag(t)}>
            Push
          </MenuItem>
          <MenuItem disabled={a.busy} onSelect={() => void deleteTag(t)}>
            Delete…
          </MenuItem>
        </MenuSub>
      ))}
      <MenuSep />
      <MenuItem onSelect={() => void navigator.clipboard?.writeText(c.commit)}>Copy commit id</MenuItem>
    </>
  );
}

const itemClass =
  "flex cursor-pointer select-none items-center gap-2 rounded-sm px-2.5 py-[7px] font-[450] outline-none data-[disabled]:cursor-default data-[disabled]:opacity-40 data-[highlighted]:bg-surface-2 [&_svg]:size-4";

function CItem({ children, onSelect, disabled }: { children: ReactNode; onSelect: () => void; disabled?: boolean }) {
  return (
    <ContextMenu.Item disabled={disabled} onSelect={onSelect} className={itemClass}>
      {children}
    </ContextMenu.Item>
  );
}

function RowMenu({ c, ask, children }: { c: Logged; ask: (what: "branch" | "tag") => void; children: ReactNode }) {
  const a = useCommitActions(c, ask);
  const sep = <ContextMenu.Separator className="mx-0.5 my-1 h-px bg-border" />;
  return (
    <ContextMenu.Root>
      <ContextMenu.Trigger asChild>{children}</ContextMenu.Trigger>
      <ContextMenu.Portal>
        <ContextMenu.Content
          collisionPadding={8}
          className="float z-40 flex min-w-[200px] flex-col rounded-md border border-border-strong bg-bg p-[5px] shadow-pop"
        >
          <CItem disabled={a.busy} onSelect={() => void checkoutCommit(c)}>
            Check out
          </CItem>
          <CItem disabled={a.busy} onSelect={() => ask("branch")}>
            New branch here…
          </CItem>
          <CItem disabled={a.busy} onSelect={() => ask("tag")}>
            New tag…
          </CItem>
          <CItem
            onSelect={() => {
              void openCommit(c);
              void explainCommit(c);
            }}
          >
            Explain with AI
          </CItem>
          {sep}
          <CItem disabled={a.busy || !a.branch} onSelect={() => void cherryPick(c)}>
            Pick onto {a.branch || "the branch"}
          </CItem>
          <CItem disabled={a.busy} onSelect={() => void revertCommit(c)}>
            Revert
          </CItem>
          {a.branch && (
            <ContextMenu.Sub>
              <ContextMenu.SubTrigger className={itemClass}>Move {a.branch} here</ContextMenu.SubTrigger>
              <ContextMenu.Portal>
                <ContextMenu.SubContent
                  collisionPadding={8}
                  className="float z-40 flex min-w-[200px] flex-col rounded-md border border-border-strong bg-bg p-[5px] shadow-pop"
                >
                  {a.resets.map(([how, label]) => (
                    <CItem key={how} disabled={a.busy} onSelect={() => void resetTo(c, how)}>
                      {label}
                    </CItem>
                  ))}
                </ContextMenu.SubContent>
              </ContextMenu.Portal>
            </ContextMenu.Sub>
          )}
          {tagsOf(c).length > 0 && sep}
          {tagsOf(c).map((t) => (
            <Fragment key={t}>
              <CItem disabled={a.busy} onSelect={() => void pushTag(t)}>
                Push tag {t}
              </CItem>
              <CItem disabled={a.busy} onSelect={() => void deleteTag(t)}>
                Delete tag {t}…
              </CItem>
            </Fragment>
          ))}
          {sep}
          <CItem onSelect={() => void navigator.clipboard?.writeText(c.commit)}>Copy commit id</CItem>
        </ContextMenu.Content>
      </ContextMenu.Portal>
    </ContextMenu.Root>
  );
}

// Asking for a new branch's or tag's name at a commit.
function useNaming() {
  const [naming, setNaming] = useState<{ c: Logged; what: "branch" | "tag" } | null>(null);
  const dialog = (
    <NameDialog
      open={!!naming}
      title={naming?.what === "tag" ? `Tag ${naming.c.short}` : `New branch at ${naming?.c.short || ""}`}
      placeholder={naming?.what === "tag" ? "Tag name" : "Branch name"}
      button={naming?.what === "tag" ? "Tag" : "Make branch"}
      onClose={() => setNaming(null)}
      onDone={async (name) => {
        if (!naming) return;
        const ok = naming.what === "tag" ? await tagCommit(naming.c, name, "") : await branchAt(naming.c, name);
        if (ok) setNaming(null);
      }}
    />
  );
  return { dialog, ask: (c: Logged) => (what: "branch" | "tag") => setNaming({ c, what }) };
}

export function HistoryList() {
  const h = useHistory();
  const folder = useReview((s) => s.folder);
  const head = useReview((s) => s.refs?.head);
  const { dialog, ask } = useNaming();
  // Read it when the view opens, and again when the checked-out commit moves.
  useEffect(() => {
    if (folder) void loadHistory();
  }, [folder, head]);
  const g = useMemo(() => layout(h.commits), [h.commits]);
  if (h.error) return <p className="m-0 px-3 py-2.5 text-[12.5px] text-text-3">{h.error}</p>;
  if (!h.commits.length)
    return (
      <p className="m-0 px-3 py-2.5 text-[12.5px] text-text-3">
        {h.loading ? "Reading the history…" : "No commits yet."}
      </p>
    );
  return (
    <div className="min-h-0 flex-1 overflow-auto" role="list" aria-label="History">
      {h.commits.map((c, i) => (
        <RowMenu key={c.commit} c={c} ask={ask(c)}>
          <button
            type="button"
            role="listitem"
            onClick={() => void openCommit(c)}
            title={`${c.short} · ${c.author} · ${agoWords(c.date)}`}
            className="flex h-[28px] w-full min-w-0 items-center gap-2 pr-2.5 text-left hover:bg-surface-2"
          >
            <Graph row={g.rows[i]} width={g.width} />
            <span className="flex min-w-0 flex-1 items-center gap-1">
              {c.refs.map((r) => (
                <RefChip key={r} name={r} />
              ))}
              <span className="truncate text-[12.5px]">{c.subject}</span>
            </span>
            <span className="shrink-0 text-[11.5px] text-text-3">{ago(c.date)}</span>
          </button>
        </RowMenu>
      ))}
      {h.more && (
        <div className="px-3 py-2">
          <Button size="sm" disabled={h.loading} onClick={() => void loadHistory(true)}>
            {h.loading ? "Reading…" : "Show more"}
          </Button>
        </div>
      )}
      {dialog}
    </div>
  );
}

// Over an open commit's changes: back to the history, the commit's subject and id, who wrote it and when, the rest of
// its message, and its actions.
export function CommitHead() {
  const h = useHistory();
  const { dialog, ask } = useNaming();
  const c = h.open;
  if (!c) return null;
  const body = h.details?.message.split("\n").slice(1).join("\n").trim();
  return (
    <div className="shrink-0 border-b border-border px-1.5 py-1.5">
      <div className="flex items-center gap-1">
        <Tip label="Back to the history">
          <Button variant="ghost" size="icon" aria-label="Back to the history" onClick={closeCommit}>
            <ArrowLeft />
          </Button>
        </Tip>
        <span className="min-w-0 flex-1 truncate text-[13px] font-medium" title={c.subject}>
          {c.subject}
        </span>
        <span className="shrink-0 font-code text-[11.5px] text-text-3">{c.short}</span>
        <CopyButton value={c.commit} what="commit id" />
        <Menu>
          <Tip label="Commit actions">
            <MenuTrigger asChild>
              <Button variant="ghost" size="icon" aria-label="Commit actions">
                <Ellipsis />
              </Button>
            </MenuTrigger>
          </Tip>
          <MenuContent>
            <DropdownActions c={c} ask={ask(c)} />
          </MenuContent>
        </Menu>
      </div>
      <p className="m-0 px-2 text-[11.5px] text-text-3">
        {c.author} · {agoWords(c.date)}
        {c.refs.length > 0 && ` · ${c.refs.map((r) => r.replace(/^HEAD:/, "")).join(", ")}`}
      </p>
      {h.explaining === c.commit && <p className="m-0 mt-1 px-2 text-[12px] text-text-3">Explaining…</p>}
      {h.explanation?.commit === c.commit && (
        <div className="mx-2 mt-1.5 rounded-sm border border-border bg-surface px-2.5 py-2 text-[12.5px]">
          <Markdown text={h.explanation.text} />
          <div className="mt-1.5 flex justify-end gap-1.5">
            <CopyButton value={h.explanation.text} what="explanation" />
            <Button size="sm" variant="ghost" onClick={dismissExplanation}>
              Dismiss
            </Button>
          </div>
        </div>
      )}
      {body && (
        <p className="m-0 mt-1 max-h-[120px] overflow-auto whitespace-pre-wrap px-2 text-[12px] text-text-2">{body}</p>
      )}
      {dialog}
    </div>
  );
}
