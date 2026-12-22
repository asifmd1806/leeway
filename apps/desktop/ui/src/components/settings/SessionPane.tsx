import { useFormContext } from "react-hook-form";
import { PERMS } from "@/lib/permissions";
import type { Form } from "./form";
import { Check, Choices, SegmentedField, Setting } from "./parts";
import { FormSelect } from "@/components/ui/select";
import { Folder } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Tip } from "@/components/ui/tip";
import { pickFolder } from "@/components/dialogs/ProjectDialog";
import { DEFAULT_WORKTREES } from "@/lib/worktrees";

const Mini = ({ children }: { children: React.ReactNode }) => (
  <svg className="mini" viewBox="0 0 160 92" aria-hidden="true">
    {children}
  </svg>
);

const FOCUSED = (
  <Mini>
    <rect className="m-user" x="92" y="6" width="62" height="12" rx="6" />
    <rect className="m-line" x="6" y="28" width="140" height="5" rx="2.5" />
    <rect className="m-line" x="6" y="38" width="128" height="5" rx="2.5" />
    <rect className="m-line" x="6" y="48" width="96" height="5" rx="2.5" />
  </Mini>
);
const NORMAL = (
  <Mini>
    <rect className="m-user" x="92" y="6" width="62" height="12" rx="6" />
    <rect className="m-row" x="6" y="26" width="76" height="10" rx="5" />
    <path className="m-chev" d="M12 29l3 2-3 2" />
    <rect className="m-line" x="6" y="46" width="140" height="5" rx="2.5" />
    <rect className="m-line" x="6" y="56" width="128" height="5" rx="2.5" />
    <rect className="m-line" x="6" y="66" width="96" height="5" rx="2.5" />
  </Mini>
);
const THINKING = (
  <Mini>
    <rect className="m-user" x="92" y="6" width="62" height="12" rx="6" />
    <rect className="m-row" x="6" y="26" width="76" height="10" rx="5" />
    <path className="m-chev" d="M12 29l3 2-3 2" />
    <rect className="m-think-bar" x="6" y="42" width="2" height="20" />
    <rect className="m-think" x="12" y="44" width="110" height="4" rx="2" />
    <rect className="m-think" x="12" y="53" width="86" height="4" rx="2" />
    <rect className="m-line" x="6" y="70" width="140" height="5" rx="2.5" />
    <rect className="m-line" x="6" y="80" width="104" height="5" rx="2.5" />
  </Mini>
);
const VERBOSE = (
  <Mini>
    <rect className="m-user" x="92" y="6" width="62" height="12" rx="6" />
    <rect className="m-think-bar" x="6" y="24" width="2" height="12" />
    <rect className="m-think" x="12" y="27" width="96" height="4" rx="2" />
    <rect className="m-card" x="6" y="41" width="148" height="28" rx="4" />
    <rect className="m-line" x="12" y="46" width="60" height="4" rx="2" />
    <rect className="m-out" x="7" y="54" width="146" height="14" />
    <rect className="m-dim" x="12" y="58" width="104" height="3" rx="1.5" />
    <rect className="m-dim" x="12" y="63" width="80" height="3" rx="1.5" />
    <rect className="m-status" x="6" y="76" width="120" height="3" rx="1.5" />
    <rect className="m-line" x="6" y="84" width="88" height="5" rx="2.5" />
  </Mini>
);

// Labels and controls only: where a choice needs a word of explanation, it is in the choice itself.
const PERM_LINES: Record<string, string> = {
  auto: "Asks only before destructive steps",
  bypass: "Every tool call runs without asking",
  ask: "Waits for you at every change",
};

export function SessionPane() {
  return (
    <div>
      <Setting label="Default transcript view">
        <Choices
          name="transcript"
          label="Default transcript view"
          cols={4}
          options={[
            { value: "focused", title: "Focused", help: "Your messages and final replies only", picture: FOCUSED },
            { value: "normal", title: "Normal", help: "Replies, with tool calls folded", picture: NORMAL },
            { value: "thinking", title: "Thinking", help: "Normal plus the model's reasoning", picture: THINKING },
            { value: "verbose", title: "Verbose", help: "Every tool call opened, with its output", picture: VERBOSE },
          ]}
        />
      </Setting>
      <Setting label="Transcript width">
        <SegmentedField
          name="width"
          label="Transcript width"
          options={[
            { value: "narrow", label: "Narrow" },
            { value: "medium", label: "Medium" },
            { value: "wide", label: "Wide" },
          ]}
        />
      </Setting>
      <Setting label="Permissions">
        <Choices
          name="perm"
          label="Permissions"
          cols={3}
          options={PERMS.map((p) => ({ value: p.value, title: p.title, help: PERM_LINES[p.value] }))}
        />
      </Setting>
      <Setting label="Enter while the agent works">
        <SegmentedField
          name="enter"
          label="Enter while the agent works"
          options={[
            { value: "queue", label: "Add to queue" },
            { value: "steer", label: "Send now" },
          ]}
        />
      </Setting>
      <Setting label="Session titles">
        <Check name="titles">Let the model name each session</Check>
      </Setting>
      <Setting label="Prompt suggestions">
        <Check name="suggestions">Suggest my next message, Tab to use it</Check>
      </Setting>
      <SpendLimits />
      <MaxContext />
      <Artifacts />
      <Setting label="Archive inactive sessions" htmlFor="s-archive">
        <FormSelect<Form>
          id="s-archive"
          name="archive"
          className="w-[280px] max-w-full self-start"
          options={[
            { value: "0", label: "Never" },
            { value: "7", label: "After 7 days without activity" },
            { value: "30", label: "After 30 days without activity" },
            { value: "90", label: "After 90 days without activity" },
          ]}
        />
      </Setting>
      <Worktrees />
      <Setting label="Start at login">
        <Check name="start_at_login">Carry on sessions and schedules after a restart</Check>
      </Setting>
      <Setting label="Logs and telemetry">
        <Check name="traces">Keep a trace of each session</Check>
        <div className="mt-1.5 flex items-center gap-3">
          <label htmlFor="s-log-keep" className="text-[13px] font-medium">
            Keep logs for
          </label>
          <FormSelect<Form>
            id="s-log-keep"
            name="log_keep"
            className="w-[200px] max-w-full"
            options={[
              { value: "3", label: "3 days" },
              { value: "7", label: "7 days" },
              { value: "14", label: "14 days" },
              { value: "30", label: "30 days" },
              { value: "90", label: "90 days" },
            ]}
          />
        </div>
      </Setting>
    </div>
  );
}

// Spend limit: the session's bar always shows its cost; on, it shows it against the limit, warns near it and the
// session stops at it. The amount is optional: on with none set changes nothing.
function SpendLimits() {
  const { register, watch } = useFormContext<Form>();
  const on = watch("spend_on");
  return (
    <Setting label="Spend limit">
      <Check name="spend_on">Stop each session at a limit</Check>
      {on && (
        <div className="mt-1.5 grid max-w-[560px] grid-cols-[auto_1fr] items-center gap-x-4 gap-y-2.5">
          <label htmlFor="s-spend-session" className="text-[13px] font-medium">
            Per session
          </label>
          <Dollars id="s-spend-session" placeholder="No limit" {...register("spend_session")} />
          <label htmlFor="s-spend-warn" className="text-[13px] font-medium">
            Warn me at
          </label>
          <FormSelect<Form>
            id="s-spend-warn"
            name="spend_warn"
            className="w-[200px]"
            options={[
              { value: "50", label: "50% of the limit" },
              { value: "75", label: "75% of the limit" },
              { value: "80", label: "80% of the limit" },
              { value: "90", label: "90% of the limit" },
            ]}
          />
        </div>
      )}
    </Setting>
  );
}

// The most context any session may grow to (leeway-core's compaction.rs): sessions compact before passing it.
const CONTEXT_SIZES = [32_000, 64_000, 128_000, 200_000, 400_000];

function MaxContext() {
  const { watch } = useFormContext<Form>();
  const saved = parseInt(watch("ctx_max") || "0", 10) || 0;
  const sizes =
    saved && !CONTEXT_SIZES.includes(saved) ? [...CONTEXT_SIZES, saved].sort((a, b) => a - b) : CONTEXT_SIZES;
  return (
    <Setting label="Max context" htmlFor="s-ctx-max">
      <FormSelect<Form>
        id="s-ctx-max"
        name="ctx_max"
        className="w-[200px] max-w-full self-start"
        options={[
          { value: "0", label: "The model's limit" },
          ...sizes.map((n) => ({ value: String(n), label: `${n / 1000}K tokens` })),
        ]}
      />
    </Setting>
  );
}

// Where each session's own git worktree is made (leeway-core's worktree.rs). Empty is the default folder.
function Worktrees() {
  const { register, getValues, setValue } = useFormContext<Form>();
  const pick = async () => {
    const dir = await pickFolder("", getValues("worktrees") || "", "Worktrees folder");
    if (dir) setValue("worktrees", dir, { shouldDirty: true });
  };
  return (
    <Setting label="Worktrees folder" htmlFor="s-worktrees">
      <div className="flex w-[420px] max-w-full items-center gap-1.5">
        <input
          id="s-worktrees"
          className="field min-w-0 flex-1 text-text"
          placeholder={DEFAULT_WORKTREES}
          spellCheck={false}
          {...register("worktrees")}
        />
        <Tip label="Choose a folder">
          <Button size="icon" aria-label="Choose the worktrees folder" onClick={() => void pick()}>
            <Folder />
          </Button>
        </Tip>
      </div>
    </Setting>
  );
}

// What new sessions keep of the files the agent makes (leeway-core's artifact.rs). Labels and controls only.
function Artifacts() {
  const { register } = useFormContext<Form>();
  return (
    <Setting label="Artifacts">
      <div className="flex flex-col gap-1.5">
        <Check name="art_auto">Pick up new files automatically</Check>
        <Check name="art_images">Show images to the agent</Check>
        <Check name="canvas_open">Open the side panel on a new canvas</Check>
      </div>
      <div className="mt-1.5 flex items-center gap-3">
        <label htmlFor="s-art-copy" className="text-[13px] font-medium">
          Copy files into the chat up to
        </label>
        <div className="flex w-[140px] items-center gap-2">
          <input
            id="s-art-copy"
            className="field min-w-0 flex-1 text-text"
            type="number"
            min="0"
            max="10000"
            step="10"
            inputMode="numeric"
            {...register("art_copy")}
          />
          <span className="text-text-3">MB</span>
        </div>
      </div>
    </Setting>
  );
}

function Dollars(props: React.ComponentProps<"input">) {
  return (
    <div className="flex w-[200px] items-center gap-2">
      <span className="text-text-3">$</span>
      <input
        className="field min-w-0 flex-1 text-text"
        type="number"
        min="0"
        step="0.5"
        inputMode="decimal"
        {...props}
      />
    </div>
  );
}
