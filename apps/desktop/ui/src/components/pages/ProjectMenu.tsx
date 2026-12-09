import { Archive, ArchiveRestore, Ellipsis, Pencil, Pin, PinOff, Plus, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuItem, MenuSep, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import type { Project } from "@/lib/types";
import { archiveProjectChats, newChatIn, removeProject, setProjectArchived, updateProject, useApp } from "@/store/app";

export const openProjectDialog = (project: Project | null) => useApp.setState({ projectDialog: { project } });

// A project's ⋯ menu, on its card and on its page.
export function ProjectMenu({ p, outlined }: { p: Project; outlined?: boolean }) {
  return (
    <Menu>
      <Tip label="More">
        <MenuTrigger asChild>
          <Button
            variant={outlined ? "outline" : "ghost"}
            size="icon"
            aria-label={`More for ${p.name}`}
            className={cn(!outlined && "-my-1 -mr-1.5 p-1")}
            onClick={(e) => e.stopPropagation()}
            onKeyDown={(e) => e.stopPropagation()}
          >
            <Ellipsis />
          </Button>
        </MenuTrigger>
      </Tip>
      <MenuContent>
        <MenuItem onSelect={() => void newChatIn(p.id)}>
          <Plus />
          New chat
        </MenuItem>
        <MenuItem onSelect={() => openProjectDialog(p)}>
          <Pencil />
          Edit
        </MenuItem>
        <MenuItem onSelect={() => void updateProject(p, { pinned: !p.pinned })}>
          {p.pinned ? <PinOff /> : <Pin />}
          {p.pinned ? "Unpin" : "Pin"}
        </MenuItem>
        <MenuSep />
        <MenuItem disabled={!p.chats} onSelect={() => void archiveProjectChats(p)}>
          <Archive />
          Archive all chats
        </MenuItem>
        <MenuItem onSelect={() => void setProjectArchived(p, !p.archived)}>
          {p.archived ? <ArchiveRestore /> : <Archive />}
          {p.archived ? "Restore project" : "Archive project"}
        </MenuItem>
        <MenuItem danger onSelect={() => void removeProject(p)}>
          <Trash2 />
          Remove
        </MenuItem>
      </MenuContent>
    </Menu>
  );
}
