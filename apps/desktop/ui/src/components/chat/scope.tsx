// Which conversation a chat view shows. The main view shows the open session (the app store); a side panel tab shows
// another one, read from the backend. The same transcript and message box draw both, and read what differs from here.

import { createContext, useContext } from "react";
import type { ForkParent, Plan } from "@/lib/types";
import { useApp, type AppState } from "@/store/app";

export interface ChatScope {
  sessionId: string;
  busy: boolean;
  threadOf: ForkParent | null;
  plan: Plan | null;
  replied: boolean;
  // Messages without their action buttons (copy, fork, bookmark, edit): a bot's task in the side panel.
  bare?: boolean;
  // Send one of the person's messages again, changed, in this conversation (Edit in place).
  editInPlace: (text: string, message: number, newText: string) => Promise<void>;
}

export const ChatScopeContext = createContext<ChatScope | null>(null);

// The side panel's conversation, or null in the main view.
export function useSideScope(): ChatScope | null {
  return useContext(ChatScopeContext);
}

// `side` from the side panel's conversation, `main` from the open session otherwise.
export function useScoped<T>(side: (s: ChatScope) => T, main: (s: AppState) => T): T {
  const scope = useContext(ChatScopeContext);
  const fromStore = useApp(main);
  return scope ? side(scope) : fromStore;
}
