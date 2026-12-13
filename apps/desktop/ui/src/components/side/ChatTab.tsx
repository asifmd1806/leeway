// Another conversation in a side panel tab, beside the open chat: a thread the chat started, or another chat of the
// project. It shows the transcript as saved so far (read again every few seconds) and has a message box that writes to
// that conversation without opening it. Open makes it the chat in the main view, where its approvals are answered.

import { ArrowUp } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { SideTranscript } from "@/components/chat/Transcript";
import { useFollow } from "@/components/chat/follow";
import { threadState } from "@/components/shell/Threads";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import type { HistoryEntry } from "@/lib/types";
import { call, historyItems, resume } from "@/store/app";
import { toast } from "@/store/toast";
import { useChatTitles } from "@/store/workbench";

interface SessionView {
  id: string;
  title?: string | null;
  history: HistoryEntry[];
  busy: boolean;
  waiting: boolean;
  thread_of?: { id: string; title?: string | null } | null;
}

export function ChatTab({ id }: { id: string }) {
  const [view, setView] = useState<SessionView | null>(null);
  const [error, setError] = useState("");
  const [draft, setDraft] = useState("");
  const [tick, setTick] = useState(0);
  const scroller = useRef<HTMLDivElement>(null);
  const follow = useFollow(scroller);

  useEffect(() => {
    let live = true;
    const read = () =>
      call<SessionView>("read_session", { id })
        .then((v) => {
          if (!live) return;
          setView(v);
          setError("");
          if (v.title) useChatTitles.setState((s) => (s.titles[id] === v.title ? s : { titles: { ...s.titles, [id]: v.title! } }));
        })
        .catch((e) => live && setError(String(e)));
    void read();
    const timer = window.setInterval(read, 2500);
    return () => {
      live = false;
      window.clearInterval(timer);
    };
  }, [id, tick]);

  const items = useMemo(() => (view ? historyItems(view.history) : []), [view?.history.length, view?.id]);
  useLayoutEffect(() => follow.jump(), [items.length, view?.busy]);

  const send = () => {
    const text = draft.trim();
    if (!text) return;
    setDraft("");
    call("send_to_session", { id, text })
      .then(() => setTick((t) => t + 1))
      .catch((e) => (setDraft(text), toast(String(e))));
  };

  if (error) return <p className="m-3 text-[12.5px] text-text-3">{error}</p>;
  if (!view) return null;
  const state = view.waiting ? "waiting" : view.busy ? "working" : "";
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 items-center gap-2 border-b border-border px-3 py-1.5">
        <span className="min-w-0 flex-1 truncate text-[12px] text-text-3">{state && threadState(state)}</span>
        <Tip label="Open it as the main chat">
          <Button size="sm" variant="ghost" onClick={() => void resume(id).catch((e) => toast(String(e)))}>
            Open
          </Button>
        </Tip>
      </div>
      <div
        ref={scroller}
        {...follow.props}
        className="flex min-h-0 flex-1 flex-col gap-3.5 overflow-y-auto px-3.5 py-3 font-chat text-chat leading-[var(--leading)]"
      >
        <SideTranscript items={items} from={view.thread_of ? view.thread_of.title || null : null} />
        {view.busy && !view.waiting && <div className="wait-dots font-ui text-[12.5px] text-text-3">Working</div>}
      </div>
      {view.waiting ? (
        <p className="m-0 shrink-0 border-t border-border px-3.5 py-2.5 text-[12.5px] text-text-2">Waiting on you. Open it to answer.</p>
      ) : (
        <form
          className="flex shrink-0 items-end gap-2 border-t border-border p-2.5"
          onSubmit={(e) => {
            e.preventDefault();
            send();
          }}
        >
          <textarea
            aria-label={`Message ${view.title || "this conversation"}`}
            rows={1}
            placeholder="Message"
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                send();
              }
            }}
            className="max-h-32 min-h-[34px] flex-1 resize-none rounded-md border border-border-strong bg-bg px-2.5 py-[7px] text-[13px] text-text outline-none focus:border-text"
          />
          <Button type="submit" variant="primary" size="round" aria-label="Send" disabled={!draft.trim()}>
            <ArrowUp />
          </Button>
        </form>
      )}
    </div>
  );
}
