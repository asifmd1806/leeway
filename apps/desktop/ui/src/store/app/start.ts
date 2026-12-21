// Starting the window: listening for events and reading what the app needs first.

import { listen, onUnauthorized, WEB } from "../../lib/transport";
import { loadTerminals } from "../terminal";
import { setBrowserInfo } from "../browser";
import { refreshSchedules } from "../schedules";
import { watchWaiting } from "../threads";
import { watchNotifications } from "../notifications";
import { applyUi, takeOldChoices } from "../ui";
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
  // Whether the browser is on, and the browser installed here, come with the app's info.
  setBrowserInfo(info.browser);
  useApp.subscribe((st, prev) => {
    if (st.info !== prev.info) setBrowserInfo(st.info?.browser);
  });
  // The look and view an older version kept in desktop.json become the window's own, once.
  takeOldChoices(info);
  applyUi();
  if (WEB) document.title = "Leeway (web)";
  void refreshSessions();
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
