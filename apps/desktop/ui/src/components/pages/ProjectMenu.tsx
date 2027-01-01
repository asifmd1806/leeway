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
import { openProjectSettings, openSpaceSettings } from "@/components/dialogs/ProjectSettingsDialog";
import { Button } from "@/components/ui/button";
import { Menu, MenuContent, MenuItem, MenuSep, MenuSub, MenuTrigger } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import type { Project, SpaceRow } from "@/lib/types";
import {
  archiveProjectChats,
  archiveSpaceChats,
  newChatInSpace,
  removeSpace,
  updateSpace,
  newChatIn,
  removeProject,
  setProjectArchived,
  setProjectSection,
  showPage,
  updateProject,
  useApp,
} from "@/store/app";

export const openProjectDialog = (project: Project) => useApp.setState({ projectDialog: { project, space: null } });
export const openSpaceDialog = (space: SpaceRow | null) => useApp.setState({ projectDialog: { project: null, space } });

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
        {inSidebar && (
          <MenuItem onSelect={() => showPage({ kind: "project", id: p.id })}>
            <FolderOpen />
            Project details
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

// The Space menu has no legacy Project section or routes.
export function SpaceMenu({ p, outlined, inSidebar }: { p: SpaceRow; outlined?: boolean; inSidebar?: boolean }) {
  return (
    <Menu>
      <Tip label="More">
        <MenuTrigger asChild>
          <Button
            variant={outlined ? "outline" : "ghost"}
            size="icon"
            aria-label={`More for ${p.name}`}
            className={cn(inSidebar && "p-[3px] [&_svg]:size-[14px]")}
            onClick={(e) => e.stopPropagation()}
            onKeyDown={(e) => e.stopPropagation()}
          >
            <Ellipsis />
          </Button>
        </MenuTrigger>
      </Tip>
      <MenuContent>
        {inSidebar && (
          <MenuItem onSelect={() => showPage({ kind: "space", id: p.id })}>
            <FolderOpen /> Space details
          </MenuItem>
        )}
        <MenuItem disabled={p.offline} onSelect={() => void newChatInSpace(p.id)}>
          <Plus /> New conversation
        </MenuItem>
        <MenuItem disabled={p.offline} onSelect={() => openSpaceDialog(p)}>
          <Pencil /> Edit
        </MenuItem>
        <MenuItem onSelect={() => openSpaceSettings(p.id)}>
          <Settings2 /> Settings
        </MenuItem>
        <MenuItem onSelect={() => void updateSpace(p, { pinned: !p.pinned })}>
          {p.pinned ? <PinOff /> : <Pin />}
          {p.pinned ? "Unpin" : "Pin"}
        </MenuItem>
        <MenuSep />
        <MenuItem disabled={!p.chats || p.offline} onSelect={() => void archiveSpaceChats(p)}>
          <Archive /> Archive all chats
        </MenuItem>
        <MenuItem onSelect={() => void updateSpace(p, { archived: !p.archived })}>
          {p.archived ? <ArchiveRestore /> : <Archive />}
          {p.archived ? "Restore Space" : "Archive Space"}
        </MenuItem>
        <MenuItem danger onSelect={() => void removeSpace(p)}>
          <Trash2 /> Remove
        </MenuItem>
      </MenuContent>
    </Menu>
  );
}
