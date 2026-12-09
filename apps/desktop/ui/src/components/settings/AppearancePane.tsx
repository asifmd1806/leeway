import { useFormContext } from "react-hook-form";
import { CODE_THEMES, FONTS, OTHER, SIZES } from "@/lib/appearance";
import type { Form } from "./form";
import { Check, Help, PaneHead, SegmentedField, Setting } from "./parts";

function FontPick({ kind }: { kind: "chat" | "code" }) {
  const { register, watch } = useFormContext<Form>();
  const font = watch(`${kind}_font`);
  const size = parseInt(watch(`${kind}_size`), 10);
  const sizes = SIZES[kind].includes(size) ? SIZES[kind] : [...SIZES[kind], size];
  const what = kind === "chat" ? "Chat" : "Code";
  return (
    <>
      <div className="flex gap-2">
        <select id={`a-${kind}-font`} className="field min-w-0 flex-1 text-text" {...register(`${kind}_font`)}>
          {FONTS[kind].map((f) => (
            <option key={f.id} value={f.id}>
              {f.label}
            </option>
          ))}
          <option value={OTHER}>Other installed font…</option>
        </select>
        <select aria-label={`${what} text size`} className="field w-[92px] text-text" {...register(`${kind}_size`)}>
          {sizes.map((n) => (
            <option key={n} value={String(n)}>
              {n} px
            </option>
          ))}
        </select>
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

export function AppearancePane() {
  const { register, watch } = useFormContext<Form>();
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
          <select id="a-code-light" className="field text-text" {...register("code_light")}>
            {CODE_THEMES.map((t) => (
              <option key={t.id} value={t.id}>
                {t.label}
              </option>
            ))}
          </select>
          <CodeSample scheme="light" code={light} />
        </Setting>
        <Setting label="In the dark theme" htmlFor="a-code-dark">
          <select id="a-code-dark" className="field text-text" {...register("code_dark")}>
            {CODE_THEMES.map((t) => (
              <option key={t.id} value={t.id}>
                {t.label}
              </option>
            ))}
          </select>
          <CodeSample scheme="dark" code={dark} />
        </Setting>
      </div>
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
