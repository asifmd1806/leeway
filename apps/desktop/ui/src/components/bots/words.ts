// A bot's threads are its tasks: the words a chat view uses for them when the conversation is a bot's.

import { useScoped } from "@/components/chat/scope";
import { useApp } from "@/store/app";

// Whether the conversation in view (the main one, or the side panel's) is a bot's chat or one of its tasks.
export function useInBot(): boolean {
  const session = useScoped(
    (c) => c.sessionId,
    (s) => s.sessionId,
  );
  const parent = useScoped(
    (c) => c.threadOf?.id ?? null,
    (s) => s.threadOf?.id ?? null,
  );
  return useApp((s) => s.bots.some((b) => !!b.chat && (b.chat === session || b.chat === parent)));
}

// "task" in a bot's conversation, "thread" elsewhere.
export const threadWord = (bot: boolean) => (bot ? "task" : "thread");
