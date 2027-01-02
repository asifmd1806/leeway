import { AnimatePresence, MotionConfig, motion } from "motion/react";
import { useEffect } from "react";
import { Composer } from "@/components/chat/Composer";
import { EmptyChat, Transcript, useEmptyChat } from "@/components/chat/Transcript";
import { CommandPalette } from "@/components/dialogs/CommandPalette";
import { ConfirmDialog } from "@/components/dialogs/ConfirmDialog";
import { FolderBrowser } from "@/components/dialogs/FolderBrowser";
import { TaskArtifactDialog } from "@/components/bots/TaskArtifactDialog";
import { OnboardingDialog } from "@/components/dialogs/OnboardingDialog";
import { BotDialog } from "@/components/dialogs/BotDialog";
import { ProjectDialog } from "@/components/dialogs/ProjectDialog";
import { ProjectSettingsDialog, useProjectSettings } from "@/components/dialogs/ProjectSettingsDialog";
import { ScheduleDialog } from "@/components/dialogs/ScheduleDialog";
import { SectionDialog } from "@/components/dialogs/SectionDialog";
import { Pages } from "@/components/pages/Pages";
import { SettingsDialog } from "@/components/settings/SettingsDialog";
import { Rail } from "@/components/shell/Rail";
import { Sidebar } from "@/components/shell/Sidebar";
import { RosterSidebar } from "@/components/shell/RosterSidebar";
import { BotWorkspaceDock } from "@/components/bots/BotWorkspaceDock";
import { SpaceWorkspaceDock } from "@/components/spaces/SpaceWorkspaceDock";
import { TitleBar, WindowTitleBar } from "@/components/shell/TitleBar";
import { Toast } from "@/components/shell/Toast";
import { ActivityDrawer } from "@/components/side/Activity";
import { RightPanel, usePanelShown } from "@/components/side/SidePanel";
import { useTalkMenu } from "@/components/talk/useTalkMenu";
import { TipProvider } from "@/components/ui/tip";
import { useGlassAppearance, useMotionReduced } from "@/lib/appearance";
import { cn } from "@/lib/cn";
import { cycleDetail, openSettings, toggleActivity, toggleSidebar, useApp } from "@/store/app";
import { panelShortcut } from "@/lib/shortcuts";
import { IS_MAC } from "@/lib/transport";
import { toggleFilesTab, toggleTerminalTab } from "@/store/workbench";
import { startUpdateMonitor } from "@/store/update";

// Panels and drawers slide in this long, easing out (the same curve as the CSS animations in index.css). With Reduce
// motion they move in no time at all.
const slide = { type: "tween", duration: 0.2, ease: [0.2, 0, 0, 1] } as const;
const still = { duration: 0 } as const;

export function App() {
  useEffect(startUpdateMonitor, []);
  const sidebarOpen = useApp((s) => s.sidebarOpen);
  const showRight = usePanelShown();
  // A maximised side panel takes the chat and its toolbar's place, but the window controls stay visible.
  const maximized = useApp((s) => s.panelMaximized) && showRight;
  const page = useApp((s) => s.page);
  const navigation = useApp((s) => s.navigation);
  const roster =
    page?.kind === "all" || page?.kind === "space"
      ? "spaces"
      : page?.kind === "bots" || page?.kind === "bot"
        ? "bots"
        : !page && navigation !== "conversations"
          ? navigation
          : null;
  const workspace = useApp((s) => (s.worker && !s.page ? s.spaces.find((p) => p.id === s.spaceId) : undefined));
  const mainBot = useApp((s) =>
    s.worker && !s.page && !s.threadOf && s.sessionId
      ? s.bots.find((b) => b.chat === s.sessionId && b.id === s.projectId)
      : undefined,
  );
  const reduce = useMotionReduced();
  const glass = useGlassAppearance();
  const empty = useEmptyChat();
  useShortcuts();
  useTalkMenu();
  // Window-wide chrome sits above all panes; the session toolbar stays with the main pane.
  return (
    <TipProvider>
      <MotionConfig reducedMotion={reduce ? "always" : "never"} transition={reduce ? still : slide}>
        <div
          className="appearance-shell flex h-screen flex-col overflow-hidden bg-bg font-ui text-text"
          style={glass ? { rowGap: 2 } : undefined}
        >
          <WindowTitleBar />
          <div className="relative flex min-h-0 min-w-0 flex-1 overflow-hidden gap-[inherit]">
            <Rail />
            <AnimatePresence initial={false}>
              {sidebarOpen && (!page || roster || page.kind === "chats") && (
                <motion.div
                  key="sidebar"
                  className="shrink-0 overflow-hidden"
                  initial={{ width: 0 }}
                  animate={{ width: "auto" }}
                  exit={{ width: 0 }}
                >
                  {roster ? <RosterSidebar key={roster} kind={roster} /> : <Sidebar />}
                </motion.div>
              )}
            </AnimatePresence>
            <div className={cn("appearance-pane flex min-w-0 flex-1 flex-col", maximized && "hidden")}>
              <TitleBar />
              <main className="relative flex min-h-0 min-w-0 flex-1 flex-col">
                {page ? (
                  <Pages />
                ) : (
                  <div key="chat" className="enter-fade relative flex min-h-0 min-w-0 flex-1 flex-col">
                    {/* A chat with no messages yet has its message box a little above the middle, under a welcome. The
                        box stays the same element when the first message arrives, so talking mode goes on listening. */}
                    <div
                      className={cn(
                        "relative flex min-h-0 min-w-0 flex-1 flex-col",
                        empty && "justify-center overflow-y-auto pb-[12vh]",
                      )}
                    >
                      {empty ? <EmptyChat /> : <Transcript />}
                      <Composer />
                    </div>
                    <ActivityDrawer />
                    {workspace && <SpaceWorkspaceDock key={workspace.id} project={workspace} />}
                    {mainBot && <BotWorkspaceDock key={mainBot.id} bot={mainBot} />}
                  </div>
                )}
              </main>
            </div>
            <AnimatePresence initial={false}>
              {showRight && (
                <motion.div
                  key="side"
                  className={cn(
                    "appearance-floating-panel overflow-hidden",
                    maximized
                      ? "min-w-0 flex-1"
                      : "shrink-0 max-[900px]:absolute max-[900px]:inset-y-0 max-[900px]:right-0 max-[900px]:z-30",
                  )}
                  initial={{ width: 0 }}
                  animate={{ width: "auto" }}
                  exit={{ width: 0 }}
                >
                  <RightPanel />
                </motion.div>
              )}
            </AnimatePresence>
          </div>
        </div>
        <SettingsDialog />
        <ProjectDialog />
        <BotDialog />
        <OnboardingDialog />
        <ProjectSettingsDialog />
        <FolderBrowser />
        <ScheduleDialog />
        <SectionDialog />
        <ConfirmDialog />
        <TaskArtifactDialog />
        <CommandPalette />
        <Toast />
      </MotionConfig>
    </TipProvider>
  );
}

// The window's keys: Ctrl+K commands, Ctrl+, settings, Ctrl+O transcript view, Ctrl+B sessions, Ctrl+Alt+B the
// activity panel (Cmd on a Mac), and the side panel's views as editors have them (lib/shortcuts.ts): Ctrl+` the
// session's terminals, Ctrl+Shift+E its files. In a terminal only the side panel's keys are
// the window's: the rest go to the shell.
function useShortcuts() {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey;
      if (!mod) return;
      const s = useApp.getState();
      const dialog = !!(
        s.settings ||
        s.projectDialog ||
        s.sectionDialog ||
        s.confirm ||
        useProjectSettings.getState().id ||
        document.querySelector('.modal[role="dialog"][data-state="open"]')
      );
      const view = panelShortcut(e, IS_MAC);
      if (view === "terminal" || (view && !dialog)) {
        e.preventDefault();
        if (view === "terminal") toggleTerminalTab();
        else toggleFilesTab();
        return;
      }
      if (e.target instanceof Element && e.target.closest(".xterm")) return;
      const key = e.key.toLowerCase();
      if (!e.shiftKey && !e.altKey && key === "k" && !dialog) {
        e.preventDefault();
        useApp.setState({ palette: !s.palette });
      } else if (key === "," && !dialog) {
        e.preventDefault();
        void openSettings();
      } else if (!e.shiftKey && !e.altKey && key === "o" && !dialog) {
        e.preventDefault();
        cycleDetail();
      } else if (!e.shiftKey && !e.altKey && key === "b" && !dialog) {
        e.preventDefault();
        toggleSidebar();
      } else if (e.altKey && !e.shiftKey && e.code === "KeyB") {
        e.preventDefault();
        toggleActivity();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);
}
