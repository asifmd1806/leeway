// Bots: opening a bot's chat, the primary bot, and removing a bot.

import { toast } from "../toast";
import type { Bot } from "../../lib/types";
import { resume } from "./chat";
import { setRightPanel } from "./layout";
import { call, ask } from "./helpers";
import { refreshProjects } from "./projects";
import { refreshSessions } from "./sessions";
import { useApp } from "./state";

const set = useApp.setState;
const get = useApp.getState;

// ---- bots ----------------------------------------------------------------------------------------------------------

// A bot's chat: its newest one, or a new one in its home folder when it has none.
// A bot has one chat: open it. The backend makes it, and starts the bot's greeting, when the bot has none yet.
export async function openBot(id: string) {
  const chat = await call<string>("bot_chat", { id });
  if (!chat) return;
  if (!get().bots.some((b) => b.id === id && b.chat === chat)) await refreshProjects();
  // Keep the independent bot roster beside its main conversation. Tasks remain available
  // through their explicit workbench action rather than automatically taking chat width.
  const s = get();
  if (s.sessionId !== chat || s.page) setRightPanel(null, false);
  set({ navigation: "bots", sidebarOpen: true });
  await resume(chat);
}

// Make bot `id` the primary one: the bot the shortcut and the menu bar talk to. The others stop being it.
// Asks first when another bot is primary now, naming both.
export async function setPrimaryBot(id: string) {
  const bots = get().bots;
  const next = bots.find((b) => b.id === id);
  const now = bots.find((b) => b.primary);
  if (!next || next.primary) return;
  if (
    now &&
    !(await ask(
      `Make ${next.name} the primary bot?`,
      `${now.name} is the primary bot now. ${next.name} takes its place.`,
      "Make primary",
      true,
    ))
  )
    return;
  try {
    await call("update_bot", { id, primary: true });
  } finally {
    await refreshProjects();
  }
}

// When the primary bot goes, the first of the others made becomes it; the question says which.
export async function removeBot(b: Bot) {
  const next = b.primary ? get().bots.find((o) => o.id !== b.id) : undefined;
  const text = `The bot and its routines leave the list. Its home folder, memory and chats stay on this computer.${next ? ` ${next.name} becomes the primary bot.` : ""}`;
  if (!(await ask(`Remove ${b.name}?`, text, "Remove"))) return;
  await call("remove_bot", { id: b.id });
  const page = get().page;
  if (page?.kind === "bot" && page.id === b.id) set({ page: { kind: "bots" } });
  toast(`Removed ${b.name}.`);
  void refreshSessions();
}
