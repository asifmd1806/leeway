import { useFormContext } from "react-hook-form";
import { CHARSETS, CODE_THEMES, FONTS, OTHER, SCROLLBACK_LINES, SIZES } from "@/lib/appearance";
import type { Form } from "./form";
import { Check, Help, PaneHead, SegmentedField, Setting } from "./parts";
import { FormSelect } from "@/components/ui/select";

function FontPick({ kind }: { kind: "chat" | "code" }) {
  const { register, watch } = useFormContext<Form>();
  const font = watch(`${kind}_font`);
  const size = parseInt(watch(`${kind}_size`), 10);
  const sizes = SIZES[kind].includes(size) ? SIZES[kind] : [...SIZES[kind], size];
  const what = kind === "chat" ? "Chat" : "Code";
  return (
    <>
      <div className="flex gap-2">
        <FormSelect<Form>
          id={`a-${kind}-font`}
          name={`${kind}_font`}
          className="flex-1"
          options={[...FONTS[kind].map((f) => ({ value: f.id, label: f.label })), { value: OTHER, label: "Other installed font…" }]}
        />
        <FormSelect<Form>
          name={`${kind}_size`}
          label={`${what} text size`}
          className="w-[92px]"
          options={sizes.map((n) => ({ value: String(n), label: `${n} px` }))}
        />
      </div>
      {font === OTHER && (
        <input className="field text-text" spellCheck={false} placeholder="Name of a font installed on this computer" {...register(`${kind}_custom`)} />
      )}
    </>
  );
}

function CodeSample({ scheme, code }: { scheme: "light" | "dark"; code: string }) {
  return (
    <div className="code code-sample" data-scheme={scheme} data-code={code}>
      <pre>
        <code>
          <span className="tok-k">fn</span> retry(tries: <span className="tok-k">u32</span>) {"{\n    "}
          <span className="tok-c">// Try three times at most.</span>
          {"\n    "}
          <span className="tok-k">let</span> wait = <span className="tok-n">250</span> * tries;{"\n    "}agent.run(<span className="tok-s">"fix the test"</span>
          {")?;\n}\n"}
          <span className="tok-del">-    let limit = 2;</span>
          {"\n"}
          <span className="tok-add">+    let limit = 3;</span>
        </code>
      </pre>
    </div>
  );
}

function TerminalSettings() {
  const { watch } = useFormContext<Form>();
  const lines = parseInt(watch("terminal_scrollback"), 10);
  const presets = SCROLLBACK_LINES.includes(lines) || !lines ? SCROLLBACK_LINES : [...SCROLLBACK_LINES, lines].sort((a, b) => a - b);
  return (
    <>
      <div className="grid grid-cols-2 gap-3.5 border-b border-border py-3.5 max-sm:grid-cols-1">
        <div className="flex flex-col gap-1.5">
          <label htmlFor="a-term-scrollback" className="font-semibold">
            Scrollback
          </label>
          <FormSelect<Form>
            id="a-term-scrollback"
            name="terminal_scrollback"
            options={presets.map((n) => ({ value: String(n), label: `${n.toLocaleString("en-US")} lines` }))}
          />
        </div>
        <div className="flex flex-col gap-1.5">
          <label htmlFor="a-term-charset" className="font-semibold">
            Character set
          </label>
          <FormSelect<Form> id="a-term-charset" name="terminal_charset" options={CHARSETS.map((c) => ({ value: c.id, label: c.label }))} />
        </div>
      </div>
    </>
  );
}

export function AppearancePane() {
  const { watch } = useFormContext<Form>();
  const light = watch("code_light");
  const dark = watch("code_dark");
  return (
    <div>
      <Setting label="Theme">
        <SegmentedField
          name="theme"
          label="Theme"
          options={[
            { value: "system", label: "System" },
            { value: "light", label: "Light" },
            { value: "dark", label: "Dark" },
          ]}
        />
      </Setting>
      <PaneHead>Text</PaneHead>
      <Setting label="Chat font" htmlFor="a-chat-font">
        <FontPick kind="chat" />
      </Setting>
      <Setting label="Line spacing">
        <SegmentedField
          name="line_spacing"
          label="Line spacing"
          options={[
            { value: "compact", label: "Compact" },
            { value: "normal", label: "Normal" },
            { value: "relaxed", label: "Relaxed" },
          ]}
        />
      </Setting>
      <div aria-label="Text preview" className="my-2 rounded-md border border-border bg-surface px-4 py-3">
        <div className="md font-chat text-chat">
          <p>
            <strong>Preview.</strong> The agent reads <code>src/main.rs</code>, runs the tests and explains what it changed, in sentences you can read without
            squinting.
          </p>
        </div>
      </div>
      <PaneHead>Code</PaneHead>
      <Setting label="Code font" htmlFor="a-code-font">
        <FontPick kind="code" />
      </Setting>
      <div className="grid grid-cols-2 gap-3.5 max-sm:grid-cols-1">
        <Setting label="In the light theme" htmlFor="a-code-light">
          <FormSelect<Form> id="a-code-light" name="code_light" options={CODE_THEMES.map((t) => ({ value: t.id, label: t.label }))} />
          <CodeSample scheme="light" code={light} />
        </Setting>
        <Setting label="In the dark theme" htmlFor="a-code-dark">
          <FormSelect<Form> id="a-code-dark" name="code_dark" options={CODE_THEMES.map((t) => ({ value: t.id, label: t.label }))} />
          <CodeSample scheme="dark" code={dark} />
        </Setting>
      </div>
      <PaneHead>Terminal</PaneHead>
      <TerminalSettings />
      <PaneHead>Accessibility</PaneHead>
      <Setting>
        <Check name="high_contrast">Increase contrast</Check>
        <Help>Darker text and stronger borders.</Help>
      </Setting>
      <Setting label="Reduce motion">
        <SegmentedField
          name="reduce_motion"
          label="Reduce motion"
          options={[
            { value: "system", label: "System" },
            { value: "on", label: "On" },
            { value: "off", label: "Off" },
          ]}
        />
        <Help>On turns off the window's animations and the terminal's blinking cursor. System does that while your computer's own reduce-motion setting is on.</Help>
      </Setting>
    </div>
  );
}
