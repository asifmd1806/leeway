import { ArrowUpRight, Hash, MessageSquare, Plus, RefreshCw, Send, Users, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { BotPicture } from "@/components/bots/BotPicture";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { invoke } from "@/lib/transport";
import type { Bot } from "@/lib/types";
import { resume, useApp } from "@/store/app";

interface ChannelMessage {
  id: string;
  author: string;
  target?: string | null;
  text: string;
  t: number;
  parent_id?: string | null;
  delivery?: "pending" | "submitted" | "uncertain" | null;
  task_id?: string | null;
  operation_id?: string | null;
  task_status?: string | null;
}
interface Channel {
  id: string;
  name: string;
  description?: string;
  participants: string[];
  messages: ChannelMessage[];
}

const chronological = (messages: ChannelMessage[]) => [...messages].sort((a, b) => a.t - b.t);
const clock = (t: number) =>
  new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" }).format(t * 1000);
const day = (t: number) => new Intl.DateTimeFormat(undefined, { dateStyle: "medium" }).format(t * 1000);
const field = "rounded-md border border-border bg-bg px-3 py-2 text-sm outline-none focus:border-text-2";

function Message({
  message,
  name,
  bot,
  children,
}: {
  message: ChannelMessage;
  name: (id: string) => string;
  bot?: Bot;
  children?: React.ReactNode;
}) {
  const person = message.author === "person";
  const author = person ? "You" : name(message.author);
  const uncertain =
    person &&
    (message.delivery === "pending" ||
      message.delivery === "uncertain" ||
      message.task_status?.startsWith("uncertain"));
  const needsAttention = person && message.task_status === "waiting on you";
  const active = person && message.task_status === "working";
  const stopped =
    person &&
    (message.task_status === "failed" ||
      message.task_status === "stopped" ||
      message.task_status === "turn finished · no channel result");
  return (
    <article className="group flex gap-3 rounded-md px-3 py-2.5 hover:bg-side">
      {person ? (
        <span className="flex size-9 shrink-0 items-center justify-center rounded-md bg-text text-xs font-semibold text-bg">
          Y
        </span>
      ) : (
        <BotPicture name={author} picture={bot?.picture} size="pick" />
      )}
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-baseline gap-2">
          <span className="text-sm font-semibold">{author}</span>
          <time className="text-[11px] text-text-3" dateTime={new Date(message.t * 1000).toISOString()}>
            {clock(message.t)}
          </time>
          {person && message.task_id && (
            <Button
              variant="ghost"
              size="icon"
              className="ml-auto size-6 text-text-3"
              title="Open linked task"
              aria-label="Open linked task"
              onClick={() => void resume(message.task_id!)}
            >
              <ArrowUpRight className="size-3.5" />
            </Button>
          )}
        </div>
        <p className="my-1 whitespace-pre-wrap break-words text-sm leading-relaxed">
          {message.target && (
            <>
              <span className="font-medium text-text-2">@{name(message.target)}</span>{" "}
            </>
          )}
          {message.text}
        </p>
        {uncertain ? (
          <p className="my-1 text-xs text-text-2" role="status">
            Delivery uncertain. Check linked task before sending again.
          </p>
        ) : needsAttention || active || stopped ? (
          <p className="my-1 text-xs text-text-3" role="status">
            {message.task_status}
          </p>
        ) : null}
        {children}
      </div>
    </article>
  );
}

function Composer({
  value,
  change,
  send,
  label,
  busy,
  members,
  target,
  pickTarget,
}: {
  value: string;
  change: (value: string) => void;
  send: () => void;
  label: string;
  busy: boolean;
  members: { id: string; name: string }[];
  target: string;
  pickTarget: (id: string) => void;
}) {
  return (
    <div className="rounded-lg border border-border-strong bg-bg focus-within:border-text-2">
      <textarea
        aria-label={label}
        placeholder={label}
        rows={3}
        value={value}
        disabled={busy}
        onChange={(e) => change(e.target.value)}
        onKeyDown={(e) => {
          if ((e.ctrlKey || e.metaKey) && e.key === "Enter" && value.trim() && !busy) {
            e.preventDefault();
            send();
          }
        }}
        className="block w-full resize-y rounded-t-lg bg-transparent px-3 py-3 text-sm outline-none"
      />
      <div className="flex items-center justify-between gap-2 border-t border-border px-3 py-2">
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <select
            aria-label="Mention a bot"
            className="max-w-full rounded border border-border bg-bg px-2 py-1 text-xs"
            value={target}
            disabled={busy}
            onChange={(e) => pickTarget(e.target.value)}
          >
            <option value="">Discussion only</option>
            {members.map((bot) => (
              <option key={bot.id} value={bot.id}>
                @{bot.name}
              </option>
            ))}
          </select>
          <span className="text-xs text-text-3">
            {target ? "Assign one bot · first result posted here" : "No bots notified"}
          </span>
        </div>
        <Button variant="primary" disabled={busy || !value.trim()} onClick={send}>
          <Send className="size-3.5" /> {target ? "Send task" : "Send"}
        </Button>
      </div>
    </div>
  );
}

export function ChannelsPage() {
  const bots = useApp((s) => s.bots);
  const [channels, setChannels] = useState<Channel[]>([]);
  const [selected, setSelected] = useState("");
  const [thread, setThread] = useState("");
  const [editor, setEditor] = useState<"create" | "participants" | null>(null);
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [members, setMembers] = useState<string[]>([]);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [targets, setTargets] = useState<Record<string, string>>({});
  const operations = useRef<Record<string, string>>({});
  const submitting = useRef(false);
  const refreshVersion = useRef(0);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const history = useRef<HTMLDivElement>(null);
  const nameInput = useRef<HTMLInputElement>(null);
  const repliesPane = useRef<HTMLDivElement>(null);
  const room = channels.find((c) => c.id === selected);
  const locals = bots.filter((b) => b.workdir.kind !== "ssh");
  const mentionable = locals.filter((b) => room?.participants.includes(b.id) && !b.paused);
  const botName = (id: string) => bots.find((b) => b.id === id)?.name ?? "Removed bot";
  const rootMessages = chronological((room?.messages ?? []).filter((m) => !m.parent_id));
  const parent = rootMessages.find((m) => m.id === thread);
  const replies = chronological((room?.messages ?? []).filter((m) => m.parent_id === thread));
  const draft = (id: string) => drafts[id] ?? "";
  const change = (id: string, value: string) => setDrafts((old) => ({ ...old, [id]: value }));

  const refresh = async () => {
    const version = ++refreshVersion.current;
    try {
      const rows = await invoke<Channel[]>("list_bot_channels");
      if (submitting.current || version !== refreshVersion.current) return;
      setChannels(rows);
      setSelected((id) => (rows.some((c) => c.id === id) ? id : (rows[0]?.id ?? "")));
      setError("");
    } catch (e) {
      setError(String(e));
    }
  };
  useEffect(() => {
    void refresh();
  }, []);
  useEffect(() => {
    const timer = window.setInterval(() => {
      if (!submitting.current && document.visibilityState === "visible") void refresh();
    }, 3000);
    return () => window.clearInterval(timer);
  }, []);
  // Scroll when opening a different conversation, not while reading older messages.
  useEffect(() => {
    if (history.current) history.current.scrollTop = history.current.scrollHeight;
  }, [selected]);
  useEffect(() => {
    if (repliesPane.current) repliesPane.current.scrollTop = repliesPane.current.scrollHeight;
  }, [thread]);

  const run = async (operation: () => Promise<void>) => {
    if (submitting.current) return;
    submitting.current = true;
    refreshVersion.current++;
    setBusy(true);
    setError("");
    try {
      await operation();
    } catch (e) {
      setError(String(e));
    } finally {
      submitting.current = false;
      setBusy(false);
    }
  };
  const store = (c: Channel) => {
    setChannels((previous) =>
      previous.some((old) => old.id === c.id) ? previous.map((old) => (old.id === c.id ? c : old)) : [...previous, c],
    );
    setSelected(c.id);
  };
  const select = (id: string) => {
    setSelected(id);
    setThread("");
    setEditor(null);
    setError("");
  };
  const edit = (mode: "create" | "participants") => {
    setEditor(mode);
    setName("");
    setDescription("");
    setMembers(
      mode === "participants" ? (room?.participants.filter((id) => locals.some((b) => b.id === id)) ?? []) : [],
    );
  };
  const saveEditor = () =>
    run(async () => {
      if (editor === "participants" && room) {
        store(await invoke<Channel>("update_bot_channel_participants", { id: room.id, participants: members }));
      } else if (editor === "create") {
        store(await invoke<Channel>("create_bot_channel", { name, description }));
        setThread("");
      }
      setEditor(null);
    });
  const post = (parentId?: string) =>
    run(async () => {
      if (!room) return;
      const key = parentId ?? room.id;
      const target = targets[key] || null;
      const operation = target
        ? (operations.current[key] ??= Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) =>
            b.toString(16).padStart(2, "0"),
          ).join(""))
        : undefined;
      try {
        store(
          await invoke<Channel>("post_bot_channel_note", {
            id: room.id,
            text: draft(key),
            parent_id: parentId ?? null,
            target,
            send_as_task: !!target,
            operation_id: operation,
          }),
        );
      } catch (e) {
        if (target)
          throw new Error(
            `${e} · Refresh/check existing task before taking action. Retrying the same request will not create another task.`,
          );
        throw e;
      }
      delete operations.current[key];
      setTargets((old) => ({ ...old, [key]: "" }));
      change(key, "");
      requestAnimationFrame(() => {
        const pane = parentId ? repliesPane.current : history.current;
        if (pane) pane.scrollTop = pane.scrollHeight;
      });
    });

  return (
    <section className="flex min-h-0 flex-1 flex-col bg-bg">
      {error && (
        <p role="alert" className="m-0 border-b border-border bg-side px-5 py-2 text-sm">
          {error}
        </p>
      )}
      <div className="flex min-h-0 flex-1 flex-col md:flex-row">
        <aside
          aria-label="Channel list"
          className="flex max-h-40 shrink-0 flex-col gap-2 overflow-y-auto border-b border-border bg-side p-3 md:max-h-none md:w-52 md:border-b-0 md:border-r lg:w-60"
        >
          <div className="flex items-center justify-between px-2">
            <h2 className="m-0 text-sm font-semibold text-text-2">Channels</h2>
            <div className="flex items-center gap-0.5">
              <Button
                variant="ghost"
                size="icon"
                aria-label="Refresh channels"
                onClick={() => void refresh()}
                disabled={busy}
              >
                <RefreshCw />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                aria-label="Create channel"
                onClick={() => edit("create")}
                disabled={busy}
              >
                <Plus />
              </Button>
            </div>
          </div>
          <nav aria-label="Channels" className="flex flex-col gap-1">
            {channels.map((c) => (
              <button
                type="button"
                key={c.id}
                aria-current={c.id === selected ? "page" : undefined}
                onClick={() => select(c.id)}
                disabled={busy}
                className={`flex items-center gap-2 truncate rounded-md px-3 py-2 text-left text-sm hover:bg-bg ${c.id === selected ? "bg-bg font-semibold text-text" : "text-text-2"}`}
              >
                <Hash className="size-4 shrink-0 text-text-3" />
                <span className="truncate">{c.name}</span>
              </button>
            ))}
          </nav>
          <p className="mt-auto px-2 text-xs leading-relaxed text-text-3">
            Named conversations and threads are saved on this computer.
          </p>
        </aside>
        {!room ? (
          <div className="flex flex-1 flex-col items-center justify-center gap-3 p-8 text-center">
            <Hash className="size-8 text-text-3" />
            <h2 className="m-0 font-semibold">Start a conversation</h2>
            <p className="m-0 max-w-sm text-sm text-text-3">
              Create a channel to organize a discussion. Post messages and reply in threads.
            </p>
            <Button variant="primary" onClick={() => edit("create")}>
              Create channel
            </Button>
          </div>
        ) : (
          <>
            <main className={`flex min-h-0 min-w-0 flex-1 flex-col ${parent ? "max-md:hidden" : ""}`}>
              <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border px-5 py-3">
                <div className="min-w-0">
                  <h2 className="m-0 truncate text-base font-semibold"># {room.name}</h2>
                  <p className="m-0 text-xs text-text-3">
                    {room.description || `${rootMessages.length} ${rootMessages.length === 1 ? "message" : "messages"}`}
                  </p>
                </div>
                <Button variant="ghost" onClick={() => edit("participants")} disabled={busy}>
                  <Users /> {room.participants.length + 1} {room.participants.length === 0 ? "member" : "members"}
                </Button>
              </div>
              <div ref={history} className="min-h-0 flex-1 overflow-y-auto px-3 py-4">
                {!rootMessages.length && (
                  <div className="p-4 text-sm text-text-3">
                    This is the beginning of #{room.name}. Write the first message below.
                  </div>
                )}
                {rootMessages.map((m, i) => {
                  const count = room.messages.filter((r) => r.parent_id === m.id).length;
                  return (
                    <div key={m.id}>
                      {(i === 0 || day(rootMessages[i - 1].t) !== day(m.t)) && (
                        <div className="my-3 flex items-center gap-2 text-xs text-text-3">
                          <span className="h-px flex-1 bg-border" />
                          {day(m.t)}
                          <span className="h-px flex-1 bg-border" />
                        </div>
                      )}
                      <Message message={m} name={botName} bot={bots.find((b) => b.id === m.author)}>
                        <Button
                          variant="ghost"
                          className="mt-1 h-auto gap-1.5 px-1 py-1 text-xs text-text-2"
                          onClick={() => setThread(m.id)}
                          aria-label={
                            count ? `Open thread with ${count} ${count === 1 ? "reply" : "replies"}` : "Reply in thread"
                          }
                        >
                          <MessageSquare className="size-3.5" />{" "}
                          {count ? `${count} ${count === 1 ? "reply" : "replies"}` : "Reply in thread"}
                        </Button>
                      </Message>
                    </div>
                  );
                })}
              </div>
              <div className="p-4">
                <Composer
                  value={draft(room.id)}
                  change={(v) => change(room.id, v)}
                  send={() => void post()}
                  label={`Message #${room.name}`}
                  busy={busy}
                  members={mentionable}
                  target={targets[room.id] ?? ""}
                  pickTarget={(id) => setTargets((old) => ({ ...old, [room.id]: id }))}
                />
              </div>
            </main>
            {parent && (
              <aside
                aria-label="Thread"
                className="flex min-h-0 min-w-0 flex-1 shrink-0 flex-col border-t border-border md:flex-none md:w-[340px] md:border-l md:border-t-0 lg:w-[400px]"
              >
                <div className="flex items-center justify-between border-b border-border px-4 py-3">
                  <div>
                    <h2 className="m-0 text-sm font-semibold">Thread</h2>
                    <p className="m-0 text-xs text-text-3"># {room.name}</p>
                  </div>
                  <Button variant="ghost" size="icon" aria-label="Close thread" onClick={() => setThread("")}>
                    <X />
                  </Button>
                </div>
                <div ref={repliesPane} className="min-h-0 flex-1 overflow-y-auto p-3">
                  <Message message={parent} name={botName} bot={bots.find((b) => b.id === parent.author)} />
                  <div className="my-2 flex items-center gap-2 px-3 text-xs text-text-3">
                    {replies.length} {replies.length === 1 ? "reply" : "replies"}
                    <span className="h-px flex-1 bg-border" />
                  </div>
                  {replies.map((m) => (
                    <Message key={m.id} message={m} name={botName} bot={bots.find((b) => b.id === m.author)} />
                  ))}
                </div>
                <div className="p-3">
                  <Composer
                    value={draft(parent.id)}
                    change={(v) => change(parent.id, v)}
                    send={() => void post(parent.id)}
                    label="Reply in thread"
                    busy={busy}
                    members={mentionable}
                    target={targets[parent.id] ?? ""}
                    pickTarget={(id) => setTargets((old) => ({ ...old, [parent.id]: id }))}
                  />
                </div>
              </aside>
            )}
          </>
        )}
      </div>
      <Dialog
        open={editor !== null}
        onClose={() => {
          if (!busy) setEditor(null);
        }}
        title={editor === "create" ? "Create channel" : "Channel details"}
        initialFocus={editor === "create" ? nameInput : undefined}
        footer={
          <>
            <Button variant="ghost" disabled={busy} onClick={() => setEditor(null)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              disabled={busy || (editor === "create" && !name.trim())}
              onClick={() => void saveEditor()}
            >
              {editor === "create" ? "Create channel" : "Save members"}
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-4">
          {editor === "create" ? (
            <>
              <label className="flex flex-col gap-1 text-sm font-medium">
                Channel name
                <input
                  ref={nameInput}
                  aria-label="Channel name"
                  className={field}
                  value={name}
                  maxLength={80}
                  onChange={(e) => setName(e.target.value)}
                  placeholder="project-updates"
                />
              </label>
              <label className="flex flex-col gap-1 text-sm font-medium">
                <span>
                  Description <span className="font-normal text-text-3">(optional)</span>
                </span>
                <textarea
                  aria-label="Channel description"
                  className={field}
                  value={description}
                  maxLength={500}
                  rows={3}
                  onChange={(e) => setDescription(e.target.value)}
                  placeholder="What is this channel for?"
                />
              </label>
            </>
          ) : (
            <div className="flex flex-col gap-4">
              <div className="border-b border-border pb-3">
                <h3 className="m-0 text-sm font-semibold"># {room?.name}</h3>
                <p className="my-1 whitespace-pre-wrap break-words text-sm text-text-3">
                  {room?.description || "No description."}
                </p>
              </div>
              <div className="flex flex-col gap-2">
                <span className="text-sm font-medium">Members</span>
                <p className="m-0 text-xs text-text-3">
                  You are always included. Local bot members can get explicitly assigned tasks; joining does not grant
                  channel history or start work.
                </p>
                <div className="flex items-center justify-between rounded border border-border px-3 py-2 text-sm">
                  <span>You</span>
                  <span className="text-xs text-text-3">Owner</span>
                </div>
                {locals.map((b) => (
                  <label key={b.id} className="flex items-center gap-2 rounded border border-border px-3 py-2 text-sm">
                    <BotPicture name={b.name} picture={b.picture} size="sm" />
                    <span className="flex-1">{b.name}</span>
                    <input
                      type="checkbox"
                      checked={members.includes(b.id)}
                      onChange={(e) =>
                        setMembers((old) => (e.target.checked ? [...old, b.id] : old.filter((id) => id !== b.id)))
                      }
                      aria-label={b.name}
                    />
                  </label>
                ))}
                {(room?.participants ?? [])
                  .filter((id) => !locals.some((b) => b.id === id))
                  .map((id) => (
                    <p key={id} className="m-0 text-xs text-text-3">
                      {botName(id)} · unavailable
                    </p>
                  ))}
              </div>
            </div>
          )}
          {error && (
            <p role="alert" className="m-0 text-xs text-text-2">
              {error}
            </p>
          )}
        </div>
      </Dialog>
    </section>
  );
}
