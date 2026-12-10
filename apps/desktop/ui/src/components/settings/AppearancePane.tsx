import { useFormContext } from "react-hook-form";
import { CHARSETS, CODE_THEMES, FONTS, OTHER, SCROLLBACK_LINES, SIZES } from "@/lib/appearance";
import { IS_WINDOWS } from "@/lib/transport";
import { SYSTEM_TERMINAL } from "@/components/terminal/look";
import { TerminalPreview } from "@/components/terminal/TerminalPreview";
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
      <Setting>
        <Help>
          Terminals look like {SYSTEM_TERMINAL}: its font and colors, on this window&apos;s light or dark background. Text size follows the code size, and
          colors that would be hard to read are darkened or lightened.
        </Help>
        <TerminalPreview />
      </Setting>
      <div className="grid grid-cols-2 gap-3.5 max-sm:grid-cols-1">
        <Setting label="Scrollback" htmlFor="a-term-scrollback">
          <FormSelect<Form>
            id="a-term-scrollback"
            name="terminal_scrollback"
            options={presets.map((n) => ({ value: String(n), label: `${n.toLocaleString("en-US")} lines` }))}
          />
          <Help>How many lines each terminal keeps to scroll back through. More lines use more memory.</Help>
        </Setting>
        <Setting label="Character set" htmlFor="a-term-charset">
          <FormSelect<Form> id="a-term-charset" name="terminal_charset" options={CHARSETS.map((c) => ({ value: c.id, label: c.label }))} />
          <Help>
            How the terminal reads what programs print and sends what you type. Keep UTF-8 unless a program or server uses an older set.
            {IS_WINDOWS && " Shells on this computer always use UTF-8, so another set only changes SSH hosts."}
          </Help>
        </Setting>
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
        <Help>Darker secondary text and stronger borders, in both themes.</Help>
      </Setting>
      <Setting>
        <Check name="reduce_motion">Reduce motion</Check>
        <Help>No animations: no pulsing dots, blinking cursor or sliding panels. The window also does this when the computer asks for less motion.</Help>
      </Setting>
      <Help className="mt-3">Changes show straight away. Save keeps them; Cancel puts the old look back.</Help>
    </div>
  );
}
