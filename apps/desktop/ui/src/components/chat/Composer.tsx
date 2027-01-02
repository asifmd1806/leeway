import {
  ArrowUp,
  AtSign,
  AudioLines,
  ChevronDown,
  Laptop,
  Pencil,
  Plus,
  Server,
  Square,
  SquareSlash,
  X,
} from "lucide-react";
import { asPerm, PERMS, permName, permOf, SCHEDULE_PERMS, type Perm } from "@/lib/permissions";
import { DropdownMenu } from "radix-ui";
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { composerInput, composerShell } from "@/components/ui/composer";
import { MenuContent, MenuHeading, MenuItem, MenuSep } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { mdLines, onEnter, onTab, wrap, type Edit } from "@/lib/mdinput";
import type { ModelChoice } from "@/lib/types";
import {
  interrupt,
  isCommand,
  mainQueueKey,
  openSettings,
  pickModel,
  refreshSessionModels,
  send,
  sendText,
  setDraft,
  setPermission,
  takeDraft,
  takeSuggestion,
  useApp,
} from "@/store/app";
import { dropQueued, editQueued, enqueue, setEditing, takeQueued, useQueue, type Queued } from "@/store/queue";
import { toast } from "@/store/toast";
import { useUi } from "@/store/ui";
import { SuggestList, useSuggest, type Suggest } from "./Suggest";

// The message box: one bar with the plus menu, the message and Send
// (or Stop while a turn runs). Enter sends,
// Shift+Enter starts a new line, Ctrl/Cmd+Enter always sends, Tab takes a suggested message. The message is Markdown
// typed as plain text (lib/mdinput.ts): its markers are drawn lighter under the see-through textarea, Enter carries a
// list or quote on (an empty item ends it) and adds lines in a ``` block, Tab and Shift+Tab move list items, and
// Ctrl/Cmd+B, I and K make the selection bold, italic or a link (with nothing selected, B and K stay the window's keys). `/` at the start lists commands and skills, `@` lists
// the session's files (see Suggest); the plus menu starts either. Under the bar: the computer the session runs on on
// the left, its model and permission mode on the right. Undo and Compact are the /undo and /compact commands (and in
// the Ctrl+K palette).
// While the agent works, Enter (and Send, which takes Stop's place once something is typed) follows Settings > Session
// > Enter while the agent works: add the message to the conversation's queue (store/queue.ts), shown above the bar, or
// send it into the running turn at once. Each queued message can be edited where it stands, sent into the turn with
// its own button, or taken out; when the turn ends, the first is sent. A turn said in talking mode while the agent
// works goes into the queue too. The queue moves only while its conversation is on screen. A bot's chats have no
// queue: whatever is typed or said there while the bot works goes into the turn at once.
// In a side panel tab the same box writes to that tab's conversation: `side` gives its draft, model and permission
// mode, and what Send, Stop and the pickers do there.
export interface SideBox {
  session: string;
  draft: string;
  setDraft: (text: string) => void;
  send: () => void;
  /** Send a message now: a new turn, or, while one runs, into it. */
  sendText: (text: string, spoken?: boolean) => void;
  stop: () => void;
  busy: boolean;
  project: string | null;
  space: string | null;
  model: { provider: string; model: string } | null;
  models: ModelChoice[];
  switching: boolean;
  pickModel: (value: string) => void;
  refreshModels: () => void;
  perm: Perm;
  setPerm: (mode: Perm) => void;
}

export function Composer({ side }: { side?: SideBox } = {}) {
  const mainWorker = useApp((s) => s.worker);
  const mainBusy = useApp((s) => s.busy);
  const mainDraft = useApp((s) => s.draft);
  const mainSuggestion = useApp((s) => s.suggestion);
  const focus = useApp((s) => s.focusInput);
  const ref = useRef<HTMLTextAreaElement>(null);
  const worker = side ? 1 : mainWorker;
  const busy = side ? side.busy : mainBusy;
  const draft = side ? side.draft : mainDraft;
  const suggestion = side ? null : mainSuggestion;
  const put = side ? side.setDraft : setDraft;
  const go = side ? side.send : () => void send();
  const key = useApp((s) => (side ? side.session : mainQueueKey(s)));
  const enter = useUi((s) => s.chat.enter);
  // A bot's chats never queue: what is said to a bot goes into its conversation at once.
  const bot = useApp((s) => {
    const id = side ? side.project : s.projectId;
    return !!id && s.bots.some((b) => b.id === id);
  });
  const steer = enter === "steer" || bot;
  const now = (text: string, spoken = false) => (side ? side.sendText(text, spoken) : void sendText(text, spoken));
  // Enter or Send: a new turn when the agent is free; while it works, to the queue or into the turn.
  const submit = () => {
    if (!busy) return go();
    const text = draft.trim();
    if (!text) return;
    if (side) side.setDraft("");
    else takeDraft();
    if (steer && !isCommand(text)) now(text);
    else enqueue(key, text);
  };

  useLayoutEffect(() => {
    const t = ref.current;
    if (!t) return;
    t.style.height = "auto";
    t.style.height = `${Math.min(t.scrollHeight, window.innerHeight * 0.4)}px`;
  }, [draft]);
  useEffect(() => {
    if (focus && !side) ref.current?.focus();
  }, [focus]);
  const menu = useSuggest(ref, draft, put);

  const off = !worker;
  return (
    <footer
      data-workspace-composer={side ? undefined : ""}
      className={cn("flex shrink-0 flex-col items-center pb-3 pt-1.5", side ? "px-3" : "px-6")}
    >
      <div className="flex w-full max-w-[calc(var(--measure)*var(--size-chat))] flex-col gap-1.5">
        <QueueList queueKey={key} busy={busy} off={off} now={now} />
        <form
          className={composerShell}
          onSubmit={(e) => {
            e.preventDefault();
            submit();
          }}
        >
          <PlusMenu menu={menu} box={ref} off={off} draft={draft} />
          <div className="relative flex min-w-0 flex-1 self-center">
            <Backdrop text={draft} box={ref} />
            <textarea
              ref={ref}
              rows={1}
              aria-label="Message"
              disabled={off}
              value={draft}
              placeholder={suggestion ? `${suggestion}   (Tab to use)` : "Message the agent"}
              role="combobox"
              aria-expanded={menu.open && menu.rows.length > 0}
              aria-controls={menu.open ? "composer-suggest" : undefined}
              aria-activedescendant={menu.open && menu.rows.length ? `composer-suggest-${menu.active}` : undefined}
              aria-autocomplete="list"
              className={cn(composerInput, "md-input px-0.5", suggestion && "suggesting")}
              onChange={(e) => {
                put(e.target.value);
                menu.onCaret(e.target.selectionStart ?? e.target.value.length);
              }}
              onSelect={(e) => menu.onCaret(e.currentTarget.selectionStart ?? 0)}
              onBlur={() => menu.onCaret(-1)}
              onScroll={(e) => syncScroll(e.currentTarget)}
              onKeyDown={(e) => {
                if (menu.onKey(e)) return;
                const t = e.currentTarget;
                const mod = e.ctrlKey || e.metaKey;
                if (e.nativeEvent.isComposing) return;
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  const edit = mod ? null : onEnter(t.value, t.selectionStart, t.selectionEnd);
                  if (edit) apply(t, edit);
                  else submit();
                } else if (e.key === "Tab" && !mod && !e.altKey) {
                  const edit = onTab(t.value, t.selectionStart, t.selectionEnd, e.shiftKey);
                  if (edit) {
                    e.preventDefault();
                    apply(t, edit);
                  } else if (!e.shiftKey && !side && takeSuggestion()) e.preventDefault();
                } else if (mod && !e.shiftKey && !e.altKey) {
                  const kind = WRAP_KEYS[e.key.toLowerCase()];
                  const edit = kind ? wrap(t.value, t.selectionStart, t.selectionEnd, kind) : null;
                  if (edit) {
                    // Kept from the window, whose Ctrl/Cmd+B and K would act on the same press.
                    e.preventDefault();
                    e.stopPropagation();
                    apply(t, edit);
                  }
                }
              }}
            />
          </div>
          {busy && !draft.trim() ? (
            <Tip label="Stop this turn">
              <Button size="round" aria-label="Stop" onClick={() => (side ? side.stop() : void interrupt())}>
                <Square className="!size-3.5 fill-current" />
              </Button>
            </Tip>
          ) : (
            <Tip label={!busy ? "Send" : enter === "steer" ? "Send now" : "Add to queue"}>
              <Button
                type="submit"
                variant="primary"
                size="round"
                aria-label={!busy ? "Send" : enter === "steer" ? "Send now" : "Add to queue"}
                disabled={off || !draft.trim()}
              >
                <ArrowUp />
              </Button>
            </Tip>
          )}
          <SuggestList s={menu} />
        </form>
        {worker ? (
          <div className="flex min-w-0 items-center gap-1 px-1.5">
            <RunsOn side={side} />
            <span className="flex-1" />
            <ModelPicker side={side} />
            <PermissionPicker side={side} />
          </div>
        ) : null}
      </div>
    </footer>
  );
}

const WRAP_KEYS: Record<string, "bold" | "italic" | "link" | undefined> = {
  b: "bold",
  i: "italic",
  k: "link",
};

const NO_QUEUE: Queued[] = [];

// The conversation's queued messages, above the bar, first to be sent at the top. While the agent is free and no
// message is being edited, the first one is sent.
function QueueList({
  queueKey,
  busy,
  off,
  now,
}: {
  queueKey: string;
  busy: boolean;
  off: boolean;
  now: (text: string, spoken?: boolean) => void;
}) {
  const list = useQueue((s) => s.lists[queueKey] ?? NO_QUEUE);
  const editing = useQueue((s) => s.editing[queueKey] ?? null);
  const latest = useRef(now);
  latest.current = now;
  useEffect(() => {
    if (busy || off || editing !== null || !list.length) return;
    const q = takeQueued(queueKey);
    if (q) latest.current(q.text, q.spoken);
  }, [busy, off, editing, list, queueKey]);
  if (!list.length) return null;
  const sendNow = (q: Queued, text: string) => {
    const t = text.trim();
    if (!t) return dropQueued(queueKey, q.id);
    if (busy && isCommand(t)) return toast("Wait for the turn to finish, or press Stop, then use the command.");
    if (takeQueued(queueKey, q.id)) now(t, q.spoken);
  };
  return (
    <ol aria-label="Queued messages" className="flex flex-col gap-1">
      {list.map((q) => (
        <QueueRow
          key={q.id}
          q={q}
          editing={editing === q.id}
          off={off}
          onEdit={(on) => setEditing(queueKey, on ? q.id : null)}
          onSave={(text) => (editQueued(queueKey, q.id, text), setEditing(queueKey, null))}
          onSend={(text) => sendNow(q, text)}
          onDrop={() => dropQueued(queueKey, q.id)}
        />
      ))}
    </ol>
  );
}

function QueueRow({
  q,
  editing,
  off,
  onEdit,
  onSave,
  onSend,
  onDrop,
}: {
  q: Queued;
  editing: boolean;
  off: boolean;
  onEdit: (on: boolean) => void;
  onSave: (text: string) => void;
  onSend: (text: string) => void;
  onDrop: () => void;
}) {
  const [text, setText] = useState(q.text);
  const ref = useRef<HTMLTextAreaElement>(null);
  const done = useRef(false); // Escape or a button ended the edit: the blur that follows saves nothing
  useEffect(() => {
    if (!editing) return;
    done.current = false;
    setText(q.text);
    const t = ref.current;
    if (t) {
      t.focus();
      t.setSelectionRange(t.value.length, t.value.length);
    }
  }, [editing]);
  useLayoutEffect(() => {
    const t = ref.current;
    if (!t) return;
    t.style.height = "auto";
    t.style.height = `${Math.min(t.scrollHeight, 160)}px`;
  }, [text, editing]);
  return (
    <li
      className={cn(
        "flex items-start gap-1 rounded-[14px] border py-1 pl-3 pr-1 text-[13px]",
        editing ? "border-border-strong bg-bg" : "border-border bg-surface",
      )}
    >
      {q.spoken ? <AudioLines aria-label="Spoken" className="mt-[5px] size-3.5 shrink-0 text-text-3" /> : null}
      {editing ? (
        <textarea
          ref={ref}
          rows={1}
          aria-label="Queued message"
          value={text}
          className="min-h-6 min-w-0 flex-1 resize-none border-0 bg-transparent py-[3px] font-chat leading-[1.45] text-text outline-none"
          onChange={(e) => setText(e.target.value)}
          onBlur={() => done.current || onSave(text)}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              done.current = true;
              onSave(text);
            } else if (e.key === "Escape") {
              e.preventDefault();
              e.stopPropagation();
              done.current = true;
              onEdit(false);
            }
          }}
        />
      ) : (
        <button
          type="button"
          className="min-w-0 flex-1 truncate py-[3px] text-left font-chat leading-[1.45] text-text-2 hover:text-text"
          title={q.text}
          onClick={() => onEdit(true)}
        >
          {q.text}
        </button>
      )}
      {editing ? null : (
        <Tip label="Edit">
          <Button size="act" variant="ghost" aria-label="Edit" className="mt-0.5" onClick={() => onEdit(true)}>
            <Pencil />
          </Button>
        </Tip>
      )}
      <Tip label="Send now">
        <Button
          size="act"
          variant="ghost"
          aria-label="Send now"
          className="mt-0.5"
          disabled={off}
          // Kept from the textarea, whose blur would save before the press.
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => {
            done.current = true;
            if (editing) onEdit(false);
            onSend(editing ? text : q.text);
          }}
        >
          <ArrowUp />
        </Button>
      </Tip>
      <Tip label="Remove">
        <Button
          size="act"
          variant="ghost"
          aria-label="Remove"
          className="mt-0.5"
          onMouseDown={(e) => e.preventDefault()}
          onClick={onDrop}
        >
          <X />
        </Button>
      </Tip>
    </li>
  );
}

// Makes a key's edit through the browser's own editing, so Undo takes it back like typing.
function apply(t: HTMLTextAreaElement, edit: Edit) {
  t.setSelectionRange(edit.from, edit.to);
  const ok = edit.insert
    ? document.execCommand?.("insertText", false, edit.insert)
    : edit.from === edit.to || document.execCommand?.("delete");
  if (!ok) {
    t.setRangeText(edit.insert, edit.from, edit.to, "end");
    t.dispatchEvent(new Event("input", { bubbles: true }));
  }
  if (edit.select) t.setSelectionRange(edit.select[0], edit.select[1]);
}

// Keeps the drawn copy under the textarea scrolled with it.
function syncScroll(t: HTMLTextAreaElement) {
  const under = t.previousElementSibling;
  if (under instanceof HTMLElement) under.scrollTop = t.scrollTop;
}

// The message drawn under the see-through textarea, with its Markdown shown (lib/mdinput.ts). It has the textarea's
// box, font and wrapping, so each letter sits under the one typed.
const Backdrop = memo(function Backdrop({
  text,
  box,
}: {
  text: string;
  box: React.RefObject<HTMLTextAreaElement | null>;
}) {
  const lines = useMemo(() => mdLines(text), [text]);
  useLayoutEffect(() => {
    if (box.current) syncScroll(box.current);
  }, [text, box]);
  return (
    <div
      aria-hidden
      className="md-backdrop pointer-events-none absolute inset-0 overflow-y-auto whitespace-pre-wrap px-0.5 py-[5px] font-chat text-chat leading-[1.55] [overflow-wrap:break-word]"
    >
      {lines.map((toks, i) => (
        <span key={i}>
          {i > 0 && "\n"}
          {toks.map(([t, cls], j) =>
            cls ? (
              <span
                key={j}
                className={cls
                  .split(" ")
                  .map((c) => `md-${c}`)
                  .join(" ")}
              >
                {t}
              </span>
            ) : (
              t
            ),
          )}
        </span>
      ))}
      {text.endsWith("\n") ? " " : null}
    </div>
  );
});

// The plus at the start of the bar: add a file (starts an `@`) or pick a command or skill (starts a `/`).
function PlusMenu({
  menu,
  box,
  off,
  draft,
}: {
  menu: Suggest;
  box: React.RefObject<HTMLTextAreaElement | null>;
  off: boolean;
  draft: string;
}) {
  const file = () => {
    const t = box.current;
    const at = t && document.activeElement === t ? (t.selectionStart ?? draft.length) : draft.length;
    const before = draft.slice(0, at);
    const word = before && !/\s$/.test(before) ? " @" : "@";
    menu.put(before + word + draft.slice(at), at + word.length);
  };
  const command = () => {
    if (draft.startsWith("/")) return menu.put(draft, 1);
    menu.put(draft ? `/ ${draft.replace(/^\s+/, "")}` : "/", 1);
  };
  return (
    <DropdownMenu.Root>
      <Tip label="Add">
        <DropdownMenu.Trigger asChild disabled={off}>
          <Button size="round" variant="ghost" aria-label="Add" className="text-text-2">
            <Plus />
          </Button>
        </DropdownMenu.Trigger>
      </Tip>
      <MenuContent align="start" className="w-[220px]" onCloseAutoFocus={(e) => e.preventDefault()}>
        <MenuItem onSelect={file}>
          <AtSign />
          Add a file
        </MenuItem>
        <MenuItem onSelect={command}>
          <SquareSlash />
          Commands and skills
        </MenuItem>
      </MenuContent>
    </DropdownMenu.Root>
  );
}

// The computer the open session runs on: this one, or the SSH host its project's folder is on.
function RunsOn({ side }: { side?: SideBox }) {
  const project = useApp((s) => {
    const space = side ? side.space : s.spaceId;
    const id = side ? side.project : s.projectId;
    return space ? s.spaces.find((p) => p.id === space) : id ? s.projects.find((p) => p.id === id) : undefined;
  });
  const host = project?.workdir.kind === "ssh" ? project.workdir.host || "" : "";
  const Icon = host ? Server : Laptop;
  return (
    <span className="inline-flex min-w-0 shrink-[4] items-center gap-1.5 px-1 py-[5px] text-[12.5px] text-text-3 [&_svg]:size-3.5 [&_svg]:shrink-0">
      <Icon />
      <span className="truncate">{host || "This computer"}</span>
    </span>
  );
}

// The open session's permission mode: Auto-approve, Approve all or Ask. It changes this session only, from its next tool call; new
// sessions follow Settings > Session > Permissions. A bot's chat and threads list only the bot's two choices, by its own names.
function PermissionPicker({ side }: { side?: SideBox }) {
  const worker = useApp((s) => s.worker);
  const mainValue = useApp((s) => s.perm);
  const value = side ? side.perm : mainValue;
  const mainProject = useApp((s) => s.projectId);
  const project = side ? side.project : mainProject;
  const bot = useApp((s) => !!project && s.bots.some((b) => b.id === project));
  const mode = permOf(value);
  const title = permName(mode.value, bot, true);
  if (!worker && !side) return null;
  return (
    <DropdownMenu.Root>
      <Tip side="top" label={`Permissions for this session: ${title}`}>
        <DropdownMenu.Trigger asChild>
          <button
            type="button"
            aria-label={`Permissions: ${title}`}
            className="inline-flex min-w-0 shrink-0 items-center gap-1 rounded-sm px-[9px] py-[5px] text-[12.5px] text-text-2 hover:enabled:bg-surface-2 hover:enabled:text-text disabled:opacity-60 [&_svg]:size-3.5 [&_svg]:shrink-0"
          >
            <span className="truncate">{permName(mode.value, bot)}</span>
            <ChevronDown className="!size-3 text-text-3" />
          </button>
        </DropdownMenu.Trigger>
      </Tip>
      <MenuContent align="end" className={bot ? "w-[270px]" : "w-[320px]"}>
        <MenuHeading>Permissions for this session</MenuHeading>
        <DropdownMenu.RadioGroup
          value={value}
          onValueChange={(v) => (side ? side.setPerm(asPerm(v)) : void setPermission(asPerm(v)))}
        >
          {(bot ? SCHEDULE_PERMS : PERMS).map((m) => (
            <DropdownMenu.RadioItem
              key={m.value}
              value={m.value}
              className="group relative flex cursor-pointer select-none gap-2.5 rounded-sm py-[7px] pl-2.5 pr-8 outline-none data-[highlighted]:bg-surface-2 [&_svg]:mt-0.5 [&_svg]:size-4 [&_svg]:shrink-0"
            >
              <m.icon />
              <span className="flex min-w-0 flex-col gap-0.5">
                <span className="font-[450] group-data-[state=checked]:font-semibold">
                  {permName(m.value, bot, true)}
                </span>
                {bot ? null : <span className="text-[12px] leading-snug text-text-3">{m.help}</span>}
              </span>
              <DropdownMenu.ItemIndicator className="absolute right-2.5 top-[13px] size-1.5 rounded-full bg-text" />
            </DropdownMenu.RadioItem>
          ))}
        </DropdownMenu.RadioGroup>
        {bot ? null : (
          <>
            <MenuSep />
            <DropdownMenu.Item
              className="cursor-pointer select-none rounded-sm px-2.5 py-[7px] text-[12.5px] text-text-2 outline-none data-[highlighted]:bg-surface-2"
              onSelect={() => void openSettings("session")}
            >
              Default for new sessions…
            </DropdownMenu.Item>
          </>
        )}
      </MenuContent>
    </DropdownMenu.Root>
  );
}

// The model this session's next message goes to, grouped by provider.
function ModelPicker({ side }: { side?: SideBox }) {
  const mainModels = useApp((s) => s.models);
  const mainModel = useApp((s) => s.model);
  const mainBusy = useApp((s) => s.busy);
  const mainSwitching = useApp((s) => s.switching);
  const loading = useApp((s) => !side && s.modelsLoading);
  const error = useApp((s) => !side && s.modelsError);
  const models = side ? side.models : mainModels;
  const model = side ? side.model : mainModel;
  const busy = side ? side.busy : mainBusy;
  const switching = side ? side.switching : mainSwitching;
  const providers = useApp((s) => s.info?.providers);
  if (!model) return null;
  const value = `${model.provider}/${model.model}`;
  const shown = models.find((m) => m.value === value)?.name || model.model;
  const label = (name: string) => providers?.find((p) => p.name === name)?.label || name;
  const groups = new Map<string, ModelChoice[]>();
  for (const m of models) {
    if (error && m.value !== value) continue;
    groups.set(m.provider, [...(groups.get(m.provider) || []), m]);
  }
  return (
    <DropdownMenu.Root
      onOpenChange={(open) => {
        if (open) side ? side.refreshModels() : void refreshSessionModels();
      }}
    >
      <Tip label={`The model for this session's next message: ${model.model} · ${model.provider}`}>
        <DropdownMenu.Trigger asChild disabled={busy || switching}>
          <button
            type="button"
            aria-label="Model"
            className={cn(
              "inline-flex min-w-0 max-w-[240px] items-center gap-1 rounded-sm px-[9px] py-[5px] text-[12.5px] text-text-2 hover:enabled:bg-surface-2 hover:enabled:text-text disabled:opacity-60 max-[860px]:max-w-[160px]",
              side && "max-w-[120px] shrink-0 max-[860px]:max-w-[120px]",
            )}
          >
            <span className="truncate">{shown}</span>
            <ChevronDown className="size-3 shrink-0 text-text-3" />
          </button>
        </DropdownMenu.Trigger>
      </Tip>
      {/* Capped so a long list scrolls inside the menu; each provider's heading stays at the top while its models scroll by. */}
      <MenuContent className="max-h-[min(420px,var(--radix-dropdown-menu-content-available-height))] w-[300px] max-w-[360px] pt-0">
        {(loading || error) && (
          <div role="status" className="px-2.5 py-2 text-[12px] text-text-3">
            {loading ? "Updating models…" : "Couldn't refresh models. Close and reopen the picker to try again."}
          </div>
        )}
        <DropdownMenu.RadioGroup value={value} onValueChange={(v) => (side ? side.pickModel(v) : void pickModel(v))}>
          {[...groups].map(([provider, list], i) => (
            <div key={provider}>
              {i > 0 && <MenuSep />}
              <MenuHeading className="sticky top-0 z-10 bg-bg pt-2">{label(provider)}</MenuHeading>
              {list.map((m) => (
                <DropdownMenu.RadioItem
                  key={m.value}
                  value={m.value}
                  disabled={loading || error}
                  className="relative flex cursor-pointer select-none items-center rounded-sm py-[7px] pl-2.5 pr-8 outline-none data-[highlighted]:bg-surface-2 data-[state=checked]:font-semibold data-[disabled]:opacity-60"
                >
                  {m.unlisted ? (
                    <span className="flex min-w-0 flex-col">
                      <span className="truncate">{m.name || m.model}</span>
                      <span className="text-[11px] font-normal text-text-3">Current · not in model picker</span>
                    </span>
                  ) : m.name ? (
                    <span className="flex min-w-0 flex-col">
                      <span className="truncate">{m.name}</span>
                      <span className="truncate font-code text-[11px] font-normal text-text-3">{m.model}</span>
                    </span>
                  ) : (
                    <span className="truncate">{m.model}</span>
                  )}
                  <DropdownMenu.ItemIndicator className="absolute right-2.5 size-1.5 rounded-full bg-text" />
                </DropdownMenu.RadioItem>
              ))}
            </div>
          ))}
        </DropdownMenu.RadioGroup>
      </MenuContent>
    </DropdownMenu.Root>
  );
}
