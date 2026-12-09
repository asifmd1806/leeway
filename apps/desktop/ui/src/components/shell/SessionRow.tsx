import { Archive, ArchiveRestore, Ellipsis, Pencil, Pin, PinOff, Trash2 } from "lucide-react";
import { useEffect, useRef } from "react";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import type { SessionRow as Row } from "@/lib/types";
import { archiveChats, archiveRow, deleteRow, pinRow, useApp } from "@/store/app";

// The hover button that archives a chat, or brings an archived one back.
export function ArchiveRowButton({ row, className }: { row: Row; className?: string }) {
  const what = row.archived ? "Bring back" : "Archive";
  return (
    <Tip label={what}>
      <Button
        variant="ghost"
        size="icon"
        aria-label={`${what} ${row.title || row.id}`}
        className={cn("absolute right-1 top-1/2 -translate-y-1/2 p-[5px] opacity-0 focus-visible:opacity-100 group-hover:opacity-100", className)}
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

export const PinMark = ({ className }: { className?: string }) => (
  <Pin aria-label="Pinned" className={cn("inline size-[11px] shrink-0 align-[-1px] text-text-2", className)} />
);

// A chat's ⋯ menu, in the sidebar and on a project's page: rename, pin, archive, delete.
export function ChatMenu({ row, className }: { row: Row; className?: string }) {
  const title = row.title || row.id;
  return (
    <Menu>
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

// A name being changed in place: Enter keeps it, Escape or leaving the field drops it (leaving keeps it too).
export function InlineName({ value, onDone, label, className }: { value: string; onDone: (v: string | null) => void; label: string; className?: string }) {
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
