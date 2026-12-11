// Picks one side of a comparison: a branch (local or remote), any commit or tag typed in, and for the compared side
// also the working tree or the staged changes.

import { Command } from "cmdk";
import { Check, ChevronDown, GitBranch, GitCommitHorizontal, HardDrive, Layers } from "lucide-react";
import { Popover } from "radix-ui";
import { useState, type ReactNode } from "react";
import { cn } from "@/lib/cn";
import { ago } from "@/lib/format";
import { INDEX, sideLabel, WORKTREE, type Refs } from "@/store/compare";

export function RefPicker({ label, value, refs, onChange, local, narrow }: {
  label: string;
  narrow?: boolean; // for the side panel
  value: string;
  refs: Refs | null;
  onChange: (v: string) => void;
  local?: { changed: number }; // offer the working tree and the staged changes
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const pick = (v: string) => {
    setOpen(false);
    setQuery("");
    if (v !== value) onChange(v);
  };
  const branches = refs?.branches || [];
  const typed = query.trim();
  const known = branches.some((b) => b.name === typed);
  const icon = value === WORKTREE ? <HardDrive /> : value === INDEX ? <Layers /> : <GitBranch />;
  return (
    <Popover.Root open={open} onOpenChange={setOpen}>
      <div className="flex min-w-0 flex-col gap-0.5">
        <span className="text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">{label}</span>
        <Popover.Trigger asChild>
          <button
            type="button"
            aria-label={`${label}: ${sideLabel(value)}. Choose another`}
            className={cn(
              "flex h-8 items-center gap-1.5 rounded-sm border border-border-strong bg-bg px-2.5 text-[13px] hover:bg-surface [&_svg]:size-3.5 [&_svg]:shrink-0 [&_svg]:text-text-3",
              narrow ? "min-w-[110px] max-w-[200px]" : "min-w-[150px] max-w-[300px]",
            )}
          >
            {icon}
            <span className="min-w-0 flex-1 truncate text-left font-medium">{sideLabel(value)}</span>
            <ChevronDown />
          </button>
        </Popover.Trigger>
      </div>
      <Popover.Portal>
        <Popover.Content
          align="start"
          sideOffset={4}
          collisionPadding={8}
          className="float z-40 w-[340px] overflow-hidden rounded-md border border-border-strong bg-bg shadow-pop"
        >
          <Command label={label} loop className="flex max-h-[min(60vh,420px)] flex-col">
            <Command.Input
              autoFocus
              value={query}
              onValueChange={setQuery}
              placeholder="Find a branch, or type a commit or tag"
              className="h-10 border-b border-border bg-transparent px-3 text-[13px] outline-none"
            />
            <Command.List className="min-h-0 flex-1 overflow-y-auto p-1">
              <Command.Empty className="px-3 py-4 text-center text-[12.5px] text-text-3">No branch matches.</Command.Empty>
              {local && (
                <Command.Group heading="Uncommitted" className="review-group">
                  <Item value={WORKTREE} current={value} onPick={pick} icon={<HardDrive />} hint={local.changed ? `${local.changed} changed` : "clean"}>
                    Working tree (committed, staged, unstaged and new files)
                  </Item>
                  <Item value={INDEX} current={value} onPick={pick} icon={<Layers />}>
                    Staged changes only
                  </Item>
                </Command.Group>
              )}
              {typed && !known && (
                <Command.Group heading="Revision" className="review-group">
                  <Item value={typed} current={value} onPick={pick} icon={<GitCommitHorizontal />} keywords={[typed]}>
                    Use “{typed}”
                  </Item>
                </Command.Group>
              )}
              {(["Branches", "Remote branches"] as const).map((g) => {
                const list = branches.filter((b) => b.remote === (g === "Remote branches"));
                if (!list.length) return null;
                return (
                  <Command.Group key={g} heading={g} className="review-group">
                    {list.map((b) => (
                      <Item key={b.name} value={b.name} current={value} onPick={pick} icon={<GitBranch />} hint={ago(b.date)} sub={b.subject}>
                        {b.name}
                        {b.name === refs?.current && <span className="ml-1.5 text-[11px] text-text-3">checked out</span>}
                      </Item>
                    ))}
                  </Command.Group>
                );
              })}
            </Command.List>
          </Command>
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}

function Item({ value, current, onPick, icon, hint, sub, keywords, children }: {
  value: string;
  current: string;
  onPick: (v: string) => void;
  icon: ReactNode;
  hint?: string;
  sub?: string;
  keywords?: string[];
  children: ReactNode;
}) {
  return (
    <Command.Item
      value={value}
      keywords={keywords}
      onSelect={() => onPick(value)}
      className="flex cursor-pointer items-start gap-2 rounded-sm px-2 py-1.5 text-[13px] text-text-2 data-[selected=true]:bg-surface-2 data-[selected=true]:text-text [&_svg]:mt-0.5 [&_svg]:size-3.5 [&_svg]:shrink-0 [&_svg]:text-text-3"
    >
      {icon}
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-text">{children}</span>
        {sub && <span className="truncate text-[11.5px] text-text-3">{sub}</span>}
      </span>
      {hint && <span className="shrink-0 text-[11px] text-text-3">{hint}</span>}
      <Check className={cn(value === current ? "opacity-100" : "opacity-0")} />
    </Command.Item>
  );
}
