import {
  Archive,
  ArchiveRestore,
  Check,
  Ellipsis,
  FolderOpen,
  Layers,
  Pencil,
  Pin,
  PinOff,
  Plus,
  Settings2,
  Trash2,
} from "lucide-react";
import { openProjectSettings } from "@/components/dialogs/ProjectSettingsDialog";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuItem, MenuSep, MenuSub, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import type { Project } from "@/lib/types";
import {
  archiveProjectChats,
  newChatIn,
  removeProject,
  setProjectArchived,
  setProjectSection,
  showPage,
  updateProject,
  useApp,
} from "@/store/app";

export const openProjectDialog = (project: Project | null, section?: string | null) =>
  useApp.setState({ projectDialog: { project, section } });

// A project's ⋯ menu: on its card, on its page and in the sidebar.
export function ProjectMenu({ p, outlined, inSidebar }: { p: Project; outlined?: boolean; inSidebar?: boolean }) {
  const sections = useApp((s) => s.sections);
  return (
    <Menu>
      <Tip label="More">
        <MenuTrigger asChild>
          <Button
            variant={outlined ? "outline" : "ghost"}
            size="icon"
            aria-label={`More for ${p.name}`}
            className={cn(!outlined && !inSidebar && "-my-1 -mr-1.5 p-1", inSidebar && "p-[3px] [&_svg]:size-[14px]")}
            onClick={(e) => e.stopPropagation()}
            onKeyDown={(e) => e.stopPropagation()}
          >
            <Ellipsis />
          </Button>
        </MenuTrigger>
      </Tip>
      <MenuContent>
        {(inSidebar || p.primary_session_id) && (
          <MenuItem onSelect={() => showPage({ kind: "project", id: p.id })}>
            <FolderOpen />
            Space details
          </MenuItem>
        )}
        <MenuItem onSelect={() => void newChatIn(p.id)}>
          <Plus />
          New conversation
        </MenuItem>
        <MenuItem onSelect={() => openProjectDialog(p)}>
          <Pencil />
          Edit
        </MenuItem>
        <MenuItem onSelect={() => openProjectSettings(p.id)}>
          <Settings2 />
          Settings
        </MenuItem>
        <MenuItem onSelect={() => void updateProject(p, { pinned: !p.pinned })}>
          {p.pinned ? <PinOff /> : <Pin />}
          {p.pinned ? "Unpin" : "Pin"}
        </MenuItem>
        <MenuSub label="Move to section" icon={<Layers />}>
          {sections.map((s) => (
            <MenuItem key={s.id} onSelect={() => void setProjectSection(p, s.id)}>
              {p.section === s.id ? <Check /> : <span className="size-4" />}
              {s.name}
            </MenuItem>
          ))}
          {!!sections.length && <MenuSep />}
          <MenuItem onSelect={() => void setProjectSection(p, null)}>
            {!p.section || !sections.some((s) => s.id === p.section) ? <Check /> : <span className="size-4" />}
            No section
          </MenuItem>
          <MenuItem onSelect={() => useApp.setState({ sectionDialog: { project: p.id } })}>
            <Plus />
            New section…
          </MenuItem>
        </MenuSub>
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
