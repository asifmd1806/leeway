// Another conversation in a side panel tab, beside the open chat: a thread the chat started, or another chat of the
// project. It is drawn by the same transcript and message box as the main view (ChatColumn and Composer, inside a
// ChatScopeContext), from the conversation as saved so far, read again every few seconds. The box writes to that
// conversation without opening it; Open makes it the chat in the main view, where its approvals are answered.
// `bare` draws the conversation alone, with no head; `about` is an artifact the messages are about (the task's artifact
// dialog), named at the start of each message so the agent knows which file is meant.

import { useEffect, useMemo, useRef, useState } from "react";
import { TaskDone, TaskHead } from "@/components/bots/TaskHead";
import { Composer, type SideBox } from "@/components/chat/Composer";
import { ChatColumn } from "@/components/chat/Transcript";
import { ChatScopeContext, type ChatScope } from "@/components/chat/scope";
import { threadState } from "@/components/shell/Threads";
import { Button } from "@/components/ui/button";
import { asPerm } from "@/lib/permissions";
import type { Artifact, Doing, ForkParent, HistoryEntry, ModelChoice, Plan } from "@/lib/types";
import { call, historyItems, markSeen, resume, useApp, type Item } from "@/store/app";
import { invoke } from "@/lib/transport";
import { toast } from "@/store/toast";
import { useChatTitles } from "@/store/workbench";
import { activityLine } from "@/lib/activity";

interface SessionView {
  id: string;
  title?: string | null;
  history: HistoryEntry[];
  busy: boolean;
  waiting: boolean;
  doing?: Doing | null;
  thread_of?: ForkParent | null;
  project?: string | null;
  space?: string | null;
  provider: string;
  model: string;
  models: ModelChoice[];
  permission: string;
  plan?: Plan | null;
}

// A message on its way: shown until a read of the conversation that started after it was saved (`read`, the number of
// reads started by then) comes back.
interface Sent {
  text: string;
  read: number;
}

export function ChatTab({ id, bare, about }: { id: string; bare?: boolean; about?: Artifact }) {
  const [view, setView] = useState<SessionView | null>(null);
  const [error, setError] = useState("");
  const [draft, setDraft] = useState("");
  // Messages on their way, each shown until a read of the conversation that came after it was saved.
  const [sent, setSent] = useState<Sent[]>([]);
  const [switching, setSwitching] = useState(false);
  const [tick, setTick] = useState(0);
  const again = () => setTick((t) => t + 1);
  const started = useRef(0); // reads of the conversation started so far
  const applied = useRef(0); // a slow poll cannot replace a newer catalog or view
  const [reads, setReads] = useState(0); // the number of the last read that came back

  useEffect(() => {
    let live = true;
    const read = () => {
      const n = ++started.current;
      // Read every few seconds: a failure shows in the tab, not as a toast each time.
      return invoke<SessionView>("read_session", { id })
        .then((v) => {
          if (!live || n < applied.current) return;
          applied.current = n;
          setView(v);
          setReads((r) => Math.max(r, n));
          setError("");
          if (v.title)
            useChatTitles.setState((s) => (s.titles[id] === v.title ? s : { titles: { ...s.titles, [id]: v.title! } }));
        })
        .catch((e) => {
          if (!live || n < applied.current) return;
          applied.current = n;
          setError(String(e));
        });
    };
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
  useEffect(
    () => setSent((list) => (list.some((m) => m.read < reads) ? list.filter((m) => m.read >= reads) : list)),
    [reads],
  );
  const items = useMemo(
    () => [
      ...saved,
      ...sent.map((m, i) => ({ kind: "user", text: m.text, level: "normal", id: saved.length + 1 + i }) as Item),
    ],
    [saved, sent],
  );

  const busy = !!view && (view.busy || sent.length > 0);
  // On screen here, its news is seen: when the tab opens, and each time a turn ends while it is open.
  const ran = view?.busy;
  useEffect(() => {
    if (!ran) void markSeen(id);
  }, [id, ran]);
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
        plan: view.plan?.steps.length ? view.plan : null,
        replied: saved.some((i) => i.kind === "assistant" && !!i.text.trim()),
        bare: !!botChat,
        editInPlace: (text, message, newText) =>
          call("edit_session_message", { id, message, text, new_text: newText }).then(() => landed(show(newText))),
      },
    [view, busy, saved, botChat],
  );

  if (error) return <p className="m-3 text-[12.5px] text-text-3">{error}</p>;
  if (!view || !scope) return null;

  // Show `text` as sent, until the conversation as read again holds it.
  const show = (text: string) => {
    const m: Sent = { text, read: Infinity };
    setSent((list) => [...list, m]);
    return m;
  };
  const landed = (m: Sent) => {
    m.read = started.current;
    again();
  };
  // A message into the conversation: a new turn, or, while one runs, into it.
  const sendText = (said: string, spoken = false, back = false) => {
    const text = about ? `About “${about.title}” (artifact ${about.id}): ${said}` : said;
    const m = show(text);
    call("send_to_session", { id, text, spoken })
      .then(() => landed(m))
      .catch((e) => (setSent((list) => list.filter((x) => x !== m)), back && setDraft(said), toast(String(e))));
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
    space: view.space || null,
    model: view.model ? { provider: view.provider, model: view.model } : null,
    models: view.models,
    switching,
    refreshModels: again,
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
          waiting={busy && !view.waiting ? activityLine(view.doing) : null}
          thread={!!view.thread_of}
          scrollDown={items.length}
          flash={null}
          historyEnd={0}
          head={
            bare
              ? () => null
              : botChat
                ? (scrolled) => (
                    <TaskHead
                      id={id}
                      chat={botChat}
                      title={view.title || useChatTitles.getState().titles[id] || "Task"}
                      brief={brief}
                      plan={view.plan?.steps.length ? view.plan : null}
                      busy={busy}
                      scrolled={scrolled}
                    />
                  )
                : undefined
          }
        />
        {botChat && !bare && <TaskDone id={id} chat={botChat} busy={busy} changed={again} />}
        <Composer side={box} />
      </div>
    </ChatScopeContext.Provider>
  );
}
