// The parts of the Changes view that change the repository, shown with the uncommitted changes: a box before each file
// (and folder) that stages or unstages it, a right-click menu on a file, and the commit box under the file list.

import { Check, ChevronDown, Minus, Sparkles } from "lucide-react";
import { ContextMenu } from "radix-ui";
import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Menu, MenuCheck, MenuContent, MenuItem, MenuSep, MenuSub, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import {
  aiMessage,
  aiStage,
  commit,
  discard,
  push,
  setAmend,
  setMessage,
  dropStash,
  stage,
  stashChanges,
  unstash,
  takeSide,
  unstage,
  useGit,
  type Staged,
} from "@/store/git";
import { Dialog } from "@/components/ui/dialog";
import { BranchRow } from "./Branches";

// The box before a file or folder: ticked when all of it is staged, a dash when some is.
export function StageBox({
  state,
  label,
  onToggle,
  className,
}: {
  state: Staged;
  label: string;
  onToggle: () => void;
  className?: string;
}) {
  const busy = useGit((s) => !!s.busy);
  return (
    <button
      type="button"
      role="checkbox"
      aria-checked={state === "all" ? true : state === "some" ? "mixed" : false}
      aria-label={label}
      title={state === "all" ? "Unstage" : "Stage"}
      disabled={busy}
      onClick={(e) => {
        e.stopPropagation();
        onToggle();
      }}
      className={cn(
        "inline-flex size-[14px] shrink-0 items-center justify-center rounded-[3px] border border-border-strong text-invert-text [&_svg]:size-[11px] [&_svg]:stroke-[3]",
        state !== "none" && "border-invert bg-invert",
        busy && "opacity-60",
        className,
      )}
    >
      {state === "all" ? <Check /> : state === "some" ? <Minus /> : null}
    </button>
  );
}

// Stage what isn't staged yet, or unstage it all when it all is.
export const toggleStaged = (paths: string[], state: Staged) => void (state === "all" ? unstage(paths) : stage(paths));

const itemClass =
  "flex cursor-pointer select-none items-center gap-2 rounded-sm px-2.5 py-[7px] font-[450] outline-none data-[disabled]:cursor-default data-[disabled]:opacity-40 data-[highlighted]:bg-surface-2 [&_svg]:size-4";

function Item({ children, onSelect, disabled }: { children: ReactNode; onSelect: () => void; disabled?: boolean }) {
  return (
    <ContextMenu.Item disabled={disabled} onSelect={onSelect} className={itemClass}>
      {children}
    </ContextMenu.Item>
  );
}

// A file or folder row's right-click menu.
export function StageMenu({ paths, state, children }: { paths: string[]; state: Staged; children: ReactNode }) {
  const busy = useGit((s) => !!s.busy);
  const conflicted = useGit((s) => paths.some((p) => s.status?.files.find((e) => e.path === p)?.conflicted));
  return (
    <ContextMenu.Root>
      <ContextMenu.Trigger asChild>{children}</ContextMenu.Trigger>
      <ContextMenu.Portal>
        <ContextMenu.Content
          collisionPadding={8}
          className="float z-40 flex min-w-[180px] flex-col rounded-md border border-border-strong bg-bg p-[5px] shadow-pop"
        >
          {state !== "all" && (
            <Item disabled={busy} onSelect={() => void stage(paths)}>
              Stage
            </Item>
          )}
          {state !== "none" && (
            <Item disabled={busy} onSelect={() => void unstage(paths)}>
              Unstage
            </Item>
          )}
          {conflicted && (
            <>
              <ContextMenu.Separator className="mx-0.5 my-1 h-px bg-border" />
              <Item disabled={busy} onSelect={() => void takeSide(paths, "ours")}>
                Keep this branch's version
              </Item>
              <Item disabled={busy} onSelect={() => void takeSide(paths, "theirs")}>
                Keep the incoming version
              </Item>
            </>
          )}
          <ContextMenu.Separator className="mx-0.5 my-1 h-px bg-border" />
          <Item disabled={busy} onSelect={() => void stashChanges(paths)}>
            Stash
          </Item>
          <Item disabled={busy} onSelect={() => void discard(paths)}>
            Discard changes…
          </Item>
          {paths.length === 1 && <Item onSelect={() => void navigator.clipboard?.writeText(paths[0])}>Copy path</Item>}
        </ContextMenu.Content>
      </ContextMenu.Portal>
    </ContextMenu.Root>
  );
}

// The commit box under the file list: the message, and Commit with its menu (commit and push, amend, push).
export function CommitBox({ staged }: { staged: number }) {
  const g = useGit();
  const branch = g.status?.branch;
  const canCommit = !g.busy && (g.amend || (staged > 0 && !!g.message.trim()));
  const go = (pushToo: boolean) => canCommit && void commit(pushToo);
  const [picking, setPicking] = useState(false);
  // The box grows with the message, so a written one shows whole, up to its cap.
  const box = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight + 2}px`;
  }, [g.message]);
  return (
    <div className="flex shrink-0 flex-col gap-1.5 border-t border-border p-2">
      <BranchRow />
      <div className="relative">
        <textarea
          ref={box}
          value={g.message}
          onChange={(e) => setMessage(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
              e.preventDefault();
              go(false);
            }
          }}
          rows={2}
          placeholder={g.amend ? "Message (empty keeps the last one)" : "Commit message"}
          aria-label="Commit message"
          className="max-h-60 min-h-0 w-full resize-none overflow-y-auto rounded-sm border border-border-strong bg-bg py-1.5 pl-2 pr-7 text-[12.5px] leading-snug outline-none placeholder:text-text-3 focus:border-invert"
        />
        <Tip label="Write the message with AI">
          <Button
            variant="ghost"
            size="act"
            aria-label="Write the message with AI"
            disabled={!!g.busy || !staged}
            onClick={() => void aiMessage()}
            className="absolute right-1 top-1"
          >
            <Sparkles />
          </Button>
        </Tip>
      </div>
      <div className="flex items-center">
        <Button
          variant="primary"
          size="sm"
          disabled={!canCommit}
          onClick={() => go(false)}
          className="min-w-0 flex-1 rounded-r-none"
        >
          <span className="truncate">
            {g.busy ||
              (g.amend ? "Amend last commit" : branch ? `Commit to ${branch}` : staged ? "Commit" : "Nothing staged")}
          </span>
        </Button>
        <Menu>
          <Tip label="More commit actions">
            <MenuTrigger asChild>
              <Button
                variant="primary"
                size="sm"
                aria-label="More commit actions"
                disabled={!!g.busy}
                className="rounded-l-none border-l-[color:var(--bg)] px-1.5"
              >
                <ChevronDown />
              </Button>
            </MenuTrigger>
          </Tip>
          <MenuContent>
            <MenuItem disabled={!canCommit} onSelect={() => go(true)}>
              {g.amend ? "Amend and push" : "Commit and push"}
            </MenuItem>
            <MenuCheck checked={g.amend} onSelect={() => void setAmend(!g.amend)}>
              Amend last commit
            </MenuCheck>
            <MenuSep />
            <MenuItem disabled={!branch} onSelect={() => void push()}>
              Push{g.status?.ahead ? ` ${g.status.ahead} commit${g.status.ahead === 1 ? "" : "s"}` : ""}
            </MenuItem>
            <MenuItem disabled={!g.status?.files.length} onSelect={() => setPicking(true)}>
              Stage with AI…
            </MenuItem>
            <MenuSep />
            <MenuItem disabled={!g.status?.files.length} onSelect={() => void stashChanges()}>
              Stash all changes
            </MenuItem>
            {g.stashes.length > 0 && (
              <MenuSub label={`Stashes (${g.stashes.length})`}>
                {g.stashes.map((st) => (
                  <MenuSub
                    key={st.index}
                    label={
                      <span className="block max-w-[220px] truncate">
                        {st.message.replace(/^(WIP )?[Oo]n [^:]+: /, "")}
                      </span>
                    }
                  >
                    <MenuItem onSelect={() => void unstash(st, false)}>Bring back</MenuItem>
                    <MenuItem onSelect={() => void unstash(st, true)}>Apply and keep</MenuItem>
                    <MenuItem onSelect={() => void dropStash(st)}>Drop…</MenuItem>
                  </MenuSub>
                ))}
              </MenuSub>
            )}
          </MenuContent>
        </Menu>
      </div>
      <StageWithAI open={picking} onClose={() => setPicking(false)} />
    </div>
  );
}

// Describe the changes to stage; the model picks the hunks and new files that match, and only those are staged.
function StageWithAI({ open, onClose }: { open: boolean; onClose: () => void }) {
  const [text, setText] = useState("");
  const busy = useGit((s) => s.busy);
  const go = async () => {
    if (!text.trim() || busy) return;
    if (await aiStage(text.trim())) {
      setText("");
      onClose();
    }
  };
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="Stage with AI"
      className="w-[min(440px,calc(100vw-32px))]"
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={!text.trim() || !!busy} onClick={() => void go()}>
            {busy || "Stage"}
          </Button>
        </>
      }
    >
      <textarea
        autoFocus
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => e.key === "Enter" && (e.metaKey || e.ctrlKey) && void go()}
        rows={3}
        placeholder="Which changes, such as the parser fix but not the logging"
        aria-label="Which changes to stage"
        className="w-full resize-none rounded-sm border border-border-strong bg-bg px-2.5 py-1.5 text-[13px] outline-none focus:border-invert"
      />
    </Dialog>
  );
}
