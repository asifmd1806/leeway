import { openGuide } from "@/store/onboarding";
import { openBotDialog } from "@/components/pages/BotsPage";
import { ALL_SECTIONS } from "@/components/settings/sections";
import { Command } from "cmdk";
import { Dialog as D } from "radix-ui";
import {
  Bot,
  CalendarClock,
  Activity,
  Archive,
  Bookmark,
  CircleStop,
  Contrast,
  FoldVertical,
  GitFork,
  Folder,
  FolderKanban,
  FolderTree,
  Gauge,
  MessageSquare,
  Moon,
  PanelLeft,
  PanelRight,
  Plus,
  Search,
  SlidersHorizontal,
  SquareTerminal,
  Sun,
  Type,
  Undo2,
} from "lucide-react";
import { useEffect, type ReactNode } from "react";
import { openSpaceDialog } from "@/components/pages/ProjectMenu";
import { openScheduleDialog } from "@/store/schedules";
import { ago, cap } from "@/lib/format";
import { DETAILS } from "@/lib/appearance";
import {
  chooseDetail,
  forkCopy,
  interrupt,
  newChatInSpace,
  newSession,
  openBookmark,
  openSettings,
  projectName,
  refreshProjects,
  resume,
  runCommand,
  setTheme,
  showPage,
  toggleActivity,
  toggleWorkbench,
  toggleSidebar,
  useApp,
  type SettingsPane,
} from "@/store/app";
import { shortcutLabel } from "@/lib/shortcuts";
import { IS_MAC } from "@/lib/transport";
import { hasTerminals, openTerminalTab, toggleFilesTab, toggleTerminalTab, useWb } from "@/store/workbench";

// Ctrl/Cmd+K: everything the window can do, and every recent session, project and bookmark, by typing.

const PANES: [SettingsPane, string][] = ALL_SECTIONS.map((x) => [x.id, x.title]);

export function CommandPalette() {
  const open = useApp((s) => s.palette);
  const close = () => useApp.setState({ palette: false });
  return (
    <D.Root open={open} onOpenChange={(o) => useApp.setState({ palette: o })}>
      <D.Portal>
        <D.Overlay className="backdrop fixed inset-0 z-40 bg-[var(--backdrop)]" />
        <D.Content
          aria-describedby={undefined}
          className="fixed left-1/2 top-[14vh] z-40 w-[min(600px,calc(100vw-32px))] -translate-x-1/2 overflow-hidden rounded-lg border border-border-strong bg-bg shadow-pop modal outline-none"
        >
          <D.Title className="sr-only">Commands</D.Title>
          <Palette close={close} />
        </D.Content>
      </D.Portal>
    </D.Root>
  );
}

function Item({
  value,
  icon,
  onSelect,
  hint,
  children,
  keywords,
}: {
  value: string;
  icon?: ReactNode;
  onSelect: () => void;
  hint?: string;
  children: ReactNode;
  keywords?: string[];
}) {
  return (
    <Command.Item
      value={value}
      keywords={keywords}
      onSelect={onSelect}
      className="flex cursor-pointer items-center gap-2.5 rounded-sm px-2.5 py-2 text-[13.5px] text-text-2 [&_svg]:size-4 [&_svg]:shrink-0 [&_svg]:text-text-3"
    >
      {icon}
      <span className="min-w-0 flex-1 truncate text-text">{children}</span>
      {hint && <span className="shrink-0 font-code text-[11.5px] text-text-3">{hint}</span>}
    </Command.Item>
  );
}

function Palette({ close }: { close: () => void }) {
  const s = useApp();
  const terminals = useWb(hasTerminals);
  const run = (fn: () => unknown) => () => {
    close();
    void fn();
  };
  useEffect(() => void refreshProjects(), []);
  const sessions = s.sessions.slice(0, 30);
  const projects = s.spaces.filter((p) => !p.archived);
  return (
    <Command label="Commands" loop className="flex max-h-[min(70vh,520px)] flex-col">
      <div className="flex items-center gap-2.5 border-b border-border px-3.5">
        <Search className="size-4 shrink-0 text-text-3" />
        <Command.Input
          autoFocus
          placeholder="Type a command, a session or a Space"
          className="h-12 flex-1 bg-transparent text-[14.5px] outline-none"
        />
      </div>
      <Command.List className="min-h-0 flex-1 overflow-y-auto p-1.5">
        <Command.Empty className="px-3 py-6 text-center text-[13px] text-text-3">Nothing matches.</Command.Empty>
        <Command.Group heading="Session">
          <Item value="New session" icon={<Plus />} onSelect={run(newSession)}>
            New session
          </Item>
          {s.worker && !s.busy && (
            <>
              <Item value="Undo the last turn" icon={<Undo2 />} onSelect={run(() => runCommand("undo"))}>
                Undo the last turn
              </Item>
              <Item
                value="Compact the conversation"
                icon={<FoldVertical />}
                onSelect={run(() => runCommand("compact"))}
              >
                Compact the conversation
              </Item>
              {s.sessionId && (
                <Item
                  value="Fork into a new session"
                  icon={<GitFork />}
                  onSelect={run(() => forkCopy().catch(() => {}))}
                >
                  Fork into a new session
                </Item>
              )}
            </>
          )}
          {s.worker && s.busy && (
            <Item value="Stop the agent" icon={<CircleStop />} onSelect={run(interrupt)}>
              Stop the agent
            </Item>
          )}
          {DETAILS.map((d) => (
            <Item
              key={d}
              value={`Transcript view: ${cap(d)}`}
              icon={<Gauge />}
              onSelect={run(() => chooseDetail(d))}
              hint={d === "normal" ? shortcutLabel("transcript", IS_MAC) : undefined}
            >
              Transcript view: {cap(d)}
            </Item>
          ))}
        </Command.Group>
        <Command.Group heading="Window">
          <Item
            value="Show or hide the sessions"
            icon={<PanelLeft />}
            onSelect={run(toggleSidebar)}
            hint={shortcutLabel("sessions", IS_MAC)}
          >
            Show or hide the sessions
          </Item>
          <Item
            value="Show or hide the activity panel"
            icon={<Activity />}
            onSelect={run(toggleActivity)}
            hint={shortcutLabel("activity", IS_MAC)}
          >
            Show or hide the activity panel
          </Item>
          {s.worker && (
            <Item value="Show or hide the side panel" icon={<PanelRight />} onSelect={run(toggleWorkbench)}>
              Show or hide the side panel
            </Item>
          )}
          {s.worker && terminals && (
            <>
              <Item
                value="Show or hide the files"
                icon={<FolderTree />}
                onSelect={run(toggleFilesTab)}
                hint={shortcutLabel("files", IS_MAC)}
              >
                Show or hide the files
              </Item>
              <Item
                value="Show or hide the terminals"
                icon={<SquareTerminal />}
                onSelect={run(toggleTerminalTab)}
                hint={shortcutLabel("terminal", IS_MAC)}
              >
                Show or hide the terminals
              </Item>
              <Item value="New terminal" icon={<SquareTerminal />} onSelect={run(() => openTerminalTab(true))}>
                New terminal
              </Item>
            </>
          )}
          <Item
            value="Getting started"
            keywords={["onboarding", "setup", "guide", "welcome", "team templates"]}
            icon={<SlidersHorizontal />}
            onSelect={run(openGuide)}
          >
            Getting started / resume setup
          </Item>
          <Item
            value="Spaces"
            keywords={["projects"]}
            icon={<FolderKanban />}
            onSelect={run(() => showPage({ kind: "all" }))}
          >
            Spaces
          </Item>
          <Item
            value="New Space"
            keywords={["new project"]}
            icon={<Plus />}
            onSelect={run(() => openSpaceDialog(null))}
          >
            New Space
          </Item>
          <Item value="Bots" icon={<Bot />} onSelect={run(() => showPage({ kind: "bots" }))}>
            Bots
          </Item>
          <Item value="New bot" icon={<Plus />} onSelect={run(openBotDialog)}>
            New bot
          </Item>
          <Item
            value="Scheduled sessions"
            keywords={["schedule", "recurring", "cron"]}
            icon={<CalendarClock />}
            onSelect={run(() => showPage({ kind: "scheduled" }))}
          >
            Scheduled sessions
          </Item>
          <Item
            value="New scheduled session"
            keywords={["schedule", "recurring"]}
            icon={<CalendarClock />}
            onSelect={run(() => openScheduleDialog(null))}
          >
            New scheduled session
          </Item>
          <Item value="Bookmarks" icon={<Bookmark />} onSelect={run(() => showPage({ kind: "bookmarks" }))}>
            Bookmarks
          </Item>
          <Item value="Theme: System" icon={<Contrast />} onSelect={run(() => setTheme("system"))}>
            Theme: System
          </Item>
          <Item value="Theme: Light" icon={<Sun />} onSelect={run(() => setTheme("light"))}>
            Theme: Light
          </Item>
          <Item value="Theme: Dark" icon={<Moon />} onSelect={run(() => setTheme("dark"))}>
            Theme: Dark
          </Item>
        </Command.Group>
        <Command.Group heading="Settings">
          {PANES.map(([id, title]) => (
            <Item
              key={id}
              value={`Settings: ${title}`}
              icon={id === "appearance" ? <Type /> : <SlidersHorizontal />}
              onSelect={run(() => openSettings(id))}
              hint={id === "model" ? shortcutLabel("settings", IS_MAC) : undefined}
            >
              Settings: {title}
            </Item>
          ))}
        </Command.Group>
        {!!projects.length && (
          <Command.Group heading="Spaces">
            {projects.map((p) => (
              <Item
                key={p.id}
                value={`project ${p.id} ${p.name}`}
                keywords={[p.name]}
                icon={<Folder />}
                onSelect={run(() => showPage({ kind: "space", id: p.id }))}
              >
                {p.name}
              </Item>
            ))}
            {projects.map((p) => (
              <Item
                key={`new-${p.id}`}
                value={`new chat ${p.id} ${p.name}`}
                keywords={["new chat", p.name]}
                icon={<Plus />}
                onSelect={run(() => newChatInSpace(p.id))}
              >
                New chat in {p.name}
              </Item>
            ))}
          </Command.Group>
        )}
        {!!sessions.length && (
          <Command.Group heading="Recent sessions">
            {sessions.map((r) => (
              <Item
                key={r.id}
                value={`session ${r.id} ${r.title || ""}`}
                keywords={[
                  r.title || r.id,
                  r.space
                    ? s.spaces.find((space) => space.id === r.space)?.name || ""
                    : r.project
                      ? projectName(r.project)
                      : "",
                ]}
                icon={r.archived ? <Archive /> : <MessageSquare />}
                hint={ago(r.updated)}
                onSelect={run(() => resume(r.id))}
              >
                {r.title || r.id}
              </Item>
            ))}
          </Command.Group>
        )}
        {!!s.bookmarks.length && (
          <Command.Group heading="Bookmarks">
            {s.bookmarks.slice(0, 20).map((b) => (
              <Item
                key={b.id}
                value={`bookmark ${b.id} ${b.text.slice(0, 120)}`}
                keywords={[b.title || ""]}
                icon={<Bookmark />}
                onSelect={run(() => openBookmark(b))}
              >
                {b.text.replace(/\s+/g, " ").slice(0, 100)}
              </Item>
            ))}
          </Command.Group>
        )}
      </Command.List>
    </Command>
  );
}
