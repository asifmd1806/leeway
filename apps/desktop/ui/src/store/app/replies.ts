// What the person can do with a reply: bookmarks, forks and editing an earlier message.

import { invoke } from "../../lib/transport";
import { toast } from "../toast";
import { replyKey } from "../../lib/format";
import { activityLine } from "../../lib/activity";
import type { Bookmark, Opened } from "../../lib/types";
import { showOpened, resume, send } from "./chat";
import { call } from "./helpers";
import { showPage } from "./layout";
import { addMessage, resetStream, setBusy } from "./transcript";
import { useApp } from "./state";

const set = useApp.setState;
const get = useApp.getState;

// ---- reply actions and bookmarks -----------------------------------------------------------------------------------

export async function loadBookmarks() {
  try {
    set({ bookmarks: await invoke<Bookmark[]>("list_bookmarks"), bookmarksLoaded: true });
  } catch {
    // keep the old list
  }
}

export const bookmarkId = (bookmarks: Bookmark[], sessionId: string | null, key: string) =>
  bookmarks.find((b) => b.session_id === sessionId && b.reply_key === key)?.id;

// `session` is the conversation the reply is in: the open one, or one in a side panel tab.
export async function toggleBookmark(text: string, turn: number, message: string, session = get().sessionId) {
  const s = get();
  const id = bookmarkId(s.bookmarks, session, replyKey(text));
  if (id) {
    await call("remove_bookmark", { id });
    toast("Bookmark removed.", 2000);
  } else {
    await call("add_bookmark", { session_id: session, turn, text, message });
    toast("Bookmarked. Find it under the bookmark button beside the session title.", 3000);
  }
  await loadBookmarks();
}

export async function removeBookmark(id: string) {
  await call("remove_bookmark", { id });
  await loadBookmarks();
}

export async function forkAt(text: string, turn: number, side?: { session: string; busy: boolean }) {
  const s = get();
  if (side ? side.busy : s.busy) return toast("Wait for the turn to finish, or press Stop, then fork.");
  const o = await call<Opened>("fork_session", {
    session_id: side ? side.session : s.sessionId,
    turn,
    reply_key: replyKey(text),
  });
  set({ workdirInput: o.workdir });
  showOpened(o);
  toast("Forked into a new session that ends at that reply. The original is unchanged.", 5000);
}

// Fork just before one of the person's messages (`message` counts them from 0) and put it back in the box, to send it
// again, changed. The original session is left as it was.
// Send one of your earlier messages again, changed. `id` is its item in the chat, `message` its number (from 0) and
// `text` what it said.
// Fork: a new session that ends just before the message, and the new text sent there; the original is unchanged.
export async function editInFork(
  text: string,
  message: number,
  newText: string,
  side?: { session: string; busy: boolean },
) {
  const s = get();
  if (side ? side.busy : s.busy) return toast("Wait for the turn to finish, or press Stop, then edit.");
  const o = await call<Opened>("fork_before_message", { session_id: side ? side.session : s.sessionId, message, text });
  set({ workdirInput: o.workdir });
  showOpened(o);
  set({ draft: newText, suggestion: null });
  await send();
}

// Edit in place: this session goes back to just before the message (it and everything after it are dropped, the
// files the agent changed since put back where the undo history has them), and the new text is sent here.
export async function editInPlace(id: number, text: string, message: number, newText: string) {
  const s = get();
  if (s.busy || !s.worker) return toast("Wait for the turn to finish, or press Stop, then edit.");
  const at = s.items.findIndex((it) => it.id === id);
  if (at < 0) return;
  resetStream();
  set({ items: s.items.slice(0, at), suggestion: null });
  addMessage("user", newText);
  set((st) => ({ scrollDown: st.scrollDown + 1 }));
  setBusy(true);
  set({ waiting: activityLine(null) });
  try {
    await invoke("edit_message", { message, text, new_text: newText });
  } catch (e) {
    // Nothing was sent: the chat is as it was.
    setBusy(false);
    set({ items: s.items });
    addMessage("error", String(e));
  }
}

// The /fork command: go on in a copy of the whole conversation.
export async function forkCopy() {
  const s = get();
  if (!s.sessionId) return toast("Send a message first: there is nothing to fork yet.");
  if (s.busy) return toast("Wait for the turn to finish, or press Stop, then fork.");
  const o = await call<Opened>("fork_copy", { session_id: s.sessionId });
  set({ workdirInput: o.workdir });
  showOpened(o);
  toast("You are in a copy of the session now. The original is unchanged.", 5000);
}

// Open the bookmark's session and bring its reply into view (the transcript finds it and flashes it).
export async function openBookmark(b: Bookmark) {
  const s = get();
  if (s.sessionId === b.session_id && s.worker) showPage(null);
  else {
    try {
      await resume(b.session_id);
    } catch {
      return;
    }
  }
  set({ flash: { key: b.reply_key, turn: b.turn, nonce: Date.now() } });
}
