import { PERMS } from "@/lib/permissions";
import type { Form } from "./form";
import { Check, Choices, Help, SegmentedField, Setting } from "./parts";
import { FormSelect } from "@/components/ui/select";
import { useFormContext } from "react-hook-form";
import { useApp } from "@/store/app";
import { choices } from "./TiersPane";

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
          After each turn a model guesses what you might send next and shows it in the message box. Press Tab to use it, or just type. Each suggestion is one
          small extra model call, so it adds a little to the session’s cost.
        </Help>
      </Setting>
      <SuggestionModel />
      <Setting label="Permissions">
        <Choices name="perm" label="Permissions" cols={3} options={PERMS.map((p) => ({ value: p.value, title: p.title, help: p.help }))} />
        <Help>
          Commands run with your permissions in the working folder. There is no sandbox. Auto-approve’s check is one small extra model call per tool call. New sessions
          start with this, and open sessions follow it too unless you picked their own mode in the message box.
        </Help>
      </Setting>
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

// Which model makes the suggestions. A guess at the next message is a small job, so it starts on the fast subagent
// model; the session's own model answers when that tier has none or its model fails.
function SuggestionModel() {
  const info = useApp((s) => s.info);
  const { watch } = useFormContext<Form>();
  const on = watch("suggestions");
  const value = watch("suggestion_model").trim();
  const fast = watch("tier_fast").trim();
  const provider = watch("provider").trim();
  const model = watch("model").trim() || info?.effective.model || "";
  const list = info ? choices(info) : [];
  // "Small · Demo gateway" for a model in the picker; the bare name otherwise. A tier model may leave out its provider.
  const named = (m: string) => {
    const full = list.find((c) => c.value === m) ?? list.find((c) => c.value === `${provider}/${m}`);
    return full ? `${full.label} · ${full.hint}` : m;
  };
  // A model picked before (from a provider no longer added) stays choosable rather than vanishing.
  if (value && value !== "session" && !list.some((c) => c.value === value)) list.unshift({ value, label: value.split("/").slice(1).join("/") || value, hint: "Not in the picker" });
  const options = [
    { value: "", label: "The fast subagent model", hint: fast ? named(fast) : "Not set, so the session’s model" },
    { value: "session", label: "The session’s model", hint: model ? named(model) : undefined },
    ...list,
  ];
  return (
    <Setting label="Suggestion model" htmlFor="s-suggest-model">
      <FormSelect<Form> id="s-suggest-model" name="suggestion_model" className="w-[280px] max-w-full self-start" options={options} disabled={!on} />
      <Help>
        The model that guesses your next message. The fast subagent model (Settings › Subagent models) is usually much cheaper than the session’s. If the
        model you pick can’t be reached, the session’s own model makes the suggestion.
      </Help>
    </Setting>
  );
}
