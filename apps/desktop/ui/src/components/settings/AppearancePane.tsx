import { useEffect, useState } from "react";
import { Controller, useFormContext } from "react-hook-form";
import { Markdown } from "@/lib/markdown";
import {
  ACCENTS,
  appearanceStyle,
  CLASSIC_BACKGROUNDS,
  GLASS_BACKGROUNDS,
  DEFAULT_LOOK,
  glassFrostVariables,
  CHARSETS,
  CODE_THEMES,
  DARK_THEMES,
  FONTS,
  LIGHT_THEMES,
  OTHER,
  paletteOf,
  resolvedScheme,
  SCROLLBACK_LINES,
  SIZES,
} from "@/lib/appearance";
import { Segmented } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { terminalFont, TERMINAL_FONT_NAME } from "@/components/terminal/look";
import type { Form } from "./form";
import { Check, PaneHead, SegmentedField } from "./parts";
import { FormSelect } from "@/components/ui/select";

// Settings > Appearance: the controls on the left, and on the right a preview of a session drawn in the look being
// picked, light or dark. Labels and controls only.

function InterfaceFontPick() {
  const { register, watch } = useFormContext<Form>();
  return (
    <Row label="Interface font" htmlFor="a-ui-font">
      <FormSelect<Form>
        id="a-ui-font"
        name="ui_font"
        options={[
          ...FONTS.ui.map((f) => ({ value: f.id, label: f.label })),
          { value: OTHER, label: "Other installed font…" },
        ]}
      />
      {watch("ui_font") === OTHER && (
        <input
          className="field text-text"
          spellCheck={false}
          placeholder="Installed font name"
          aria-label="Interface font: installed font name"
          {...register("ui_custom")}
        />
      )}
      <p className="m-0 text-[12px] leading-normal text-text-3">
        Changes the window and channel messages. The chat, code and terminal fonts remain independently configurable.
      </p>
    </Row>
  );
}

type Kind = "chat" | "code" | "terminal";

function FontPick({ kind, label }: { kind: Kind; label: string }) {
  const { register, watch } = useFormContext<Form>();
  const font = watch(`${kind}_font`);
  const size = parseInt(watch(`${kind}_size`), 10);
  const sizes = SIZES[kind].includes(size) || !size ? SIZES[kind] : [...SIZES[kind], size].sort((a, b) => a - b);
  const names = FONTS[kind].map((f) => ({
    value: f.id,
    label: f.id === "system" && kind === "terminal" ? `Terminal default (${TERMINAL_FONT_NAME})` : f.label,
  }));
  return (
    <Row label={label} htmlFor={`a-${kind}-font`}>
      <div className="flex gap-2">
        <FormSelect<Form>
          id={`a-${kind}-font`}
          name={`${kind}_font`}
          className="min-w-0 flex-1"
          options={[...names, { value: OTHER, label: "Other installed font…" }]}
        />
        <FormSelect<Form>
          name={`${kind}_size`}
          label={`${label} size`}
          className="w-[84px] shrink-0"
          options={sizes.map((n) => ({ value: String(n), label: `${n} px` }))}
        />
      </div>
      {font === OTHER && (
        <input
          className="field text-text"
          spellCheck={false}
          placeholder="Installed font name"
          aria-label={`${label}: installed font name`}
          {...register(`${kind}_custom`)}
        />
      )}
    </Row>
  );
}

// A label over its control.
function Row({ label, htmlFor, children }: { label: string; htmlFor?: string; children: React.ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-1.5 py-2">
      {htmlFor ? (
        <label htmlFor={htmlFor} className="text-[12.5px] font-semibold">
          {label}
        </label>
      ) : (
        <span className="text-[12.5px] font-semibold">{label}</span>
      )}
      {children}
    </div>
  );
}

// One round swatch per accent, drawn in that accent for the theme in use.
function AccentPick() {
  const { control, watch } = useFormContext<Form>();
  const scheme = resolvedScheme(watch("theme"));
  const look = { light_theme: watch("light_theme"), dark_theme: watch("dark_theme") };
  return (
    <Controller
      control={control}
      name="accent"
      render={({ field }) => (
        <div role="radiogroup" aria-label="Accent" className="flex gap-2.5">
          {ACCENTS.map((a) => (
            <button
              key={a.id}
              type="button"
              role="radio"
              aria-checked={field.value === a.id}
              aria-label={a.label}
              title={a.label}
              onClick={() => field.onChange(a.id)}
              data-palette={paletteOf(scheme, look)}
              data-scheme={scheme}
              data-accent={a.id}
              className={cn(
                "size-6 rounded-full border border-border-strong bg-accent",
                field.value === a.id && "shadow-[0_0_0_2px_var(--bg),0_0_0_4px_var(--accent)]",
              )}
            />
          ))}
        </div>
      )}
    />
  );
}

function GlassTransparencyPick() {
  const { control } = useFormContext<Form>();
  return (
    <Controller
      control={control}
      name="glass_transparency"
      render={({ field }) => (
        <div className="flex flex-col gap-1.5">
          <div className="flex items-center justify-between gap-2">
            <label htmlFor="a-glass-transparency" className="text-[12.5px] font-semibold">
              Glass transparency
            </label>
            <button
              type="button"
              onClick={() => field.onChange(DEFAULT_LOOK.glass_transparency)}
              className="text-[12px] text-text-2 hover:text-text hover:underline"
            >
              Reset
            </button>
          </div>
          <input
            id="a-glass-transparency"
            type="range"
            min={0}
            max={100}
            step={5}
            value={field.value}
            onChange={(e) => field.onChange(e.currentTarget.valueAsNumber)}
            onBlur={field.onBlur}
            aria-valuetext={`${field.value}% wallpaper visibility`}
            className="w-full accent-accent"
          />
          <div className="flex justify-between text-[11.5px] text-text-3">
            <span>More solid</span>
            <span>{field.value}%</span>
            <span>More transparent</span>
          </div>
          <p className="m-0 text-[12px] text-text-3">
            Adjusts the app wallpaper behind glass panes. Reduce transparency and high contrast still take precedence.
          </p>
        </div>
      )}
    />
  );
}

function GlassWallpaperPick() {
  const { control } = useFormContext<Form>();
  return (
    <Controller
      control={control}
      name="glass_background"
      render={({ field }) => (
        <div role="radiogroup" aria-label="Glass wallpaper" className="grid grid-cols-3 gap-2">
          {GLASS_BACKGROUNDS.map((b) => (
            <label key={b.id} className="group min-w-0 cursor-pointer text-center">
              <input
                type="radio"
                name={field.name}
                value={b.id}
                checked={field.value === b.id}
                onChange={() => field.onChange(b.id)}
                onBlur={field.onBlur}
                className="peer sr-only"
              />
              <span
                aria-hidden
                data-appearance="glass"
                data-background={b.id}
                className="appearance-wallpaper-swatch block aspect-[2/1] rounded-md border border-border-strong peer-checked:ring-2 peer-checked:ring-accent peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-accent"
              />
              <span className="mt-1 block text-[11.5px] leading-tight text-text-2 peer-checked:font-semibold peer-checked:text-text">
                {b.label}
              </span>
            </label>
          ))}
        </div>
      )}
    />
  );
}

const Pair = ({ children }: { children: React.ReactNode }) => (
  <div className="grid grid-cols-2 gap-x-3">{children}</div>
);

const REPLY = `### Fixed the retry test

It waited a fixed **250 ms**. \`retry()\` now backs off:

- first wait stays short
- three tries at most

\`\`\`rust
fn wait(tries: u32) -> u64 {
    250 * tries as u64 // grows each try
}
\`\`\`
`;

function Preview() {
  const { watch } = useFormContext<Form>();
  const theme = watch("theme");
  const [scheme, setScheme] = useState<"light" | "dark">(() => resolvedScheme(theme));
  // Picking Light or Dark (or Sync with OS) shows that in the preview; its own switch shows the other.
  useEffect(() => setScheme(resolvedScheme(theme)), [theme]);
  const look = { light_theme: watch("light_theme"), dark_theme: watch("dark_theme") };
  const style = appearanceStyle({
    style: watch("style"),
    classic_background: watch("classic_background"),
    glass_background: watch("glass_background"),
    reduce_transparency: watch("reduce_transparency"),
    high_contrast: watch("high_contrast"),
  });
  const code = scheme === "dark" ? watch("code_dark") : watch("code_light");
  const accent = watch("accent");
  const termFont = watch("terminal_font");
  const termCustom = watch("terminal_custom");
  const termSize = parseInt(watch("terminal_size"), 10) || 13;
  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center justify-between gap-2">
        <span className="text-[12.5px] font-semibold">Preview</span>
        <Segmented<"light" | "dark">
          label="Preview in"
          value={scheme}
          onChange={setScheme}
          options={[
            { value: "light", label: "Light" },
            { value: "dark", label: "Dark" },
          ]}
        />
      </div>
      <div
        aria-label="Preview"
        data-palette={paletteOf(scheme, look)}
        data-scheme={scheme}
        data-accent={accent}
        data-code={code}
        {...style}
        style={glassFrostVariables(watch("glass_transparency")) as React.CSSProperties}
        className="appearance-preview-shell flex flex-col overflow-hidden rounded-md border border-border-strong bg-bg text-text shadow-pop"
      >
        <div className="flex items-center gap-2 border-b border-border bg-side px-3 py-2 font-ui text-[12.5px]">
          <span className="size-2 rounded-full bg-unseen" />
          <span className="min-w-0 flex-1 truncate font-semibold">Fix the flaky retry test</span>
          <span className="rounded-sm border border-border px-1.5 py-px text-[11px] text-text-3">Dev</span>
        </div>
        <div className="appearance-preview-pane flex flex-col gap-2.5 px-4 pb-1 pt-3.5 font-chat text-chat leading-[var(--leading)]">
          <div className="flex justify-end">
            <div className="max-w-[85%] rounded-[14px_14px_4px_14px] border border-border bg-surface px-3.5 py-2">
              Can you fix the failing retry test?
            </div>
          </div>
          <div className="flex items-center gap-2.5 font-ui text-[13px] leading-[1.45] text-text-2">
            <svg viewBox="0 0 16 16" className="size-3 text-text-3" aria-hidden="true">
              <path d="M6 4l4 4-4 4" fill="none" stroke="currentColor" strokeWidth="1.6" />
            </svg>
            <span className="font-[550]">Ran 3 commands, edited 1 file</span>
          </div>
          <Markdown text={REPLY} />
        </div>
        <div
          className="border-t border-border bg-bg px-3 py-2"
          style={{
            fontFamily: terminalFont(termFont === OTHER ? termCustom : termFont),
            fontSize: `${termSize}px`,
            lineHeight: 1.35,
          }}
        >
          <div>
            <span className="text-text-3">~/retry $</span> cargo test retry
          </div>
          <div>
            test result: <span className="text-unseen">ok</span>. 12 passed
          </div>
        </div>
        <div className="border-t border-border bg-side px-3 py-2.5">
          <div className="flex items-center rounded-md border border-border-strong bg-bg py-1.5 pl-3 pr-1.5 font-ui text-[13px] text-text-3">
            <span className="flex-1">Ask for a change…</span>
            <span className="grid size-6 place-items-center rounded-full bg-accent text-accent-text">
              <svg viewBox="0 0 16 16" className="size-3" aria-hidden="true">
                <path d="M8 13V3M3.5 7.5L8 3l4.5 4.5" fill="none" stroke="currentColor" strokeWidth="1.8" />
              </svg>
            </span>
          </div>
        </div>
      </div>
    </div>
  );
}

function TerminalRows() {
  const { watch } = useFormContext<Form>();
  const lines = parseInt(watch("terminal_scrollback"), 10);
  const presets =
    SCROLLBACK_LINES.includes(lines) || !lines ? SCROLLBACK_LINES : [...SCROLLBACK_LINES, lines].sort((a, b) => a - b);
  return (
    <Pair>
      <Row label="Scrollback" htmlFor="a-term-scrollback">
        <FormSelect<Form>
          id="a-term-scrollback"
          name="terminal_scrollback"
          options={presets.map((n) => ({ value: String(n), label: `${n.toLocaleString("en-US")} lines` }))}
        />
      </Row>
      <Row label="Character set" htmlFor="a-term-charset">
        <FormSelect<Form>
          id="a-term-charset"
          name="terminal_charset"
          options={CHARSETS.map((c) => ({ value: c.id, label: c.label }))}
        />
      </Row>
    </Pair>
  );
}

export function AppearancePane() {
  const { watch } = useFormContext<Form>();
  const style = watch("style");
  const codeThemes = CODE_THEMES.map((t) => ({ value: t.id, label: t.label }));
  return (
    <div className="grid grid-cols-[minmax(0,1fr)_minmax(0,1.1fr)] items-start gap-7 max-[960px]:grid-cols-1">
      <div className="flex min-w-0 flex-col">
        <PaneHead>Appearance</PaneHead>
        <Row label="Style">
          <SegmentedField
            name="style"
            label="Appearance style"
            options={[
              { value: "classic", label: "Classic" },
              { value: "glass", label: "Glassmorphism" },
            ]}
          />
        </Row>
        {style === "glass" ? (
          <>
            <Row label="Glass wallpaper">
              <GlassWallpaperPick />
            </Row>
            <div className="py-2">
              <GlassTransparencyPick />
            </div>
          </>
        ) : (
          <Row label="Solid background" htmlFor="a-classic-background">
            <FormSelect<Form>
              id="a-classic-background"
              name="classic_background"
              options={CLASSIC_BACKGROUNDS.map((b) => ({ value: b.id, label: b.label }))}
            />
          </Row>
        )}
        <PaneHead>Theme</PaneHead>
        <Row label="Mode">
          <SegmentedField
            name="theme"
            label="Mode"
            options={[
              { value: "light", label: "Light" },
              { value: "dark", label: "Dark" },
              { value: "system", label: "Sync with OS" },
            ]}
          />
        </Row>
        <Row label="Accent">
          <AccentPick />
        </Row>
        <Pair>
          <Row label="Light theme" htmlFor="a-light-theme">
            <FormSelect<Form>
              id="a-light-theme"
              name="light_theme"
              options={LIGHT_THEMES.map((t) => ({ value: t.id, label: t.label }))}
            />
          </Row>
          <Row label="Dark theme" htmlFor="a-dark-theme">
            <FormSelect<Form>
              id="a-dark-theme"
              name="dark_theme"
              options={DARK_THEMES.map((t) => ({ value: t.id, label: t.label }))}
            />
          </Row>
        </Pair>
        <PaneHead>Text</PaneHead>
        <InterfaceFontPick />
        <FontPick kind="chat" label="Chat font" />
        <Row label="Line spacing">
          <SegmentedField
            name="line_spacing"
            label="Line spacing"
            options={[
              { value: "compact", label: "Compact" },
              { value: "normal", label: "Normal" },
              { value: "relaxed", label: "Relaxed" },
            ]}
          />
        </Row>
        <PaneHead>Code</PaneHead>
        <FontPick kind="code" label="Code font" />
        <Pair>
          <Row label="Colors when light" htmlFor="a-code-light">
            <FormSelect<Form> id="a-code-light" name="code_light" options={codeThemes} />
          </Row>
          <Row label="Colors when dark" htmlFor="a-code-dark">
            <FormSelect<Form> id="a-code-dark" name="code_dark" options={codeThemes} />
          </Row>
        </Pair>
        <PaneHead>Terminal</PaneHead>
        <FontPick kind="terminal" label="Terminal font" />
        <TerminalRows />
        <PaneHead>Accessibility</PaneHead>
        <div className="py-2">
          <Check name="high_contrast">Increase contrast</Check>
        </div>
        <div className="py-2">
          <Check name="reduce_transparency">Reduce transparency (including glass effects)</Check>
          <p className="mt-1 text-[12px] text-text-2">
            Glass also follows the system transparency setting and switches to solid surfaces with increased contrast.
          </p>
        </div>
        <Row label="Reduce motion">
          <SegmentedField
            name="reduce_motion"
            label="Reduce motion"
            options={[
              { value: "system", label: "Sync with OS" },
              { value: "on", label: "On" },
              { value: "off", label: "Off" },
            ]}
          />
        </Row>
      </div>
      <div className="sticky top-0 min-w-0 max-[960px]:static">
        <Preview />
      </div>
    </div>
  );
}
