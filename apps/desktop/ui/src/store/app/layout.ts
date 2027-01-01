// The pages in the main column and the panels around the chat.

import { save } from "@/lib/persisted";
import { invoke } from "../../lib/transport";
import type { Activity } from "../../lib/types";
import { loadBookmarks } from "./replies";
import { seenIfViewing } from "./sessions";
import { type Page, type RightPanel, RIGHT, MAXIMIZED, useApp } from "./state";

const set = useApp.setState;
const get = useApp.getState;

// ---- pages ---------------------------------------------------------------------------------------------------------

// The navigation field belongs to the retained conversation, not to a page covering it.
export function navigationForProject(s: ReturnType<typeof get>, project: string | null | undefined, fromPage = false) {
  const matchesSpace = s.projects?.some((p) => p.id === project && p.kind !== "bot");
  const matchesBot = s.bots?.some((b) => b.id === project);
  if (fromPage && (s.page?.kind === "all" || s.page?.kind === "project") && matchesSpace) return "spaces";
  if (fromPage && (s.page?.kind === "bots" || s.page?.kind === "bot") && matchesBot) return "bots";
  if (s.navigation === "spaces" && matchesSpace) return "spaces";
  if (s.navigation === "bots" && matchesBot) return "bots";
  return "conversations";
}

export function showPage(page: Page | null) {
  const s = get();
  if (page?.kind === "project" && !(s.page?.kind === "project" && s.page.id === page.id))
    set({ showArchivedChats: false });
  const rosterPage = page?.kind === "all" || page?.kind === "project" || page?.kind === "bots" || page?.kind === "bot";
  set({
    page,
    ...(rosterPage ? { sidebarOpen: true } : {}),
    ...(!page ? { navigation: navigationForProject(s, s.projectId) } : {}),
  });
  if (page?.kind === "bookmarks") void loadBookmarks();
  if (!page) void seenIfViewing();
}

// The rail's Projects, Bots and Scheduled buttons (and Bookmarks from the bar): the page, or back to the session
// from it.
export function railPage(kind: "all" | "bots" | "channels" | "bookmarks" | "scheduled") {
  const s = get();
  if (kind !== "all" && kind !== "bots" && s.page?.kind === kind && s.worker) return showPage(null);
  showPage({ kind } as Page);
}

// The rail's Conversations button: the chat with the list of conversations beside it. On the chat it shows or hides
// the list; from a page it goes back to the chat with the list open. The list shows only beside the chat.
export function railConversations() {
  const s = get();
  if (s.page || s.navigation !== "conversations") {
    set({ navigation: "conversations", sidebarOpen: true });
    showPage(null);
  } else set({ sidebarOpen: !s.sidebarOpen });
}

// ---- the panels on the right ----------------------------------------------------------------------------------------

export async function refreshActivity() {
  if (!get().worker) return;
  try {
    const a = await invoke<Activity | null>("session_activity");
    if (a) set({ activity: a });
  } catch {
    // no session is open
  }
}

export function setRightPanel(right: RightPanel | null, keep = true) {
  // Closing a maximised panel brings the chat back, and the panel opens at its own width next time.
  if (!right && get().panelMaximized) setPanelMaximized(false);
  set({ right });
  if (keep) save(RIGHT, right);
}

// The activity drawer slides over the chat. It is only shown once the session exists, so until then the shortcut
// does nothing.
export const toggleActivity = () => {
  if (!get().sessionId) return;
  const open = !get().activityOpen;
  set({ activityOpen: open });
  if (open) void refreshActivity();
};
export const closeActivity = () => set({ activityOpen: false });
export function setPanelMaximized(on: boolean) {
  set({ panelMaximized: on });
  save(MAXIMIZED, on);
}
export const togglePanelMaximized = () => setPanelMaximized(!get().panelMaximized);
export const toggleWorkbench = () => setRightPanel(get().right === "workbench" ? null : "workbench");
export const toggleSidebar = () => set((s) => ({ sidebarOpen: !s.sidebarOpen }));
