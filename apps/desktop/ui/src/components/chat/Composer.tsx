import { ArrowUp, AtSign, ChevronDown, Laptop, Plus, Server, Square, SquareSlash } from "lucide-react";
import { asPerm, PERMS, permOf } from "@/lib/permissions";
import { DropdownMenu } from "radix-ui";
import { useEffect, useLayoutEffect, useRef } from "react";
import { Button } from "@/components/ui/button";
import { MenuContent, MenuHeading, MenuItem, MenuSep } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import type { ModelChoice } from "@/lib/types";
import { interrupt, openSettings, pickModel, send, setDraft, setPermission, takeSuggestion, useApp } from "@/store/app";
import { SuggestList, useSuggest, type Suggest } from "./Suggest";

// The message box: one bar with the plus menu, the message and Send (or Stop while a turn runs). Enter sends,
// Shift+Enter starts a new line, Tab takes a suggested message. `/` at the start lists commands and skills, `@` lists
// the session's files (see Suggest); the plus menu starts either. Under the bar: the computer the session runs on on
// the left, its model and permission mode on the right. Undo and Compact are the /undo and /compact commands (and in
// the Ctrl+K palette).
export function Composer() {
  const worker = useApp((s) => s.worker);
  const busy = useApp((s) => s.busy);
  const draft = useApp((s) => s.draft);
  const suggestion = useApp((s) => s.suggestion);
  const focus = useApp((s) => s.focusInput);
  const ref = useRef<HTMLTextAreaElement>(null);

  useLayoutEffect(() => {
    const t = ref.current;
    if (!t) return;
    t.style.height = "auto";
    t.style.height = `${Math.min(t.scrollHeight, window.innerHeight * 0.4)}px`;
  }, [draft]);
  useEffect(() => {
    if (focus) ref.current?.focus();
  }, [focus]);
  const menu = useSuggest(ref, draft, setDraft);

  const off = !worker;
  return (
    <footer className="flex flex-col items-center px-6 pb-3 pt-1.5">
      <div className="flex w-full max-w-[calc(var(--measure)*var(--size-chat))] flex-col gap-1.5">
        <form
          className="relative flex items-end gap-1.5 rounded-[22px] border border-border-strong bg-bg p-1.5 shadow-pop transition-colors focus-within:border-text-3"
          onSubmit={(e) => {
            e.preventDefault();
            void send();
          }}
        >
          <PlusMenu menu={menu} box={ref} off={off} />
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
            className={cn(
              "max-h-[40vh] min-h-8 flex-1 resize-none self-center overflow-y-auto border-0 bg-transparent px-0.5 py-[5px] font-chat text-chat leading-[1.55] outline-none disabled:cursor-not-allowed",
              suggestion && "suggesting",
            )}
            onChange={(e) => {
              setDraft(e.target.value);
              menu.onCaret(e.target.selectionStart ?? e.target.value.length);
            }}
            onSelect={(e) => menu.onCaret(e.currentTarget.selectionStart ?? 0)}
            onBlur={() => menu.onCaret(-1)}
            onKeyDown={(e) => {
              if (menu.onKey(e)) return;
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                void send();
              } else if (e.key === "Tab" && !e.shiftKey && takeSuggestion()) {
                e.preventDefault();
              }
            }}
          />
          {busy ? (
            <Tip label="Stop this turn">
              <Button size="round" aria-label="Stop" onClick={() => void interrupt()}>
                <Square className="!size-3.5 fill-current" />
              </Button>
            </Tip>
          ) : (
            <Tip label="Send">
              <Button type="submit" variant="primary" size="round" aria-label="Send" disabled={off || !draft.trim()}>
                <ArrowUp />
              </Button>
            </Tip>
          )}
          <SuggestList s={menu} />
        </form>
        {worker ? (
          <div className="flex min-w-0 items-center gap-1 px-1.5">
            <RunsOn />
            <span className="flex-1" />
            <ModelPicker />
            <PermissionPicker />
          </div>
        ) : null}
      </div>
    </footer>
  );
}

// The plus at the start of the bar: add a file (starts an `@`) or pick a command or skill (starts a `/`).
function PlusMenu({ menu, box, off }: { menu: Suggest; box: React.RefObject<HTMLTextAreaElement | null>; off: boolean }) {
  const draft = useApp((s) => s.draft);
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
function RunsOn() {
  const project = useApp((s) => (s.projectId ? s.projects.find((p) => p.id === s.projectId) : undefined));
  const host = project?.workdir.kind === "ssh" ? project.workdir.host || "" : "";
  const Icon = host ? Server : Laptop;
  return (
    <span className="inline-flex min-w-0 items-center gap-1.5 px-1 py-[5px] text-[12.5px] text-text-3 [&_svg]:size-3.5 [&_svg]:shrink-0">
      <Icon />
      <span className="truncate">{host || "This computer"}</span>
    </span>
  );
}

// The open session's permission mode: Auto-approve, Approve all or Ask. It changes this session only, from its next tool call; new
// sessions follow Settings > Session > Permissions.
function PermissionPicker() {
  const worker = useApp((s) => s.worker);
  const value = useApp((s) => s.perm);
  const mode = permOf(value);
  if (!worker) return null;
  return (
    <DropdownMenu.Root>
      <Tip side="top" label={`Permissions for this session: ${mode.title}`}>
        <DropdownMenu.Trigger asChild>
          <button
            type="button"
            aria-label={`Permissions: ${mode.title}`}
            className="inline-flex min-w-0 shrink-0 items-center gap-1 rounded-sm px-[9px] py-[5px] text-[12.5px] text-text-2 hover:enabled:bg-surface-2 hover:enabled:text-text disabled:opacity-60 [&_svg]:size-3.5 [&_svg]:shrink-0"
          >
            <span className="truncate">{mode.label}</span>
            <ChevronDown className="!size-3 text-text-3" />
          </button>
        </DropdownMenu.Trigger>
      </Tip>
      <MenuContent align="end" className="w-[320px]">
        <MenuHeading>Permissions for this session</MenuHeading>
        <DropdownMenu.RadioGroup value={value} onValueChange={(v) => void setPermission(asPerm(v))}>
          {PERMS.map((m) => (
            <DropdownMenu.RadioItem
              key={m.value}
              value={m.value}
              className="group relative flex cursor-pointer select-none gap-2.5 rounded-sm py-[7px] pl-2.5 pr-8 outline-none data-[highlighted]:bg-surface-2 [&_svg]:mt-0.5 [&_svg]:size-4 [&_svg]:shrink-0"
            >
              <m.icon />
              <span className="flex min-w-0 flex-col gap-0.5">
                <span className="font-[450] group-data-[state=checked]:font-semibold">{m.title}</span>
                <span className="text-[12px] leading-snug text-text-3">{m.help}</span>
              </span>
              <DropdownMenu.ItemIndicator className="absolute right-2.5 top-[13px] size-1.5 rounded-full bg-text" />
            </DropdownMenu.RadioItem>
          ))}
        </DropdownMenu.RadioGroup>
        <MenuSep />
        <DropdownMenu.Item
          className="cursor-pointer select-none rounded-sm px-2.5 py-[7px] text-[12.5px] text-text-2 outline-none data-[highlighted]:bg-surface-2"
          onSelect={() => void openSettings("session")}
        >
          Default for new sessions…
        </DropdownMenu.Item>
      </MenuContent>
    </DropdownMenu.Root>
  );
}

// The model this session's next message goes to, grouped by provider.
function ModelPicker() {
  const models = useApp((s) => s.models);
  const model = useApp((s) => s.model);
  const busy = useApp((s) => s.busy);
  const switching = useApp((s) => s.switching);
  const providers = useApp((s) => s.info?.providers);
  if (!model) return null;
  const value = `${model.provider}/${model.model}`;
  const shown = models.find((m) => m.value === value)?.name || model.model;
  const label = (name: string) => providers?.find((p) => p.name === name)?.label || name;
  const groups = new Map<string, ModelChoice[]>();
  for (const m of models) groups.set(m.provider, [...(groups.get(m.provider) || []), m]);
  return (
    <DropdownMenu.Root>
      <Tip label={`The model for this session's next message: ${model.model} · ${model.provider}`}>
        <DropdownMenu.Trigger asChild disabled={busy || switching}>
          <button
            type="button"
            aria-label="Model"
            className="inline-flex min-w-0 max-w-[240px] items-center gap-1 rounded-sm px-[9px] py-[5px] text-[12.5px] text-text-2 hover:enabled:bg-surface-2 hover:enabled:text-text disabled:opacity-60 max-[860px]:max-w-[160px]"
          >
            <span className="truncate">{shown}</span>
            <ChevronDown className="size-3 shrink-0 text-text-3" />
          </button>
        </DropdownMenu.Trigger>
      </Tip>
      {/* Capped so a long list scrolls inside the menu; each provider's heading stays at the top while its models scroll by. */}
      <MenuContent className="max-h-[min(420px,var(--radix-dropdown-menu-content-available-height))] w-[300px] max-w-[360px] pt-0">
        <DropdownMenu.RadioGroup value={value} onValueChange={(v) => void pickModel(v)}>
          {[...groups].map(([provider, list], i) => (
            <div key={provider}>
              {i > 0 && <MenuSep />}
              <MenuHeading className="sticky top-0 z-10 bg-bg pt-2">{label(provider)}</MenuHeading>
              {list.map((m) => (
                <DropdownMenu.RadioItem
                  key={m.value}
                  value={m.value}
                  className="relative flex cursor-pointer select-none items-center rounded-sm py-[7px] pl-2.5 pr-8 outline-none data-[highlighted]:bg-surface-2 data-[state=checked]:font-semibold"
                >
                  {m.name ? (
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
