// Finding a spoken turn's reply in the bot's chat as saved (store/talk.ts reads the chat back after each turn).

import type { HistoryEntry } from "./types";

// What a turn's message starts: the person's own message (one said or typed, or several joined into a running turn),
// a report from a thread or a message from another bot. A reply ends at the next of these.
const starts = (e: HistoryEntry) => e.kind === "user" || e.kind === "report" || e.kind === "from_parent";

// The reply to `text` as saved so far: the assistant's words after the last message of the person's that holds it,
// up to the next message. So an answer to an earlier turn, or to a report that woke the bot, is never taken for it,
// and a chat that was compacted since still finds it. Null while the message isn't in the chat yet.
export function replyTo(history: HistoryEntry[], text: string): string | null {
  const said = text.trim();
  let at = -1;
  for (let i = history.length - 1; i >= 0; i--) {
    const e = history[i];
    if (e.kind === "user" && (e.text || "").includes(said)) {
      at = i;
      break;
    }
  }
  if (at < 0) return null;
  const parts: string[] = [];
  for (const e of history.slice(at + 1)) {
    if (starts(e)) break;
    if (e.kind === "assistant" && (e.text || "").trim()) parts.push((e.text || "").trim());
  }
  return parts.join("\n\n");
}
