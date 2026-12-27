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

export function showPage(page: Page | null) {
  const s = get();
  if (page?.kind === "project" && !(s.page?.kind === "project" && s.page.id === page.id))
    set({ showArchivedChats: false });
  set({ page });
  if (page?.kind === "bookmarks") void loadBookmarks();
  if (!page) void seenIfViewing();
}

// The rail's Projects, Bots and Scheduled buttons (and Bookmarks from the bar): the page, or back to the session
// from it.
export function railPage(kind: "all" | "bots" | "channels" | "bookmarks" | "scheduled") {
  const s = get();
  if (s.page?.kind === kind && s.worker) return showPage(null);
  showPage({ kind } as Page);
}

// The rail's Conversations button: the chat with the list of conversations beside it. On the chat it shows or hides
// the list; from a page it goes back to the chat with the list open. The list shows only beside the chat.
export function railConversations() {
  const s = get();
  if (s.page) {
    showPage(null);
    set({ sidebarOpen: true });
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
