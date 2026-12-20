import {
  Archive,
  ArchiveRestore,
  Ellipsis,
  Hand,
  LoaderCircle,
  PanelRight,
  Pencil,
  Pin,
  PinOff,
  Trash2,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import type { SessionRow as Row } from "@/lib/types";
import { archiveChats, archiveRow, deleteRow, pinRow, useApp, useChatStatus } from "@/store/app";
import { useThreads } from "@/store/threads";
import { openChatTab } from "@/store/workbench";

// The hover button that archives a chat, or brings an archived one back.
export function ArchiveRowButton({ row, className }: { row: Row; className?: string }) {
  const what = row.archived ? "Bring back" : "Archive";
  return (
    <Tip label={what}>
      <Button
        variant="ghost"
        size="icon"
        aria-label={`${what} ${row.title || row.id}`}
        className={cn(
          "absolute right-1 top-1/2 -translate-y-1/2 p-[5px] opacity-0 focus-visible:opacity-100 group-hover:opacity-100",
          className,
        )}
        onClick={(e) => {
          e.stopPropagation();
          void archiveRow(row);
        }}
      >
        {row.archived ? <ArchiveRestore /> : <Archive />}
      </Button>
    </Tip>
  );
}

// A chat's status, at the right of its row: a hand while it or one of its threads waits on the person, a spinner while
// a turn runs in it, a green dot when a turn ended since it was last open, nothing when idle. The row hides it on
// hover, where its actions show instead (the caller's className).
export function StatusMark({ row, className }: { row: Row; className?: string }) {
  const status = useChatStatus(row);
  const waiting = useThreads((s) => s.waiting.some((w) => w.session === row.id || w.thread_of?.id === row.id));
  if (!status && !waiting) return null;
  return (
    <span
      role="img"
      aria-label={waiting ? "Waiting on you" : status === "running" ? "Running" : "New since you last looked"}
      className={cn("pointer-events-none flex size-[22px] items-center justify-center transition-opacity", className)}
    >
      {waiting ? (
        <Hand className="size-[13px] text-text" />
      ) : status === "running" ? (
        <LoaderCircle className="size-[13px] animate-spin text-text-3" />
      ) : (
        <span className="size-[7px] rounded-full bg-unseen" />
      )}
    </span>
  );
}

export const PinMark = ({ className }: { className?: string }) => (
  <Pin aria-label="Pinned" className={cn("inline size-[11px] shrink-0 align-[-1px] text-text-2", className)} />
);

// A chat's ⋯ menu, in the sidebar and on a project's page: open beside the open chat, rename, pin, archive, delete. Right-clicking the chat's
// row opens it too (`open`, `onOpenChange`: see useRowMenu).
export function ChatMenu({
  row,
  className,
  open,
  onOpenChange,
}: {
  row: Row;
  className?: string;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
}) {
  const title = row.title || row.id;
  const beside = useApp((s) => !!s.worker && s.sessionId !== row.id);
  return (
    <Menu open={open} onOpenChange={onOpenChange}>
      <MenuTrigger asChild>
        <Button
          variant="ghost"
          size="icon"
          aria-label={`More for ${title}`}
          className={cn("p-1 [&_svg]:size-[15px]", className)}
          onClick={(e) => e.stopPropagation()}
          onKeyDown={(e) => e.stopPropagation()}
        >
          <Ellipsis />
        </Button>
      </MenuTrigger>
      <MenuContent>
        {beside && (
          // The row under the menu opens its chat on a click; this one keeps the open chat where it is.
          <div onClick={(e) => e.stopPropagation()}>
            <MenuItem onSelect={() => openChatTab(row.id, row.title)}>
              <PanelRight />
              Open in side panel
            </MenuItem>
          </div>
        )}
        <MenuItem onSelect={() => useApp.setState({ editing: `chat:${row.id}` })}>
          <Pencil />
          Rename
        </MenuItem>
        <MenuItem onSelect={() => void pinRow(row)}>
          {row.pinned ? <PinOff /> : <Pin />}
          {row.pinned ? "Unpin" : "Pin"}
        </MenuItem>
        <MenuItem onSelect={() => void archiveChats([row.id], !row.archived)}>
          {row.archived ? <ArchiveRestore /> : <Archive />}
          {row.archived ? "Bring back" : "Archive"}
        </MenuItem>
        <MenuSep />
        <MenuItem danger onSelect={() => void deleteRow(row)}>
          <Trash2 />
          Delete
        </MenuItem>
      </MenuContent>
    </Menu>
  );
}

// A chat row's menu state, so a right-click on the row opens the same ⋯ menu as its button.
export function useRowMenu() {
  const [open, setOpen] = useState(false);
  const onContextMenu = (e: React.MouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
    setOpen(true);
  };
  return { open, onOpenChange: setOpen, onContextMenu };
}

// A name being changed in place: Enter keeps it, Escape or leaving the field drops it (leaving keeps it too).
export function InlineName({
  value,
  onDone,
  label,
  className,
}: {
  value: string;
  onDone: (v: string | null) => void;
  label: string;
  className?: string;
}) {
  const ref = useRef<HTMLInputElement>(null);
  const done = useRef(false);
  useEffect(() => {
    ref.current?.focus();
    ref.current?.select();
  }, []);
  const finish = (v: string | null) => {
    if (done.current) return;
    done.current = true;
    onDone(v);
  };
  return (
    <input
      ref={ref}
      aria-label={label}
      defaultValue={value}
      spellCheck={false}
      maxLength={120}
      className={cn("field min-w-0 flex-1 px-1.5 py-[3px] text-[13px]", className)}
      onClick={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Enter") finish(e.currentTarget.value);
        if (e.key === "Escape") finish(null);
      }}
      onBlur={(e) => finish(e.currentTarget.value)}
    />
  );
}
