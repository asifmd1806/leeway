// Another conversation in a side panel tab, beside the open chat: a thread the chat started, or another chat of the
// project. It is drawn by the same transcript and message box as the main view (ChatColumn and Composer, inside a
// ChatScopeContext), from the conversation as saved so far, read again every few seconds. The box writes to that
// conversation without opening it; Open makes it the chat in the main view, where its approvals are answered.

import { useEffect, useMemo, useState } from "react";
import { TaskHead } from "@/components/bots/TaskHead";
import { Composer, type SideBox } from "@/components/chat/Composer";
import { ChatColumn } from "@/components/chat/Transcript";
import { ChatScopeContext, type ChatScope } from "@/components/chat/scope";
import { threadState } from "@/components/shell/Threads";
import { Button } from "@/components/ui/button";
import { asPerm } from "@/lib/permissions";
import type { ForkParent, HistoryEntry, ModelChoice, Plan } from "@/lib/types";
import { call, historyItems, resume, useApp, type Item } from "@/store/app";
import { toast } from "@/store/toast";
import { useChatTitles } from "@/store/workbench";

interface SessionView {
  id: string;
  title?: string | null;
  history: HistoryEntry[];
  busy: boolean;
  waiting: boolean;
  thread_of?: ForkParent | null;
  project?: string | null;
  provider: string;
  model: string;
  models: ModelChoice[];
  permission: string;
  plan?: Plan | null;
}

export function ChatTab({ id }: { id: string }) {
  const [view, setView] = useState<SessionView | null>(null);
  const [error, setError] = useState("");
  const [draft, setDraft] = useState("");
  const [sent, setSent] = useState<string | null>(null); // a message on its way, shown until the transcript has it
  const [switching, setSwitching] = useState(false);
  const [tick, setTick] = useState(0);
  const again = () => setTick((t) => t + 1);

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

  // The transcript's items, numbered from 1 so a re-read keeps each one's place (and only new ones ease in).
  const saved = useMemo(
    () => (view ? historyItems(view.history).map((it, i) => ({ ...it, id: i + 1 }) as Item) : []),
    [view?.history.length, view?.id],
  );
  useEffect(() => setSent(null), [saved.length]);
  const items = useMemo(
    () => (sent ? [...saved, { kind: "user", text: sent, level: "normal", id: saved.length + 1 } as Item] : saved),
    [saved, sent],
  );

  const busy = !!view && (view.busy || !!sent);
  // A bot's task: the side panel shows its own head (see TaskHead) in place of the goal card.
  const botChat = useApp((s) => {
    const parent = view?.thread_of?.id;
    return parent && s.bots.some((b) => b.chat === parent) ? parent : null;
  });
  // What the task was asked to do: the brief it was started with, or the person's first message for one they added.
  const brief = useMemo(() => {
    const first = saved.find((i) => i.kind === "from_parent") || saved.find((i) => i.kind === "user");
    return first && "text" in first ? first.text : null;
  }, [saved]);
  const scope = useMemo<ChatScope | null>(
    () =>
      view && {
        sessionId: view.id,
        busy,
        threadOf: view.thread_of || null,
        plan: view.plan && view.plan.steps.length ? view.plan : null,
        replied: saved.some((i) => i.kind === "assistant" && !!i.text.trim()),
        bare: !!botChat,
        editInPlace: (text, message, newText) =>
          call("edit_session_message", { id, message, text, new_text: newText }).then(() => (setSent(newText), again())),
      },
    [view, busy, saved, botChat],
  );

  if (error) return <p className="m-3 text-[12.5px] text-text-3">{error}</p>;
  if (!view || !scope) return null;

  // A message into the conversation: a new turn, or, while one runs, into it.
  const sendText = (text: string, spoken = false, back = false) => {
    setSent(text);
    call("send_to_session", { id, text, spoken })
      .then(again)
      .catch((e) => (setSent(null), back && setDraft(text), toast(String(e))));
  };
  const box: SideBox = {
    session: id,
    draft,
    setDraft,
    busy,
    send: () => {
      const text = draft.trim();
      if (!text || busy) return;
      setDraft("");
      sendText(text, false, true);
    },
    sendText: (text, spoken) => sendText(text, spoken),
    stop: () => void call("stop_session", { id }).then(again, (e) => toast(String(e))),
    project: view.project || null,
    model: view.model ? { provider: view.provider, model: view.model } : null,
    models: view.models,
    switching,
    pickModel: (value) => {
      if (value === `${view.provider}/${view.model}`) return;
      setSwitching(true);
      call("set_session_model", { id, model: value })
        .then(again, (e) => toast(String(e)))
        .finally(() => setSwitching(false));
    },
    perm: asPerm(view.permission),
    setPerm: (mode) => void call("set_session_permission", { id, mode }).then(again, (e) => toast(String(e))),
  };

  return (
    <ChatScopeContext.Provider value={scope}>
      <div className="flex h-full min-h-0 flex-col">
        {view.waiting && (
          <div className="flex shrink-0 items-center gap-2 border-b border-border px-3 py-1.5 font-ui">
            <span className="min-w-0 flex-1 truncate text-[12.5px] font-semibold">{threadState("waiting")}</span>
            <Button size="sm" variant="ghost" onClick={() => void resume(id).catch((e) => toast(String(e)))}>
              Open to answer
            </Button>
          </div>
        )}
        <ChatColumn
          items={items}
          busy={busy}
          waiting={busy && !view.waiting ? "Working" : null}
          thread={!!view.thread_of}
          scrollDown={items.length}
          flash={null}
          historyEnd={0}
          head={
            botChat
              ? (scrolled) => (
                  <TaskHead
                    id={id}
                    chat={botChat}
                    title={view.title || useChatTitles.getState().titles[id] || "Task"}
                    brief={brief}
                    plan={view.plan && view.plan.steps.length ? view.plan : null}
                    busy={busy}
                    scrolled={scrolled}
                    changed={again}
                  />
                )
              : undefined
          }
        />
        <Composer side={box} />
      </div>
    </ChatScopeContext.Provider>
  );
}
