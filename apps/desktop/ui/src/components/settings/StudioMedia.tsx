import { useEffect, useState, type ReactNode } from "react";
import { Select } from "@/components/ui/select";
import { PaneHead } from "./parts";

// Settings > Studio's kinds of media, each with the provider and model it is made with, as the backend's
// `studio.media` block gives them (see `leeway_workbench_studio::media::view`). Providers and their keys are in
// Settings > Providers.

interface Named {
  id: string;
  name: string;
}

export interface MediaKind {
  id: string;
  label: string;
  provider: string;
  model: string;
  models: string[];
  providers: Named[];
  voice?: string;
  voices?: Named[];
  voices_error?: string | null;
}

export interface MediaBlock {
  kinds: MediaKind[];
}

export type Run = (action: string, args: Record<string, unknown>, done?: string) => Promise<boolean>;

const GENERATED = ["text_to_image", "image_to_image", "text_to_video", "image_to_video", "text_to_sound"];
const NONE = "";

export function Row({ label, htmlFor, children }: { label: string; htmlFor?: string; children: ReactNode }) {
  return (
    <div className="flex min-h-[48px] items-center gap-3 border-b border-border py-2">
      {htmlFor ? (
        <label htmlFor={htmlFor} className="w-[140px] shrink-0 font-semibold">
          {label}
        </label>
      ) : (
        <span className="w-[140px] shrink-0 font-semibold">{label}</span>
      )}
      <div className="flex min-w-0 flex-1 items-center justify-end gap-2">{children}</div>
    </div>
  );
}

// A text box that saves when it loses focus or on Enter, if it changed.
// With `grow` it takes the rest of its row, so a long name such as a fal model shows in full; hovering shows it too.
function Field({ id, value, list, label, busy, wide, grow, onSave }: { id: string; value: string; list?: string; label?: string; busy: boolean; wide?: boolean; grow?: boolean; onSave: (v: string) => void }) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const save = () => text.trim() !== value && onSave(text.trim());
  return (
    <input
      id={id}
      list={list}
      aria-label={label}
      spellCheck={false}
      autoComplete="off"
      disabled={busy}
      title={grow ? text : undefined}
      className={`field ${grow ? "w-[200px] min-w-0 flex-1" : wide ? "w-[300px]" : "w-[200px]"} max-w-full py-[5px] text-[12.5px] text-text`}
      value={text}
      onChange={(e) => setText(e.target.value)}
      onBlur={save}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          save();
        }
      }}
    />
  );
}

// A kind's provider and, once there is one, its model: picked from the list or typed.
export function KindRow({ k, label, busy, run }: { k: MediaKind; label?: string; busy: boolean; run: Run }) {
  const pick = (provider: string, model = "", voice = "") => void run("media_pick", { kind: k.id, provider, model, voice });
  const list = `studio-models-${k.id}`;
  return (
    <Row label={label ?? k.label} htmlFor={`studio-media-${k.id}`}>
      {k.provider && (
        <>
          <Field id={`studio-model-${k.id}`} label={`${k.label} model`} value={k.model} list={list} busy={busy} grow onSave={(m) => pick(k.provider, m, k.voice ?? "")} />
          <datalist id={list}>
            {k.models.map((m) => (
              <option key={m} value={m} />
            ))}
          </datalist>
        </>
      )}
      <Select<string>
        id={`studio-media-${k.id}`}
        size="sm"
        className="w-[160px] max-w-full shrink-0"
        value={k.provider}
        disabled={busy}
        placeholder="None"
        onChange={(v) => v !== k.provider && pick(v)}
        options={[{ value: NONE, label: "None" }, ...k.providers.map((p) => ({ value: p.id, label: p.name }))]}
      />
    </Row>
  );
}

// The voice a text-to-speech provider speaks in, when it lists its voices.
export function VoiceRow({ k, busy, run }: { k: MediaKind; busy: boolean; run: Run }) {
  if (!k.provider) return null;
  if (k.voices_error && (k.voices?.length ?? 0) === 0) return null;
  if (!k.voices?.length) return null;
  return (
    <Row label="Voice" htmlFor="studio-media-voice">
      <Select<string>
        id="studio-media-voice"
        size="sm"
        className="w-[240px] max-w-full"
        value={k.voice ?? ""}
        disabled={busy}
        onChange={(v) => v !== k.voice && void run("media_pick", { kind: k.id, provider: k.provider, model: k.model, voice: v })}
        options={k.voices.map((v) => ({ value: v.id, label: v.name }))}
      />
    </Row>
  );
}

// Generation's rows: the kinds some provider in Settings > Providers makes.
export function StudioMedia({ data, busy, run }: { data: MediaBlock; busy: boolean; run: Run }) {
  const made = data.kinds.filter((k) => GENERATED.includes(k.id) && k.providers.length > 0);
  if (!made.length) return null;
  return (
    <section className="flex flex-col">
      <PaneHead>Generation</PaneHead>
      {made.map((k) => (
        <KindRow key={k.id} k={k} busy={busy} run={run} />
      ))}
    </section>
  );
}
