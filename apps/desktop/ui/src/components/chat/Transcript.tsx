import { ArrowDown, ChevronRight, CornerDownRight, Repeat, Send, Split } from "lucide-react";
import { threadState } from "@/components/shell/Threads";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Mark } from "@/components/shell/Mark";
import { Button } from "@/components/ui/button";
import { Reveal } from "@/components/ui/reveal";
import { Tip } from "@/components/ui/tip";
import { RANK } from "@/lib/appearance";
import { cn } from "@/lib/cn";
import { describeArgs, extraArgs, replyKey } from "@/lib/format";
import { Markdown, MarkdownFiles, PlainText, type MdFiles } from "@/lib/markdown";
import type { Detail } from "@/lib/types";
import {
  answerApproval,
  editInFork,
  editInPlace,
  useApp,
  useDetail,
  type Item,
  type ReasoningItem,
  type ReportItem,
  type TextItem,
  type ToolItem,
} from "@/store/app";
import { addSuggested, dismissSuggested, routineKey, suggestedWhen, useSched, type Suggested } from "@/store/schedules";
import { useThreads } from "@/store/threads";
import { threadWord, useInBot } from "@/components/bots/words";
import { openChatTab, openMediaTab } from "@/store/workbench";
import { toast } from "@/store/toast";
import { useFollow } from "./follow";
import { PlanCard, PlanMeter } from "./Plan";
import { useScoped, useSideScope } from "./scope";
import { MessageActions, ReplyActions } from "./ReplyActions";

const QUIET_TOOLS = new Set([
  "artifact_save",
  "artifact_list",
  "artifact_read",
  "canvas_write",
  "canvas_edit",
  "canvas_read",
  "update_plan",
]);

// What is drawn: each visible item, with runs of tool calls folded into one row in Normal and Thinking.
type Block = { kind: "item"; item: Item } | { kind: "group"; id: number; tools: ToolItem[] };

function layout(items: Item[], detail: Detail, goal: Item | null): Block[] {
  if (detail === "focused") return focusedLayout(items, goal);
  const out: Block[] = [];
  for (const it of items) {
    if (RANK[detail] < RANK[it.level]) continue; // kept, and drawn when the view allows
    if (it === goal) continue; // shown in the card above the transcript
    // The artifact tools and update_plan have their own places (the Artifacts list, the plan card); the chat shows
    // them only in Verbose (or while one waits on the person).
    if (it.kind === "tool" && detail !== "verbose" && QUIET_TOOLS.has(it.name) && !it.waiting) continue;
    if (it.kind === "tool" && detail !== "verbose" && !OWN_CARD.has(it.name)) {
      const last = out[out.length - 1];
      if (last?.kind === "group") last.tools.push(it);
      else out.push({ kind: "group", id: it.id, tools: [it] });
    } else out.push({ kind: "item", item: it });
  }
  return out;
}

// Focused: the messages that start each turn and the turn's last reply (the one being written, while the turn runs).
// Steps, tool calls, reasoning and notes in between are left out; errors and anything that waits on the person stay.
function focusedLayout(items: Item[], goal: Item | null): Block[] {
  const last = new Set<number>();
  let reply: Item | null = null;
  for (const it of items) {
    if (startsTurn(it)) {
      if (reply) last.add(reply.id);
      reply = null;
    } else if (it.kind === "assistant" && (it.text.trim() || it.streaming)) reply = it;
  }
  if (reply) last.add(reply.id);
  const out: Block[] = [];
  for (const it of items) {
    if (it === goal || RANK[it.level] > RANK.normal) continue; // what Normal hides stays hidden
    const shown =
      it.kind === "user" ||
      it.kind === "from_parent" ||
      it.kind === "report" ||
      it.kind === "error" ||
      last.has(it.id) ||
      (it.kind === "tool" && (it.waiting || it.name === SUGGEST_ROUTINE));
    if (shown) out.push({ kind: "item", item: it });
  }
  return out;
}

// Each of the person's messages: its number, counted from 0 (the fork before it needs it). A summary that compaction
// left in the transcript reads as a message too, and is counted but gets no actions.
// A message from the session that started a thread, and the reports of threads that came in together, count as one
// message each, as they do in the saved transcript.
const startsTurn = (it: Item) => it.kind === "user" || it.kind === "from_parent" || (it.kind === "report" && it.first);

function messageNumbers(items: Item[]) {
  const map = new Map<number, number>();
  let n = 0;
  for (const it of items) if (startsTurn(it)) map.set(it.id, n++);
  return map;
}

// Under the last reply of each finished turn: which turn it ends and the message it answers.
function replyTurns(items: Item[], busy: boolean) {
  const turns: { message: string; last: TextItem | null }[] = [];
  for (const it of items) {
    if (startsTurn(it)) turns.push({ message: "text" in it ? it.text : "", last: null });
    else if (it.kind === "assistant" && !it.streaming && it.text.trim() && turns.length)
      turns[turns.length - 1].last = it;
  }
  const map = new Map<number, { turn: number; message: string }>();
  turns.forEach((t, i) => {
    if (!t.last || (busy && i === turns.length - 1)) return;
    map.set(t.last.id, { turn: i, message: t.message });
  });
  return map;
}

// A session with nothing in it yet: the message box moves up toward the middle under a short welcome (App.tsx), and
// goes back to the foot once the first message is in.
export function useEmptyChat(): boolean {
  return useApp((s) => !!s.worker && !s.busy && !s.waiting && !s.items.length);
}

export function EmptyChat() {
  const project = useApp((s) => (s.projectId ? s.projects.find((p) => p.id === s.projectId)?.name || null : null));
  return (
    <div className="flex flex-col items-center gap-1 px-6 pb-5 text-center">
      <Mark big />
      <h1 className="m-0 mt-3.5 text-[24px] font-semibold tracking-[-.02em] text-text">Welcome</h1>
      {project && <p className="m-0 text-[13.5px] text-text-3">{project}</p>}
    </div>
  );
}

// Pictures in replies are files of the session's working folder, by a path from it or an absolute one; a click opens
// one in the side panel.
const CHAT_FILES: MdFiles = { root: 0, dir: "", open: (root, path) => void openMediaTab(root, path) };

export function Transcript() {
  const worker = useApp((s) => s.worker);
  const items = useApp((s) => s.items);
  const busy = useApp((s) => s.busy);
  const waiting = useApp((s) => s.waiting);
  const scrollDown = useApp((s) => s.scrollDown);
  const flash = useApp((s) => s.flash);
  const historyEnd = useApp((s) => s.historyEnd);
  const threadOf = useApp((s) => s.threadOf);

  if (!worker) {
    return (
      <div className="flex flex-1 flex-col items-center justify-center gap-1 px-6 text-center text-[14px] text-text-3">
        <Mark big />
        <h1 className="m-0 mt-3.5 text-[24px] font-semibold tracking-[-.02em] text-text">Leeway</h1>
        <p className="m-0 max-w-[30em]">
          Open a project or a session from the sidebar on the left, or start a new one.
        </p>
      </div>
    );
  }
  return (
    <ChatColumn
      items={items}
      busy={busy}
      waiting={waiting}
      thread={!!threadOf}
      scrollDown={scrollDown}
      flash={flash}
      historyEnd={historyEnd}
    />
  );
}

// How far from the end the chat must be scrolled before the jump-to-latest button shows.
const FAR_FROM_END = 240;
// A long saved chat that was just opened draws its last blocks first, so it shows at once, and the rest right after.
const FIRST_DRAWN = 40;

// A conversation's transcript: the open session's in the main view, and another one's in a side panel tab (inside a
// ChatScopeContext), drawn the same way: the goal card, messages, steps, cards and the actions under them. `head`
// takes the goal card's place (a bot's task in the side panel shows its own); it is told whether the chat is scrolled.
export function ChatColumn({
  items,
  busy,
  waiting,
  thread,
  scrollDown,
  flash,
  historyEnd,
  head,
}: {
  items: Item[];
  busy: boolean;
  waiting: string | null;
  thread: boolean;
  scrollDown: number;
  flash: { key: string; turn: number } | null;
  historyEnd: number;
  head?: (scrolled: boolean) => ReactNode;
}) {
  const detail = useDetail();
  // In a thread, the brief it was started with heads the chat as its goal, instead of being its first message.
  const goal = useMemo(() => (thread ? items.find((i) => i.kind === "from_parent") || null : null), [items, thread]);
  const blocks = useMemo(() => layout(items, detail, goal), [items, detail, goal]);
  const [scrolled, setScrolled] = useState(false);
  const [far, setFar] = useState(false); // scrolled well up from the end: the jump-to-latest button shows
  const bare = !!useSideScope()?.bare;
  const replies = useMemo(() => replyTurns(items, busy), [items, busy]);
  const numbers = useMemo(() => messageNumbers(items), [items]);
  const scroller = useRef<HTMLDivElement>(null);
  // Once the chat is scrolled away from its start, the card above shrinks to a line (and opens again near the top).
  const follow = useFollow(scroller, (el) => {
    if (el.scrollTop > 48) setScrolled(true);
    else if (el.scrollTop < 8) setScrolled(false);
    setFar(el.scrollHeight - el.scrollTop - el.clientHeight > FAR_FROM_END);
  });
  // Messages and steps that arrive while the session is open ease in; what was there already (a session's saved
  // history, or what a change of view uncovers) doesn't. Each plays once, when it is added, so a reply streaming in
  // doesn't move.
  const floor = useMemo(
    () => Math.max(historyEnd, items.length ? items[items.length - 1].id : 0),
    // Set again when a history loads or the view changes, not as items arrive.
    [historyEnd, detail],
  );

  // A saved session that was just opened fades in as a whole.
  useEffect(() => {
    const el = scroller.current;
    if (!el || !historyEnd) return;
    el.classList.remove("enter-fade");
    void el.offsetWidth;
    el.classList.add("enter-fade");
  }, [historyEnd]);

  // The saved history drawn in full: until then (a long one just opened, no bookmark to find in it), only its end.
  const [drawn, setDrawn] = useState(0);
  const partial = !flash && drawn !== historyEnd && blocks.length > FIRST_DRAWN;
  const shown = partial ? blocks.slice(-FIRST_DRAWN) : blocks;
  const fromEnd = useRef<number | null>(null);
  useEffect(() => {
    if (!partial) return;
    // After the next frame is painted.
    let t = 0;
    const f = requestAnimationFrame(() => {
      t = window.setTimeout(() => {
        const el = scroller.current;
        fromEnd.current = el ? el.scrollHeight - el.scrollTop : null;
        setDrawn(historyEnd);
      }, 0);
    });
    return () => {
      cancelAnimationFrame(f);
      window.clearTimeout(t);
    };
  }, [partial, historyEnd]);
  // The earlier part lands above what is on screen, which stays where it was.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (partial || fromEnd.current === null || !el) return;
    el.scrollTop = el.scrollHeight - fromEnd.current;
    fromEnd.current = null;
  }, [partial]);

  useLayoutEffect(() => follow.jump(), [scrollDown, detail]);

  // A bookmark opened: bring its reply into view and flash it.
  useEffect(() => {
    if (!flash || !scroller.current) return;
    const nodes = [...scroller.current.querySelectorAll<HTMLElement>(`[data-reply-key="${flash.key}"]`)];
    const node = nodes.find((n) => n.dataset.turn === String(flash.turn)) || nodes[nodes.length - 1];
    if (!node) {
      toast("That reply is no longer in the session: it was undone, or compaction folded it into a summary.", 6000);
      return;
    }
    follow.stop();
    node.scrollIntoView({ block: "center" });
    node.classList.remove("flash");
    void node.offsetWidth;
    node.classList.add("flash");
  }, [flash]);

  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      {head ? (
        head(scrolled)
      ) : (
        <PlanCard
          goal={goal && "text" in goal ? goal.text : null}
          from={goal && "from" in goal ? goal.from : undefined}
          scrolled={scrolled}
        />
      )}
      <div
        ref={scroller}
        aria-live="polite"
        {...follow.props}
        className="flex flex-1 flex-col gap-[18px] overflow-y-auto px-6 pb-3 pt-7 font-chat text-chat leading-[var(--leading)] [&>*]:w-full [&>*]:max-w-[calc(var(--measure)*var(--size-chat))] [&>*]:self-center"
      >
        <MarkdownFiles.Provider value={CHAT_FILES}>
          {shown.map((b) =>
            b.kind === "group" ? (
              <div key={`g${b.id}`} className={cn(b.id > floor && "enter")}>
                <StepsGroup tools={b.tools} />
              </div>
            ) : (
              <div key={b.item.id} className={cn(b.item.id > floor && "enter")}>
                <Message
                  item={b.item}
                  detail={detail}
                  reply={bare ? undefined : replies.get(b.item.id)}
                  number={bare ? undefined : numbers.get(b.item.id)}
                />
              </div>
            ),
          )}
        </MarkdownFiles.Provider>
        {waiting && (
          <div className="wait-dots enter-fade flex items-center gap-2.5 font-ui text-[13px] text-text-3">
            {waiting}
          </div>
        )}
      </div>
      {far && (
        <Tip label="Jump to latest" side="top">
          <button
            type="button"
            aria-label="Jump to latest"
            onClick={() => {
              follow.jump();
              setFar(false);
            }}
            className="enter-fade absolute bottom-3 left-1/2 flex size-8 -translate-x-1/2 items-center justify-center rounded-full border border-border-strong bg-bg text-text-2 shadow-pop hover:text-text"
          >
            <ArrowDown className="size-4" />
          </button>
        </Tip>
      )}
    </div>
  );
}

// One of your messages, shown as the Markdown it was typed in. Its edit button turns it into a box to change it in, with the two ways to send it again: in
// a fork (a new session; this one stays as it is) or in place (this session goes back to before the message).
function UserMessage({ item, number }: { item: TextItem; number?: number }) {
  const [editing, setEditing] = useState(false);
  const editable = number !== undefined && !item.text.startsWith("[harness]");
  if (editing && editable) return <MessageEditor item={item} number={number} done={() => setEditing(false)} />;
  return (
    <div className="group/m flex flex-col items-end">
      <div className="max-w-[85%] rounded-[14px_14px_4px_14px] border border-border bg-surface px-4 py-2.5 [overflow-wrap:anywhere] [&_.code]:my-2">
        <Markdown text={item.text} keep />
      </div>
      {editable && <MessageActions text={item.text} onEdit={() => setEditing(true)} />}
    </div>
  );
}

function MessageEditor({ item, number, done }: { item: TextItem; number: number; done: () => void }) {
  const side = useSideScope();
  const busy = useScoped(
    (c) => c.busy,
    (s) => s.busy,
  );
  const [text, setText] = useState(item.text);
  const box = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  }, [text]);
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }, []);
  const off = busy || !text.trim();
  const go = (how: "fork" | "place") => {
    const t = text.trim();
    if (!t || busy) return;
    done();
    const where = side ? { session: side.sessionId, busy: side.busy } : undefined;
    const run =
      how === "fork"
        ? editInFork(item.text, number, t, where)
        : side
          ? side.editInPlace(item.text, number, t)
          : editInPlace(item.id, item.text, number, t);
    void run.catch((e) => toast(String(e)));
  };
  return (
    <div className="flex flex-col items-end">
      <div className="flex w-[85%] flex-col gap-2 rounded-[14px_14px_4px_14px] border border-border-strong bg-bg px-4 pb-2.5 pt-2.5 shadow-pop focus-within:border-text-3">
        <textarea
          ref={box}
          rows={1}
          aria-label="Edit the message"
          value={text}
          className="max-h-[40vh] min-h-7 resize-none overflow-y-auto border-0 bg-transparent p-0 font-chat text-chat leading-[1.55] outline-none"
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              e.preventDefault();
              done();
            }
          }}
        />
        <div className="flex items-center justify-end gap-1.5 font-ui">
          <Button variant="ghost" size="sm" onClick={done}>
            Cancel
          </Button>
          <Button size="sm" disabled={off} onClick={() => go("fork")}>
            Fork
          </Button>
          <Button variant="primary" size="sm" disabled={off} onClick={() => go("place")}>
            Edit in place
          </Button>
        </div>
      </div>
    </div>
  );
}

function Message({
  item,
  detail,
  reply,
  number,
}: {
  item: Item;
  detail: Detail;
  reply?: { turn: number; message: string };
  number?: number;
}) {
  switch (item.kind) {
    case "user":
      return <UserMessage item={item} number={number} />;
    case "from_parent":
      return <FromParent text={item.text} from={item.from} />;
    case "report":
      return <Report item={item} />;
    case "assistant":
      return (
        <div
          className={cn(item.streaming && "streaming")}
          data-reply-key={reply ? replyKey(item.text) : undefined}
          data-turn={reply ? reply.turn : undefined}
        >
          <Markdown text={item.text} />
          {reply && <ReplyActions text={item.text} turn={reply.turn} message={reply.message} />}
        </div>
      );
    case "note":
    case "status":
      return (
        <div
          className={cn(
            "whitespace-pre-wrap border-l-2 border-border-strong pl-3 font-ui text-[12.5px] leading-normal text-text-3",
            item.kind === "status" && "border-dotted font-code text-[11.5px]",
          )}
        >
          {item.text}
        </div>
      );
    case "error":
      return (
        <div className="whitespace-pre-wrap rounded-sm border border-l-[3px] border-border-strong border-l-text bg-surface px-3 py-[9px] font-ui text-[13px] leading-normal">
          <b className="font-semibold">Error </b> {item.text}
        </div>
      );
    case "reasoning":
      return <Reasoning item={item} />;
    case "tool":
      if (item.name === START_THREAD) return <ThreadStarted tool={item} detail={detail} />;
      if (item.name === MESSAGE_BOT) return <BotAsked tool={item} detail={detail} />;
      if (item.name === SUGGEST_ROUTINE) return <SuggestedRoutine tool={item} detail={detail} />;
      return <ToolCard tool={item} detail={detail} />;
  }
}

const START_THREAD = "start_thread";
const MESSAGE_BOT = "message_bot";
const SUGGEST_ROUTINE = "suggest_routine";
// Tool calls drawn as their own card, never folded into a row of calls.
const OWN_CARD = new Set([START_THREAD, MESSAGE_BOT, SUGGEST_ROUTINE]);

// A bot suggested a routine: the person adds it or dismisses it. Nothing runs until they press Add.
function SuggestedRoutine({ tool, detail }: { tool: ToolItem; detail: Detail }) {
  const bot = useApp((s) => s.bots.find((b) => b.id === s.projectId));
  const routines = useSched((s) => s.list);
  const r = tool.args as Suggested | null;
  const when = useMemo(() => {
    try {
      return r?.when ? suggestedWhen(r) : "";
    } catch {
      return "";
    }
  }, [r]);
  if (!bot || !tool.ok || !r?.name || !when) return <ToolCard tool={tool} detail={detail} />;
  const added = routines.some((s) => s.bot === bot.id && s.name.toLowerCase() === r.name.toLowerCase());
  const dismissed = !added && bot.dismissed.includes(routineKey(r));
  return (
    <div className="overflow-hidden rounded-md border border-border font-ui">
      <div className="flex items-center gap-2 border-b border-border bg-surface px-3 py-2 text-[13px]">
        <Repeat className="size-3.5 shrink-0 text-text-3" />
        <span className="shrink-0 text-text-3">Suggested routine</span>
        <span className="min-w-0 truncate font-semibold">{r.name}</span>
        <span className="ml-auto shrink-0 text-[11.5px] text-text-3">
          {added ? "Added" : dismissed ? "Dismissed" : when}
        </span>
      </div>
      {!dismissed && (
        <div className="px-3.5 py-2.5">
          <div className="line-clamp-4 whitespace-pre-wrap text-[13px] text-text-2 [overflow-wrap:anywhere]">
            {r.instructions}
          </div>
          {!added && (
            <div className="mt-2.5 flex justify-end gap-2">
              <Button size="sm" variant="ghost" onClick={() => void dismissSuggested(bot.id, r)}>
                Dismiss
              </Button>
              <Button size="sm" onClick={() => void addSuggested(bot.id, r)}>
                Add
              </Button>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

// In a thread, a message from the session that started it: the task, or more work.
function FromParent({ text, from }: { text: string; from?: string }) {
  const parent = useScoped(
    (c) => c.threadOf,
    (s) => s.threadOf,
  );
  const word = threadWord(useInBot());
  return (
    <div className="flex flex-col items-start gap-1">
      <span className="flex items-center gap-1 font-ui text-[11.5px] font-medium text-text-3">
        <CornerDownRight className="size-3" />
        From {from || parent?.title || `the chat that started this ${word}`}
      </span>
      <div className="max-w-[85%] whitespace-pre-wrap rounded-[14px_14px_14px_4px] border border-dashed border-border-strong bg-surface px-4 py-2.5 [overflow-wrap:anywhere]">
        <PlainText text={text} />
      </div>
    </div>
  );
}

// A thread's report, as it came back to this session.
function Report({ item }: { item: ReportItem }) {
  return (
    <div className="overflow-hidden rounded-md border border-border font-ui">
      <div className="flex items-center gap-2 border-b border-border bg-surface px-3 py-2 text-[13px]">
        <Split className="size-3.5 shrink-0 text-text-3" />
        <span className="shrink-0 text-text-3">Report from</span>
        <span className="min-w-0 truncate font-semibold">{item.title}</span>
        <span
          className={cn(
            "ml-auto shrink-0 text-[11.5px] text-text-3",
            item.state === "waiting" && "font-semibold text-text",
          )}
        >
          {threadState(item.state)}
        </span>
        <Button size="sm" variant="ghost" onClick={() => openChatTab(item.thread, item.title)}>
          Open
        </Button>
      </div>
      <div className="px-3.5 py-2.5 font-chat text-chat">
        <Markdown text={item.text} />
      </div>
    </div>
  );
}

// The session started a thread: one row for it, with its state now, to open it.
function ThreadStarted({ tool, detail }: { tool: ToolItem; detail: Detail }) {
  const id = /Started thread (\S+?)\./.exec(tool.output || "")?.[1];
  const info = useThreads((s) => s.threads.find((t) => t.id === id));
  const word = threadWord(useInBot());
  if (!id || !tool.ok) return <ToolCard tool={tool} detail={detail} />;
  const title = info?.title || (tool.args as { title?: string } | null)?.title || id;
  const live = info && (info.state === "working" || info.state === "starting" || info.state === "waiting");
  const now = live && info.plan?.now;
  return (
    <div className="rounded-md border border-border px-3 py-2 font-ui text-[13px]">
      <div className="flex items-center gap-2.5">
        <Split className="size-3.5 shrink-0 text-text-3" />
        <span className="shrink-0 text-text-3">Started a {word}</span>
        <span className="min-w-0 truncate font-semibold">{title}</span>
        <span className="ml-auto flex shrink-0 items-center gap-2.5">
          {info?.plan && <PlanMeter p={info.plan} />}
          {info && (
            <span className={cn("text-[11.5px] text-text-3", info.state === "waiting" && "font-semibold text-text")}>
              {threadState(info.state)}
            </span>
          )}
        </span>
        <Button size="sm" variant="ghost" onClick={() => openChatTab(id, title)}>
          Open
        </Button>
      </div>
      {now && <div className="ml-6 mt-0.5 truncate text-[12px] text-text-2">Now: {now}</div>}
    </div>
  );
}

// The bot sent another bot work: one row, to open that bot's thread.
function BotAsked({ tool, detail }: { tool: ToolItem; detail: Detail }) {
  const id = /thread "?([^\s".)]+)/.exec(tool.output || "")?.[1];
  const args = (tool.args || {}) as { bot?: string; title?: string; message?: string };
  if (!id || !tool.ok) return <ToolCard tool={tool} detail={detail} />;
  const title = args.title || (args.message || "").split(/\s+/).slice(0, 6).join(" ");
  return (
    <div className="flex items-center gap-2.5 rounded-md border border-border px-3 py-2 font-ui text-[13px]">
      <Send className="size-3.5 shrink-0 text-text-3" />
      <span className="shrink-0 text-text-3">Asked {args.bot}</span>
      <span className="min-w-0 truncate font-semibold">{title}</span>
      <Button size="sm" variant="ghost" className="ml-auto" onClick={() => openChatTab(id, `${args.bot}: ${title}`)}>
        Open
      </Button>
    </div>
  );
}

function Chevron({ open }: { open: boolean }) {
  return (
    <ChevronRight
      className={cn("size-3.5 shrink-0 text-text-3 transition-transform duration-150", open && "rotate-90")}
    />
  );
}

function Reasoning({ item }: { item: ReasoningItem }) {
  const [open, setOpen] = useState(true);
  return (
    <div className={cn("font-ui", item.live && "streaming")}>
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="flex select-none items-center gap-2 py-0.5 text-[12.5px] font-[550] text-text-3 hover:text-text-2"
      >
        <Chevron open={open} />
        {item.live ? "Thinking…" : "Thought"}
      </button>
      <Reveal open={open}>
        <div className="ml-1.5 mt-1.5 border-l-2 border-border-strong pl-3.5 font-chat text-[calc(var(--size-chat)*.92)] italic text-text-2 [&_code]:not-italic [&_pre]:not-italic">
          <Markdown text={item.text} />
        </div>
      </Reveal>
    </div>
  );
}

// Why a call was not run (declined, blocked by a hook or a permission check), from its output, or null if it ran.
function notRunWhy(t: ToolItem): string | null {
  if (!t.done || t.ok) return null;
  const out = t.output || "";
  const head = `${t.name}: not run: `;
  if (out.startsWith(head)) return out.slice(head.length).split("\n")[0];
  const hook = `${t.name}: blocked by hook: `;
  if (out.startsWith(hook)) return hookWhy(out.slice(hook.length));
  return t.declined ? "you declined it" : null;
}

// A hook's reason, without what it tells the model after it. A workbench's guard (Security's scope check) words a
// hard stop "Stopped: WHY. What the model should do next."
function hookWhy(reason: string): string {
  const first = reason.split("\n")[0];
  if (!first.startsWith(STOPPED)) return first;
  const end = first.indexOf(". ", STOPPED.length);
  return first.slice(STOPPED.length, end < 0 ? undefined : end);
}
const STOPPED = "Stopped: ";

// A hook stopped the call outright (no Allow card can let it run).
const stopped = (t: ToolItem) =>
  !!t.done && !t.ok && (t.output || "").startsWith(`${t.name}: blocked by hook: ${STOPPED}`);

// The sandbox stopped part of what the call did (its output ends with "[sandbox] blocked:" notes).
const blocked = (t: ToolItem) => !!t.done && /(^|\n)\[sandbox\] blocked:/.test(t.output || "");

// A question from the sandbox rather than from Auto-approve's check.
const sandboxAsk = (reason: string | null | undefined) =>
  !!reason && /^(It asks to run outside the sandbox|The sandbox can't start here)/.test(reason);

// What the person reads under "Run this?". Auto-approve's check marks a reason "Couldn't check: " when it couldn't judge the call.
function askReason(reason: string): string {
  if (sandboxAsk(reason)) return reason;
  const couldnt = "Couldn't check: ";
  return reason.startsWith(couldnt)
    ? `Auto-approve couldn’t check this: ${reason.slice(couldnt.length)}`
    : `Auto-approve’s check asks you: ${reason}`;
}

function toolState(t: ToolItem): { text: string; running?: boolean; fail?: boolean } {
  if (t.waiting) return { text: "waiting for you" };
  if (t.declined && !t.done) return { text: "declined" };
  if (!t.done) return { text: "running", running: true };
  if (stopped(t)) return { text: "stopped", fail: true };
  if (notRunWhy(t) !== null) return { text: "not run" };
  if (blocked(t)) return { text: "blocked by the sandbox", fail: true };
  if (!t.ok) return { text: "failed", fail: true };
  const lines = (t.output || "").split("\n").length;
  return { text: `${lines} line${lines === 1 ? "" : "s"}` };
}

function StateLabel({ s }: { s: { text: string; running?: boolean; fail?: boolean } }) {
  if (!s.text) return null;
  return (
    <span
      className={cn(
        "ml-auto flex shrink-0 items-center gap-1.5 text-[11.5px] text-text-3",
        s.running && "live-dot",
        s.fail && "font-semibold text-text",
      )}
    >
      {s.text}
    </span>
  );
}

// One tool call: a quiet row, opened for the command and its output.
function ToolCard({ tool, detail }: { tool: ToolItem; detail: Detail }) {
  // A browser call asks in words with a picture, so its arguments stay folded.
  const [open, setOpen] = useState(detail === "verbose" || (tool.waiting && !tool.summary));
  useEffect(() => {
    if (tool.waiting && !tool.summary) setOpen(true);
  }, [tool.waiting, tool.summary]);
  const command = tool.args && typeof tool.args === "object" ? (tool.args as { command?: unknown }).command : undefined;
  const extra = extraArgs(tool.args);
  const allow = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (tool.waiting) allow.current?.focus();
  }, [tool.waiting]);
  return (
    <div
      className={cn(
        "overflow-hidden rounded-md border border-border bg-bg font-ui text-[13px] leading-[1.45]",
        tool.done && !tool.ok && "border-dashed border-text-3",
      )}
    >
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="flex w-full select-none items-center gap-2.5 px-3 py-2 text-left hover:bg-surface"
      >
        <Chevron open={open} />
        <span className="shrink-0 font-code text-[12px] font-semibold">{tool.name}</span>
        <span className="min-w-0 flex-1 truncate font-code text-[12px] text-text-2">{describeArgs(tool.args)}</span>
        <StateLabel s={toolState(tool)} />
      </button>
      <Reveal open={open}>
        <div className="[&>pre]:m-0 [&>pre]:max-h-[380px] [&>pre]:overflow-auto [&>pre]:whitespace-pre-wrap [&>pre]:break-words [&>pre]:border-t [&>pre]:border-border [&>pre]:bg-surface [&>pre]:px-3.5 [&>pre]:py-3 [&>pre]:text-code [&>pre]:leading-[1.6]">
          {typeof command === "string" && <pre className="font-medium text-text">$ {command}</pre>}
          {extra && <pre className="text-text-2">{extra}</pre>}
          {tool.done &&
            (stopped(tool) ? (
              <pre className="font-ui text-text">
                Stopped: {notRunWhy(tool)}. Leeway stops every call that names a target outside the engagement's scope.
              </pre>
            ) : (
              <pre>{tool.output}</pre>
            ))}
        </div>
      </Reveal>
      {tool.waiting && tool.picture && <PagePicture picture={tool.picture} />}
      {tool.waiting && (
        <div className="flex items-center gap-2 border-t border-border bg-surface px-3 py-2.5">
          <span className="flex min-w-0 flex-1 flex-col">
            <span className="font-semibold">
              {tool.summary ? (
                <InWords text={`${tool.summary}?`} />
              ) : sandboxAsk(tool.reason) ? (
                "Run this without the sandbox?"
              ) : (
                "Run this?"
              )}
            </span>
            {tool.reason && <span className="text-[12px] text-text-3">{askReason(tool.reason)}</span>}
          </span>
          <Button onClick={() => void answerApproval(tool.id, false)}>Decline</Button>
          <Button ref={allow} variant="primary" onClick={() => void answerApproval(tool.id, true)}>
            Allow
          </Button>
        </div>
      )}
    </div>
  );
}

// A browser call in words, with the names it acts on in bold ("Click **Pay** on shop.example").
function InWords({ text }: { text: string }) {
  return (
    <>
      {text.split("**").map((part, i) =>
        i % 2 ? (
          <strong key={i} className="font-semibold">
            {part}
          </strong>
        ) : (
          <span key={i} className="font-normal">
            {part}
          </span>
        ),
      )}
    </>
  );
}

// The page a browser call acts on, small, with the element outlined.
function PagePicture({ picture }: { picture: NonNullable<ToolItem["picture"]> }) {
  const b = picture.box;
  const pct = (n: number, of: number) => `${(n / of) * 100}%`;
  return (
    <div className="border-t border-border bg-surface px-3 pt-2.5">
      <div className="relative max-w-[260px] overflow-hidden rounded-sm border border-border bg-white">
        <img
          alt="The page"
          src={`data:image/jpeg;base64,${picture.data}`}
          className="block h-auto w-full"
          draggable={false}
        />
        {b && (
          <div
            className="pointer-events-none absolute rounded-[3px] border-2 border-[#2f6feb]"
            style={{
              left: pct(b.x, picture.width),
              top: pct(b.y, picture.height),
              width: pct(b.w, picture.width),
              height: pct(b.h, picture.height),
            }}
          />
        )}
      </div>
    </div>
  );
}

function summarize(tools: ToolItem[]): string {
  const counts = new Map<string, number>();
  const skipped = new Map<string, number>();
  const stops = new Map<string, number>();
  for (const t of tools) {
    const m = stopped(t) ? stops : notRunWhy(t) === null ? counts : skipped;
    m.set(t.name, (m.get(t.name) || 0) + 1);
  }
  const parts: string[] = [];
  for (const [name, n] of counts) {
    if (name === "bash") parts.push(n === 1 ? "ran a command" : `ran ${n} commands`);
    else if (name === "update_plan") parts.push("updated the plan");
    else parts.push(n === 1 ? `used ${name}` : `used ${name} ${n} times`);
  }
  for (const [name, n] of skipped) {
    if (name === "bash") parts.push(n === 1 ? "didn't run a command" : `didn't run ${n} commands`);
    else parts.push(n === 1 ? `didn't use ${name}` : `didn't use ${name} ${n} times`);
  }
  for (const [name, n] of stops) {
    if (name === "bash") parts.push(n === 1 ? "stopped a command" : `stopped ${n} commands`);
    else parts.push(n === 1 ? `stopped ${name}` : `stopped ${name} ${n} times`);
  }
  const text = parts.join(", ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

// A run of tool calls in Normal and Thinking: one row ("Ran 3 commands"), opened to show each call.
function StepsGroup({ tools }: { tools: ToolItem[] }) {
  const [open, setOpen] = useState(false);
  const live = tools.find((t) => !t.done);
  const waiting = tools.some((t) => t.waiting);
  const done = tools.filter((t) => t.done);
  const failed = done.filter((t) => !t.ok && notRunWhy(t) === null).length;
  const sandboxed = done.filter(blocked).length;
  const skippedOne = done.find((t) => notRunWhy(t) !== null);
  const why = skippedOne ? notRunWhy(skippedOne) : null;
  const stop = !!skippedOne && stopped(skippedOne);
  // While a call runs, the row names it; once all are done, it counts them.
  const label = live ? `${waiting ? "Asking to run" : "Running"} ${live.name}` : summarize(done);
  const state = waiting
    ? { text: "waiting for you" }
    : live
      ? { text: "running", running: true }
      : sandboxed
        ? { text: `${sandboxed} blocked by the sandbox`, fail: true }
        : stop
          ? { text: "stopped", fail: true }
          : failed
            ? { text: `${failed} failed`, fail: true }
            : { text: "" };
  const shown = open || waiting;
  return (
    <div className="font-ui text-[13px] leading-[1.45]">
      <button
        type="button"
        aria-expanded={shown}
        onClick={() => setOpen(!open)}
        className="flex w-full items-center gap-2.5 rounded-sm px-0.5 py-1.5 text-left text-text-2 hover:text-text"
      >
        <Chevron open={shown} />
        <span className="shrink-0 font-[550]">{label}</span>
        {live ? (
          <span className="min-w-0 flex-1 truncate font-code text-[12px] text-text-3">{describeArgs(live.args)}</span>
        ) : (
          <span className="min-w-0 flex-1 truncate text-[12px] text-text-3" title={why || undefined}>
            {why ? (stop ? why : `Not run: ${why}`) : ""}
          </span>
        )}
        <StateLabel s={state} />
      </button>
      <Reveal open={shown}>
        <StepsBody tools={tools} />
      </Reveal>
    </div>
  );
}

function StepsBody({ tools }: { tools: ToolItem[] }): ReactNode {
  return (
    <div className="ml-2 flex flex-col gap-2 border-l border-border-strong pb-0.5 pl-6 pt-1.5">
      {tools.map((t) => (
        <ToolCard key={t.id} tool={t} detail="normal" />
      ))}
    </div>
  );
}
