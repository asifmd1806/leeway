import { ArrowUp, ChevronDown, FoldVertical, Square, Undo2 } from "lucide-react";
import { DropdownMenu } from "radix-ui";
import { useEffect, useLayoutEffect, useRef } from "react";
import { Button } from "@/components/ui/button";
import { MenuContent, MenuHeading, MenuSep } from "@/components/ui/menu";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import type { ModelChoice } from "@/lib/types";
import { interrupt, pickModel, runCommand, send, setDraft, takeSuggestion, useApp } from "@/store/app";

// The message box: Enter sends, Shift+Enter starts a new line, Tab takes a suggested message. Undo and Compact on the
// left; the model for the next message, then Send (or Stop while a turn runs), on the right.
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

  const off = !worker;
  return (
    <footer className="flex flex-col items-center gap-1.5 px-6 pb-3.5 pt-1.5">
      <form
        className="flex w-full max-w-[calc(var(--measure)*var(--size-chat))] flex-col gap-1.5 rounded-[14px] border border-border-strong bg-bg py-2 pl-3.5 pr-2.5 pt-2.5 shadow-pop transition-colors focus-within:border-text-3"
        onSubmit={(e) => {
          e.preventDefault();
          void send();
        }}
      >
        <textarea
          ref={ref}
          rows={1}
          aria-label="Message"
          disabled={off}
          value={draft}
          placeholder={suggestion ? `${suggestion}   (Tab to use)` : "Message the agent"}
          className={cn(
            "max-h-[40vh] min-h-7 resize-none overflow-y-auto border-0 bg-transparent px-0.5 py-1 font-chat text-chat leading-[1.55] outline-none disabled:cursor-not-allowed",
            suggestion && "suggesting",
          )}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              void send();
            } else if (e.key === "Tab" && !e.shiftKey && takeSuggestion()) {
              e.preventDefault();
            }
          }}
        />
        <div className="flex items-center gap-0.5">
          <Tip label="Take back the last message and the file changes after it (/undo)">
            <Button variant="ghost" size="sm" className="gap-1.5 px-[9px] py-[5px] [&_svg]:size-3.5" disabled={busy || off} onClick={() => void runCommand("undo")}>
              <Undo2 />
              Undo
            </Button>
          </Tip>
          <Tip label="Summarize the older part of the conversation now (/compact)">
            <Button variant="ghost" size="sm" className="gap-1.5 px-[9px] py-[5px] [&_svg]:size-3.5" disabled={busy || off} onClick={() => void runCommand("compact")}>
              <FoldVertical />
              Compact
            </Button>
          </Tip>
          <span className="flex-1" />
          <span className="mr-2 text-[11.5px] text-text-3 max-[860px]:hidden">Enter to send, Shift+Enter for a new line</span>
          {worker ? <ModelPicker /> : null}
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
        </div>
      </form>
    </footer>
  );
}

// The model this session's next message goes to, grouped by provider.
function ModelPicker() {
  const models = useApp((s) => s.models);
  const model = useApp((s) => s.model);
  const busy = useApp((s) => s.busy);
  const switching = useApp((s) => s.switching);
  if (!model) return null;
  const value = `${model.provider}/${model.model}`;
  const groups = new Map<string, ModelChoice[]>();
  for (const m of models) groups.set(m.provider, [...(groups.get(m.provider) || []), m]);
  return (
    <DropdownMenu.Root>
      <Tip label={`The model for this session's next message: ${model.model} · ${model.provider}`}>
        <DropdownMenu.Trigger asChild disabled={busy || switching}>
          <button
            type="button"
            aria-label="Model"
            className="mr-1.5 inline-flex min-w-0 max-w-[240px] items-center gap-1 rounded-sm px-[9px] py-[5px] text-[12.5px] text-text-2 hover:enabled:bg-surface-2 hover:enabled:text-text disabled:opacity-60 max-[860px]:max-w-[160px]"
          >
            <span className="truncate">{model.model}</span>
            <ChevronDown className="size-3 shrink-0 text-text-3" />
          </button>
        </DropdownMenu.Trigger>
      </Tip>
      <MenuContent className="max-w-[360px]">
        <DropdownMenu.RadioGroup value={value} onValueChange={(v) => void pickModel(v)}>
          {[...groups].map(([provider, list], i) => (
            <div key={provider}>
              {i > 0 && <MenuSep />}
              <MenuHeading>{provider}</MenuHeading>
              {list.map((m) => (
                <DropdownMenu.RadioItem
                  key={m.value}
                  value={m.value}
                  className="relative flex cursor-pointer select-none items-center rounded-sm py-[7px] pl-2.5 pr-8 outline-none data-[highlighted]:bg-surface-2 data-[state=checked]:font-semibold"
                >
                  <span className="truncate">{m.model}</span>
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
