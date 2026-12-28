// Starting the window: listening for events and reading what the app needs first.

import { invoke, listen, onUnauthorized, WEB } from "../../lib/transport";
import { loadTerminals } from "../terminal";
import { refreshSchedules } from "../schedules";
import { watchWaiting } from "../threads";
import { watchNotifications } from "../notifications";
import { applyUi, takeOldChoices } from "../ui";
import { hasKept } from "../../lib/persisted";
import { shouldOfferGuide } from "../../lib/onboarding";
import { guideWasKept, openGuide, useOnboarding } from "../onboarding";
import type { AppInfo } from "../../lib/types";
import { onEvent } from "./events";
import { call } from "./helpers";
import { loadBookmarks } from "./replies";
import { watchRunning, refreshSessions } from "./sessions";
import { useApp } from "./state";
import { addMessage } from "./transcript";

const set = useApp.setState;

// ---- start ---------------------------------------------------------------------------------------------------------

export async function start() {
  // Signed out (from Settings here or in the desktop app, or by `leeway serve --new-key`): back to the sign-in.
  let signedOut = false;
  onUnauthorized(() => {
    if (signedOut) return;
    signedOut = true;
    location.reload();
  });
  await listen(onEvent);
  const info = await call<AppInfo>("get_app_info");
  set({ info, workdirInput: info.settings.last_workdir || "" });
  // The look and view an older version kept in desktop.json become the window's own, once.
  const previouslyKept = ["leeway-ui", "leeway-appearance", "leeway-session"].some(hasKept);
  takeOldChoices(info);
  applyUi();
  if (WEB) document.title = "Leeway (web)";
  void refreshSessions();
  void offerGuide(info, previouslyKept);
  watchRunning();
  watchWaiting();
  watchNotifications();
  void loadBookmarks();
  void loadTerminals();
  void refreshSchedules();
  const noKey = !info.chatgpt?.signed_in && !info.providers.some((p) => p.key !== "missing" || !!p.key_command);
  if (noKey)
    addMessage("note", "No API key found. Open Settings to choose a provider and add a key, or sign in with ChatGPT.");
}

// A newly opened browser/window against an existing backend is not a new installation.
// The optional offer needs a successful, empty inventory; a failed request must not look like an empty one.
async function offerGuide(info: AppInfo, previouslyKept: boolean) {
  const existingSettings =
    previouslyKept ||
    !!info.legacy_ui ||
    !!info.settings.last_workdir ||
    !!info.settings.provider ||
    !!info.settings.model ||
    !!info.settings.plugins?.length;
  const hasProvider =
    !!info.chatgpt?.signed_in ||
    info.providers.some((p) => !!p.added || !!p.key_command || (!!p.key && p.key !== "missing"));
  if (guideWasKept() || existingSettings || hasProvider) return;
  try {
    const [projects, sessions, bots, channels] = await Promise.all([
      invoke<unknown[]>("list_projects"),
      invoke<unknown[]>("list_sessions", { include_archived: true, limit: 1 }),
      invoke<unknown[]>("list_bots"),
      invoke<unknown[]>("list_bot_channels"),
    ]);
    if (
      shouldOfferGuide({
        kept: guideWasKept(),
        existingSettings,
        hasProvider,
        projects: projects.length,
        sessions: sessions.length,
        bots: bots.length,
        channels: channels.length,
      })
    ) {
      const state = useApp.getState();
      if (
        !state.worker &&
        !state.page &&
        !state.settings &&
        !state.botDialog &&
        !state.projectDialog &&
        !useOnboarding.getState().open
      )
        openGuide();
    }
  } catch {
    // The guide is always available from Commands; never interrupt an install whose state is unknown.
  }
}
