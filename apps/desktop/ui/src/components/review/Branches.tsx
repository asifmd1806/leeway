// The branch row over the commit box: the checked-out branch, with a menu to switch, make, rename, delete, merge and
// rebase branches, and the sync button with what is waiting to be pulled and pushed. And the bar that shows a merge,
// rebase, cherry-pick or revert that stopped on a conflict, with Continue and Stop.

import { ArrowDown, ArrowUp, ChevronDown, GitBranch, RefreshCw } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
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
import { Tip } from "@/components/ui/tip";
import { useReview } from "@/store/compare";
import {
  abortUnderway,
  continueUnderway,
  createBranch,
  deleteBranch,
  fetchAll,
  mergeBranch,
  pull,
  push,
  rebaseOnto,
  renameBranch,
  switchBranch,
  useGit,
} from "@/store/git";

const MAX_LISTED = 12;

export function BranchRow() {
  const g = useGit();
  const refs = useReview((s) => s.refs);
  const [naming, setNaming] = useState<"new" | "rename" | null>(null);
  const st = g.status;
  if (!st || !refs) return null;
  const current = st.branch;
  const busy = !!g.busy;
  const locals = refs.branches.filter((b) => !b.remote);
  const others = locals.filter((b) => b.name !== current);
  const remotes = refs.branches.filter(
    (b) => b.remote && !locals.some((l) => l.name === b.name.replace(/^[^/]+\//, "")),
  );
  const targets = [...others, ...refs.branches.filter((b) => b.remote)].slice(0, 40);
  const sync = st.behind ? "Pull" : st.ahead ? "Push" : "Fetch";
  return (
    <div className="flex items-center gap-1">
      <Menu>
        <Tip label="Branches">
          <MenuTrigger asChild>
            <Button variant="ghost" size="sm" disabled={busy} className="min-w-0 flex-1 justify-start gap-1.5 px-1.5">
              <GitBranch />
              <span className="truncate font-code text-[12px]">
                {current || `${st.head?.slice(0, 7) || ""} (detached)`}
              </span>
              <ChevronDown className="ml-auto text-text-3" />
            </Button>
          </MenuTrigger>
        </Tip>
        <MenuContent align="start" className="max-w-[320px]">
          <MenuHeading>Switch to</MenuHeading>
          {locals.slice(0, MAX_LISTED).map((b) => (
            <MenuCheck
              key={b.name}
              checked={b.name === current}
              onSelect={() => b.name !== current && void switchBranch(b.name)}
            >
              <span className="truncate font-code text-[12px]">{b.name}</span>
            </MenuCheck>
          ))}
          {locals.length > MAX_LISTED && (
            <MenuSub label="More branches">
              {locals.slice(MAX_LISTED).map((b) => (
                <MenuItem key={b.name} onSelect={() => void switchBranch(b.name)}>
                  <span className="truncate font-code text-[12px]">{b.name}</span>
                </MenuItem>
              ))}
            </MenuSub>
          )}
          {remotes.length > 0 && (
            <MenuSub label="Remote branches">
              {remotes.slice(0, 40).map((b) => (
                <MenuItem key={b.name} onSelect={() => void switchBranch(b.name)}>
                  <span className="truncate font-code text-[12px]">{b.name}</span>
                </MenuItem>
              ))}
            </MenuSub>
          )}
          <MenuSep />
          <MenuItem onSelect={() => setNaming("new")}>New branch…</MenuItem>
          <MenuItem disabled={!current} onSelect={() => setNaming("rename")}>
            Rename branch…
          </MenuItem>
          {current && targets.length > 0 && (
            <>
              <MenuSub label={`Merge into ${current}`}>
                {targets.map((b) => (
                  <MenuItem key={b.name} onSelect={() => void mergeBranch(b.name)}>
                    <span className="truncate font-code text-[12px]">{b.name}</span>
                  </MenuItem>
                ))}
              </MenuSub>
              <MenuSub label="Rebase onto">
                {targets.map((b) => (
                  <MenuItem key={b.name} onSelect={() => void rebaseOnto(b.name)}>
                    <span className="truncate font-code text-[12px]">{b.name}</span>
                  </MenuItem>
                ))}
              </MenuSub>
            </>
          )}
          {others.length > 0 && (
            <MenuSub label="Delete branch">
              {others.map((b) => (
                <MenuItem key={b.name} onSelect={() => void deleteBranch(b.name)}>
                  <span className="truncate font-code text-[12px]">{b.name}</span>
                </MenuItem>
              ))}
            </MenuSub>
          )}
        </MenuContent>
      </Menu>
      <Menu>
        <Tip label={st.upstream ? `Sync with ${st.upstream}` : "Sync"}>
          <MenuTrigger asChild>
            <Button variant="ghost" size="sm" disabled={busy} aria-label="Sync" className="shrink-0 gap-1 px-1.5">
              {st.behind > 0 || st.ahead > 0 ? (
                <span className="flex items-center gap-1 font-code text-[11.5px]">
                  {st.behind > 0 && (
                    <span className="flex items-center">
                      <ArrowDown className="!size-3" />
                      {st.behind}
                    </span>
                  )}
                  {st.ahead > 0 && (
                    <span className="flex items-center">
                      <ArrowUp className="!size-3" />
                      {st.ahead}
                    </span>
                  )}
                </span>
              ) : (
                <RefreshCw />
              )}
            </Button>
          </MenuTrigger>
        </Tip>
        <MenuContent>
          <MenuItem
            onSelect={() => void (sync === "Pull" ? pull("ff") : sync === "Push" ? push() : fetchAll())}
            disabled={!current && sync !== "Fetch"}
          >
            {sync === "Pull" ? `Pull ${st.behind}` : sync === "Push" ? `Push ${st.ahead}` : "Fetch"}
          </MenuItem>
          <MenuSep />
          {sync !== "Fetch" && <MenuItem onSelect={() => void fetchAll()}>Fetch</MenuItem>}
          {sync !== "Pull" && (
            <MenuItem disabled={!st.upstream} onSelect={() => void pull("ff")}>
              Pull
            </MenuItem>
          )}
          <MenuItem disabled={!st.upstream} onSelect={() => void pull("rebase")}>
            Pull with rebase
          </MenuItem>
          <MenuItem disabled={!st.upstream} onSelect={() => void pull("merge")}>
            Pull with merge
          </MenuItem>
          {sync !== "Push" && (
            <MenuItem disabled={!current} onSelect={() => void push()}>
              Push
            </MenuItem>
          )}
        </MenuContent>
      </Menu>
      <NameDialog
        open={!!naming}
        title={naming === "rename" ? `Rename ${current}` : "New branch"}
        placeholder="Branch name"
        button={naming === "rename" ? "Rename" : "Make branch"}
        same={naming === "rename" ? current : null}
        onClose={() => setNaming(null)}
        onDone={async (name) => {
          const ok = naming === "rename" && current ? await renameBranch(current, name) : await createBranch(name);
          if (ok) setNaming(null);
        }}
      />
    </div>
  );
}

// Asks for a name (a branch's, a tag's) and hands it on.
export function NameDialog({
  open,
  title,
  placeholder,
  button,
  same,
  onClose,
  onDone,
}: {
  open: boolean;
  title: string;
  placeholder: string;
  button: string;
  same?: string | null; // a name that changes nothing, such as the branch's own when renaming it
  onClose: () => void;
  onDone: (name: string) => void;
}) {
  const [name, setName] = useState("");
  useEffect(() => {
    if (open) setName("");
  }, [open]);
  const input = useRef<HTMLInputElement>(null);
  const busy = useGit((s) => !!s.busy);
  const ok = !!name.trim() && name.trim() !== same && !busy;
  const go = () => ok && onDone(name.trim());
  const close = () => {
    onClose();
    setName("");
  };
  return (
    <Dialog
      open={open}
      onClose={close}
      title={title}
      initialFocus={input}
      className="w-[min(400px,calc(100vw-32px))]"
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          <Button variant="primary" disabled={!ok} onClick={go}>
            {button}
          </Button>
        </>
      }
    >
      <input
        ref={input}
        value={name}
        onChange={(e) => setName(e.target.value)}
        onKeyDown={(e) => e.key === "Enter" && go()}
        placeholder={placeholder}
        aria-label={placeholder}
        className="w-full rounded-sm border border-border-strong bg-bg px-2.5 py-1.5 font-code text-[13px] outline-none focus:border-invert"
      />
    </Dialog>
  );
}

const DOING: Record<string, string> = {
  merge: "Merging",
  rebase: "Rebasing onto",
  "cherry-pick": "Picking",
  revert: "Reverting",
};

// A merge, rebase, cherry-pick or revert that stopped on a conflict: what it is, how many conflicts are left, and
// Continue (once they are all settled and staged) or Stop.
export function UnderwayBar() {
  const g = useGit();
  const u = g.status?.underway;
  if (!u) return null;
  const left = g.status?.files.filter((e) => e.conflicted).length || 0;
  return (
    <div className="flex shrink-0 items-center gap-2 border-b border-border bg-surface px-3 py-1.5 text-[12.5px]">
      <span className="min-w-0 flex-1 truncate">
        {DOING[u.kind]} {u.what && <span className="font-code">{u.what}</span>}
        <span className="text-text-3">
          {" · "}
          {left ? `${left} conflict${left === 1 ? "" : "s"} left` : "conflicts settled"}
        </span>
      </span>
      <Button size="sm" variant="primary" disabled={!!g.busy || left > 0} onClick={() => void continueUnderway()}>
        Continue
      </Button>
      <Button size="sm" disabled={!!g.busy} onClick={() => void abortUnderway()}>
        Stop
      </Button>
    </div>
  );
}
