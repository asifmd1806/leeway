import { useFormContext } from "react-hook-form";
import { PERMS } from "@/lib/permissions";
import type { Form } from "./form";
import { Check, Choices, Help, SegmentedField, Setting } from "./parts";
import { FormSelect } from "@/components/ui/select";

const Mini = ({ children }: { children: React.ReactNode }) => (
  <svg className="mini" viewBox="0 0 160 92" aria-hidden="true">
    {children}
  </svg>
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

export function SessionPane() {
  return (
    <div>
      <Setting label="Default transcript view">
        <Help>
          How much of a session the chat shows. Every session opens in this view unless you picked another one for it in the session’s menu (the ⋯ button by its
          title). Ctrl+O switches the open session to the next view and keeps it for that session.
        </Help>
        <Choices
          name="transcript"
          label="Default transcript view"
          options={[
            {
              value: "normal",
              title: "Normal",
              help: "Your messages and the replies. Each run of tool calls is folded into one row, like “Ran 3 commands”, that you can open.",
              picture: NORMAL,
            },
            { value: "thinking", title: "Thinking", help: "Normal, plus the model’s reasoning before it answers, where the provider shares it.", picture: THINKING },
            {
              value: "verbose",
              title: "Verbose",
              help: "Everything: each tool call opened with its input and output, the reasoning, retries, notes and a status line after each turn.",
              picture: VERBOSE,
            },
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
        <Help>How wide messages run. Narrow is easiest to read; wide fits long code lines and tables.</Help>
      </Setting>
      <Setting label="Session titles">
        <Check name="titles">Let the model name each session</Check>
        <Help>
          After the first reply, one small model call writes a short title for the session. Until then, and when this is off, the title is the first line of your
          first message. A title you type with Rename is never replaced.
        </Help>
      </Setting>
      <Setting label="Prompt suggestions">
        <Check name="suggestions">Suggest my next message</Check>
        <Help>
          After each turn the fast subagent model (Settings › Subagent models) guesses what you might send next and shows it in the message box. Press Tab to
          use it, or just type. Each suggestion is one small extra model call, so it adds a little to the session’s cost. With no fast model set, the session’s
          own model makes it.
        </Help>
      </Setting>
      <Setting label="Permissions">
        <Choices name="perm" label="Permissions" cols={3} options={PERMS.map((p) => ({ value: p.value, title: p.title, help: p.help }))} />
        <Help>
          Commands run with your permissions in the working folder, inside the sandbox when it's on (Settings › Sandbox). Auto-approve’s check is one small extra model
          call per tool call. New sessions start with this, and open sessions follow it too unless you picked their own mode in the message box.
        </Help>
      </Setting>
      <SpendLimits />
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
        <Help>
          Archived sessions leave the sidebar. Show them with Show archived chats in the sidebar's ⋯ menu, or on a project's page, and bring one back from its ⋯ menu. The open session is never archived.
        </Help>
      </Setting>
    </div>
  );
}


// Spend limit: off, nothing shows; on, the session's bar shows its cost, warns near the limit and the session stops
// at it. The amount is optional: on with none set only shows the cost.
function SpendLimits() {
  const { register, watch } = useFormContext<Form>();
  const on = watch("spend_on");
  return (
    <Setting label="Spend limit">
      <Check name="spend_on">Limit what each session spends</Check>
      <Help>
        While this is on, each session’s bar shows what it has cost, and a session stops before its next model call once it reaches the limit. Leave the
        amount empty to only see the cost.
      </Help>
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
      {on && (
        <Help className="mt-1">
          A session’s cost counts its subagents, prompt suggestions, titles and Auto-approve checks, and scheduled runs keep to the same limit. Where the
          provider reports what a call cost (OpenRouter, xAI), that is used; otherwise the tokens are priced at the model’s rates, with prompt-cache reads and
          writes at their own. Calls to a model with no known price can’t be counted.
        </Help>
      )}
    </Setting>
  );
}

// What new sessions keep of the files the agent makes (leeway-core's artifact.rs). Labels and controls only.
function Artifacts() {
  const { register } = useFormContext<Form>();
  return (
    <Setting label="Artifacts">
      <div className="flex flex-col gap-1.5">
        <Check name="art_auto">Pick up media files automatically</Check>
        <Check name="art_images">Show images to the agent</Check>
      </div>
      <div className="mt-1.5 flex items-center gap-3">
        <label htmlFor="s-art-copy" className="text-[13px] font-medium">
          Copy files into the chat up to
        </label>
        <div className="flex w-[140px] items-center gap-2">
          <input id="s-art-copy" className="field min-w-0 flex-1 text-text" type="number" min="0" max="10000" step="10" inputMode="numeric" {...register("art_copy")} />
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
      <input className="field min-w-0 flex-1 text-text" type="number" min="0" step="0.5" inputMode="decimal" {...props} />
    </div>
  );
}
