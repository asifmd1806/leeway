import { ArrowUp, ArrowUpRight, Hash, MessageSquare, Plus, RefreshCw, SmilePlus, Users, X } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { BotPicture } from "@/components/bots/BotPicture";
import { Button } from "@/components/ui/button";
import { composerInput, composerShell } from "@/components/ui/composer";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { Dialog } from "@/components/ui/dialog";
import { Menu, MenuContent, MenuItem, MenuTrigger } from "@/components/ui/menu";
import { invoke } from "@/lib/transport";
import type { Bot } from "@/lib/types";
import {
  editMentions,
  emptyMentionDraft,
  mentionQuery,
  mentionRecipients,
  selectMention,
  type MentionDraft,
} from "@/lib/channelMentions";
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
  mentions?: { targets: string[]; channel: boolean; required: boolean } | null;
  assignments?: {
    bot: string;
    task: string;
    delivery: string;
    status?: string;
    outcome?: string;
    interaction?: boolean;
  }[];
  reactions?: { bot: string; emoji: string }[];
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
const field = "control-field px-3 py-2 text-sm outline-none";

function Message({
  message,
  name,
  bot,
  children,
  react,
}: {
  message: ChannelMessage;
  name: (id: string) => string;
  bot?: Bot;
  children?: React.ReactNode;
  react?: (emoji: string) => void;
}) {
  const person = message.author === "person";
  const tasks = (message.assignments ?? []).filter((a) => !a.interaction);
  const reactions = Object.entries(
    (message.reactions ?? []).reduce<Record<string, string[]>>((all, r) => {
      (all[r.emoji] ??= []).push(r.bot);
      return all;
    }, {}),
  );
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
    <article className="group flex gap-3 rounded-md px-3 py-2 hover:bg-side">
      {person ? (
        <span className="flex size-9 shrink-0 items-center justify-center rounded-full bg-text text-sm font-semibold text-bg">
          Y
        </span>
      ) : (
        <BotPicture name={author} picture={bot?.picture} size="pick" />
      )}
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-baseline gap-2">
          <span className="text-[14px] font-[650]">{author}</span>
          <time className="text-[12px] tabular-nums text-text-3" dateTime={new Date(message.t * 1000).toISOString()}>
            {clock(message.t)}
          </time>
          {person && message.mentions && !!tasks.length && (
            <Menu>
              <MenuTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  className="ml-auto size-6 text-text-3"
                  title="Linked tasks"
                  aria-label="Linked tasks"
                >
                  <ArrowUpRight className="size-3.5" />
                </Button>
              </MenuTrigger>
              <MenuContent>
                {tasks.map((a) => (
                  <MenuItem key={a.task} onSelect={() => void resume(a.task)}>
                    Open @{name(a.bot)}’s task
                  </MenuItem>
                ))}
              </MenuContent>
            </Menu>
          )}
          {react && (
            <Menu>
              <MenuTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  className="ml-auto size-6 text-text-3"
                  title="Add reaction"
                  aria-label="Add reaction"
                >
                  <SmilePlus className="size-4" />
                </Button>
              </MenuTrigger>
              <MenuContent>
                {["👍", "👎", "✅", "❤️", "🎉", "👀"].map((emoji) => (
                  <MenuItem key={emoji} onSelect={() => react(emoji)}>
                    {emoji}
                  </MenuItem>
                ))}
              </MenuContent>
            </Menu>
          )}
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
        <p className="my-1 whitespace-pre-wrap break-words text-message">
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
        {person &&
          message.assignments?.map((a) => {
            const status = a.outcome ?? a.status ?? "";
            if (a.interaction) {
              if (["done", "no reply", "reacted"].includes(status)) return null;
              if (a.delivery === "queued" || status === "working") return null;
              return status ? (
                <p key={a.task} className="my-1 text-xs text-text-3" role="status">
                  @{name(a.bot)} ·{" "}
                  {a.delivery === "uncertain" ? "Delivery uncertain. Review before sending again." : status}
                </p>
              ) : null;
            }
            const unresolved = a.delivery !== "submitted" || status.startsWith("uncertain");
            if (!unresolved && ["done", "no reply", "turn finished", "completed"].includes(status)) return null;
            if (!unresolved && !status) return null;
            return (
              <p key={a.task} className="my-1 text-xs text-text-3" role="status">
                @{name(a.bot)} · {unresolved ? "Delivery uncertain. Check linked task before sending again." : status}
              </p>
            );
          })}
        {!!reactions.length && (
          <div className="flex flex-wrap gap-1 pt-1">
            {reactions.map(([emoji, actors]) => (
              <button
                type="button"
                key={emoji}
                aria-label={
                  emoji +
                  " reaction, " +
                  actors.length +
                  " " +
                  (actors.length === 1 ? "person or bot" : "people or bots")
                }
                aria-pressed={actors.includes("person")}
                title={actors.map((id) => (id === "person" ? "You" : name(id))).join(", ")}
                disabled={!react}
                onClick={() => react?.(emoji)}
                className={cn(
                  "rounded-full border px-2 py-0.5 text-xs",
                  actors.includes("person") ? "border-text bg-surface-2" : "border-border bg-side hover:bg-surface-2",
                )}
              >
                {emoji} {actors.length}
              </button>
            ))}
          </div>
        )}
        {children}
      </div>
    </article>
  );
}

function Composer({
  draft,
  change,
  send,
  label,
  busy,
  members,
}: {
  draft: MentionDraft;
  change: (value: MentionDraft) => void;
  send: () => void;
  label: string;
  busy: boolean;
  members: { id: string; name: string }[];
}) {
  const input = useRef<HTMLTextAreaElement>(null);
  const suggestionsId = useId();
  const helpId = useId();
  useLayoutEffect(() => {
    const box = input.current;
    if (!box) return;
    box.style.height = "auto";
    box.style.height = `${Math.min(box.scrollHeight, window.innerHeight * 0.4)}px`;
  }, [draft.text]);
  const before = useRef({ start: 0, end: 0 });
  const [caret, setCaret] = useState(0);
  const [dismissed, setDismissed] = useState(false);
  const [highlight, setHighlight] = useState(0);
  const current = dismissed ? null : mentionQuery(draft, caret);
  const recipients = mentionRecipients(draft);
  const options = current
    ? [
        ...(members.length && "channel".startsWith(current.query)
          ? [{ id: "channel", name: "channel", channel: true, targets: members.map((m) => m.id) }]
          : []),
        ...members
          .filter((m) => m.name.toLowerCase().includes(current.query))
          .map((m) => ({ ...m, channel: false, targets: [m.id] })),
      ]
    : [];
  const active = options.length > 0;
  const readSelection = () => {
    if (!input.current) return;
    before.current = { start: input.current.selectionStart, end: input.current.selectionEnd };
    setCaret(input.current.selectionStart);
  };
  const choose = (option: (typeof options)[number]) => {
    if (!current) return;
    const selected = selectMention(draft, current.start, caret, option.name, option.targets, option.channel);
    change(selected);
    const next = current.start + option.name.length + 2;
    setCaret(next);
    setDismissed(true);
    setHighlight(0);
    requestAnimationFrame(() => {
      input.current?.focus();
      input.current?.setSelectionRange(next, next);
      before.current = { start: next, end: next };
    });
  };
  const names = recipients.targets.map((id) => members.find((m) => m.id === id)?.name ?? "Unavailable member");
  const rosterChanged =
    recipients.targets.some((id) => !members.some((m) => m.id === id)) ||
    (recipients.channel && members.some((m) => !recipients.targets.includes(m.id)));
  return (
    <div className="measure flex w-full min-w-0 flex-col gap-1.5">
      <div className={composerShell}>
        {active && (
          <div
            id={suggestionsId}
            role="listbox"
            aria-label="Mention suggestions"
            className="absolute bottom-full left-2 z-20 mb-1 max-h-60 w-[min(280px,calc(100%-16px))] overflow-auto rounded-md border border-border bg-bg p-1 shadow-lg"
          >
            {options.map((option, i) => (
              <button
                key={option.id + String(option.channel)}
                id={`${suggestionsId}-${i}`}
                role="option"
                aria-selected={i === highlight}
                type="button"
                className={`block w-full rounded px-3 py-2 text-left text-sm ${i === highlight ? "bg-side" : "hover:bg-side"}`}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => choose(option)}
              >
                <div className="font-medium">@{option.name}</div>
                {option.channel && <p className="m-0 text-xs text-text-3">{members.map((m) => m.name).join(", ")}</p>}
              </button>
            ))}
          </div>
        )}
        <div className="relative flex min-w-0 flex-1 self-center">
          <textarea
            ref={input}
            aria-label={label}
            role="combobox"
            aria-autocomplete="list"
            aria-expanded={active}
            aria-controls={active ? suggestionsId : undefined}
            aria-activedescendant={active ? `${suggestionsId}-${Math.min(highlight, options.length - 1)}` : undefined}
            aria-describedby={helpId}
            placeholder={label}
            rows={1}
            value={draft.text}
            disabled={busy}
            onSelect={() => {
              readSelection();
              setDismissed(false);
              setHighlight(0);
            }}
            onBeforeInput={readSelection}
            onPaste={readSelection}
            onChange={(e) => {
              const next = e.target.selectionStart;
              change(editMentions(draft, e.target.value, before.current, next));
              before.current = { start: next, end: next };
              setCaret(next);
              setDismissed(false);
              setHighlight(0);
            }}
            onKeyDown={(e) => {
              readSelection();
              if (e.nativeEvent.isComposing) return;
              if (active && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
                e.preventDefault();
                setHighlight((old) => (old + options.length + (e.key === "ArrowDown" ? 1 : -1)) % options.length);
                return;
              }
              if (active && (e.key === "Enter" || e.key === "Tab") && !e.ctrlKey && !e.metaKey && !e.shiftKey) {
                e.preventDefault();
                choose(options[Math.min(highlight, options.length - 1)]);
                return;
              }
              if (active && e.key === "Escape") {
                e.preventDefault();
                setDismissed(true);
                return;
              }
              if ((e.ctrlKey || e.metaKey) && e.key === "Enter" && draft.text.trim() && !busy && !rosterChanged) {
                e.preventDefault();
                send();
              }
            }}
            className={cn(composerInput, "px-2")}
          />
        </div>
        <Tip label="Send">
          <Button
            size="round"
            variant="primary"
            aria-label="Send"
            disabled={busy || !draft.text.trim() || rosterChanged}
            onClick={send}
          >
            <ArrowUp />
          </Button>
        </Tip>
      </div>
      <div
        id={helpId}
        className="flex min-h-7 min-w-0 flex-wrap items-center gap-x-2 gap-y-1 px-1.5 text-[12.5px] text-text-3"
      >
        {recipients.targets.length ? (
          <>
            <span className="[overflow-wrap:anywhere] text-text-2">Notifying {names.join(", ")}</span>
            <label className="flex items-center gap-1">
              <input
                type="checkbox"
                checked={draft.required}
                disabled={busy}
                onChange={(e) => change({ ...draft, required: e.target.checked })}
              />
              Require response
            </label>
            {rosterChanged && <span role="status">Membership changed. Remove and reselect the mention.</span>}
          </>
        ) : (
          <span>Type @ to mention members · otherwise discussion only</span>
        )}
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
  const [drafts, setDrafts] = useState<Record<string, MentionDraft>>({});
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
  const mentionable = locals.filter((b) => room?.participants.includes(b.id) && !b.paused && !!b.chat);
  const botName = (id: string) => bots.find((b) => b.id === id)?.name ?? "Removed bot";
  const rootMessages = chronological((room?.messages ?? []).filter((m) => !m.parent_id));
  const parent = rootMessages.find((m) => m.id === thread);
  const replies = chronological((room?.messages ?? []).filter((m) => m.parent_id === thread));
  const draft = (id: string) => drafts[id] ?? emptyMentionDraft;
  const change = (id: string, value: MentionDraft) => setDrafts((old) => ({ ...old, [id]: value }));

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
  const react = (message: string, emoji: string) =>
    run(async () => {
      if (room) store(await invoke<Channel>("toggle_bot_channel_reaction", { id: room.id, message, emoji }));
    });
  const post = (parentId?: string) =>
    run(async () => {
      if (!room) return;
      const key = parentId ?? room.id;
      const current = draft(key);
      const mentions = mentionRecipients(current);
      const targeted = mentions.targets.length > 0;
      const operation = targeted
        ? (operations.current[key] ??= Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) =>
            b.toString(16).padStart(2, "0"),
          ).join(""))
        : undefined;
      try {
        store(
          await invoke<Channel>("post_bot_channel_note", {
            id: room.id,
            text: current.text,
            parent_id: parentId ?? null,
            send_as_task: targeted,
            mentions: targeted ? mentions : undefined,
            operation_id: operation,
          }),
        );
      } catch (e) {
        if (targeted)
          throw new Error(
            `${e} · Refresh/check the message before taking action. Retrying the same request does not enqueue it again.`,
          );
        throw e;
      }
      delete operations.current[key];
      change(key, emptyMentionDraft);
      requestAnimationFrame(() => {
        const pane = parentId ? repliesPane.current : history.current;
        if (pane) pane.scrollTop = pane.scrollHeight;
      });
    });

  return (
    <section className="flex min-h-0 min-w-0 flex-1 flex-col bg-bg">
      {error && (
        <p role="alert" className="m-0 border-b border-border bg-side px-4 py-2 text-sm">
          {error}
        </p>
      )}
      <div className="flex min-h-0 flex-1 flex-col md:flex-row">
        <aside
          aria-label="Channel list"
          className="flex max-h-40 shrink-0 flex-col gap-2 overflow-y-auto border-b border-border bg-side p-3 md:max-h-none md:w-52 md:border-b-0 md:border-r lg:w-60"
        >
          <div className="flex items-center justify-between px-1">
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
                className={`flex items-center gap-2 truncate rounded-md px-3 py-2 text-left text-sm hover:bg-bg ${c.id === selected ? "bg-surface-2 font-semibold text-text" : "text-text-2"}`}
              >
                <Hash className="size-4 shrink-0 text-text-3" />
                <span className="truncate">{c.name}</span>
              </button>
            ))}
          </nav>
          <p className="mt-auto px-1 text-xs leading-relaxed text-text-3">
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
            <main className={`flex min-h-0 min-w-0 flex-1 flex-col ${parent ? "max-lg:hidden" : ""}`}>
              <div className="flex min-h-16 flex-wrap items-center justify-between gap-2 border-b border-border px-4 py-2">
                <div className="min-w-0 flex-1">
                  <h2 className="m-0 truncate text-section-title"># {room.name}</h2>
                  <p className="m-0 text-xs text-text-3">
                    {room.description || `${rootMessages.length} ${rootMessages.length === 1 ? "message" : "messages"}`}
                  </p>
                </div>
                <Button variant="ghost" onClick={() => edit("participants")} disabled={busy}>
                  <Users /> {room.participants.length + 1} {room.participants.length === 0 ? "member" : "members"}
                </Button>
              </div>
              <div ref={history} className="min-h-0 flex-1 overflow-y-auto px-4 py-4">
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
                        <div className="my-3 flex items-center gap-3 px-3 text-xs text-text-3">
                          <span className="h-px flex-1 bg-border" />
                          {day(m.t)}
                          <span className="h-px flex-1 bg-border" />
                        </div>
                      )}
                      <Message
                        message={m}
                        name={botName}
                        bot={bots.find((b) => b.id === m.author)}
                        react={(emoji) => void react(m.id, emoji)}
                      >
                        <Button
                          variant="ghost"
                          className="mt-1 h-auto gap-2 px-2 py-1 text-xs text-text-2"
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
              <div className="flex shrink-0 flex-col items-center px-6 pb-3 pt-1.5 max-sm:px-3">
                <Composer
                  draft={draft(room.id)}
                  change={(v) => change(room.id, v)}
                  send={() => void post()}
                  label={`Message #${room.name}`}
                  busy={busy}
                  members={mentionable}
                />
              </div>
            </main>
            {parent && (
              <aside
                aria-label="Thread"
                className="flex min-h-0 min-w-0 flex-1 shrink-0 flex-col border-t border-border lg:flex-none lg:w-[400px] md:border-l md:border-t-0"
              >
                <div className="flex min-h-16 items-center justify-between border-b border-border px-4 py-2">
                  <div className="min-w-0">
                    <h2 className="m-0 text-section-title">Thread</h2>
                    <p className="m-0 truncate text-xs text-text-3"># {room.name}</p>
                  </div>
                  <Button variant="ghost" size="icon" aria-label="Close thread" onClick={() => setThread("")}>
                    <X />
                  </Button>
                </div>
                <div ref={repliesPane} className="min-h-0 flex-1 overflow-y-auto p-4">
                  <Message
                    message={parent}
                    name={botName}
                    bot={bots.find((b) => b.id === parent.author)}
                    react={(emoji) => void react(parent.id, emoji)}
                  />
                  <div className="my-2 flex items-center gap-2 px-3 text-xs text-text-3">
                    {replies.length} {replies.length === 1 ? "reply" : "replies"}
                    <span className="h-px flex-1 bg-border" />
                  </div>
                  {replies.map((m) => (
                    <Message
                      key={m.id}
                      message={m}
                      name={botName}
                      bot={bots.find((b) => b.id === m.author)}
                      react={(emoji) => void react(m.id, emoji)}
                    />
                  ))}
                </div>
                <div className="flex shrink-0 flex-col items-center px-3 pb-3 pt-1.5">
                  <Composer
                    draft={draft(parent.id)}
                    change={(v) => change(parent.id, v)}
                    send={() => void post(parent.id)}
                    label="Reply in thread"
                    busy={busy}
                    members={mentionable}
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
                  rows={1}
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
