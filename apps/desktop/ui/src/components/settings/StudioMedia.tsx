import { useEffect, useState, type ReactNode } from "react";
import { Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/select";
import { PaneHead } from "./parts";

// Settings > Studio's media providers and the provider and model each kind of media is made with, as the backend's
// `studio.media` block gives them (see `leeway_workbench_studio::media::view`).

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

export interface MediaProvider {
  id: string;
  name: string;
  api: string;
  base: string;
  custom: boolean;
  key: "providers" | "saved" | "none";
}

export interface MediaBlock {
  kinds: MediaKind[];
  providers: MediaProvider[];
  add: Named[];
  apis: { id: string; label: string }[];
}

export type Run = (action: string, args: Record<string, unknown>, done?: string) => Promise<boolean>;

const GENERATED = ["text_to_image", "image_to_image", "text_to_video", "image_to_video", "text_to_sound"];
const NONE = "";
const CUSTOM = "custom";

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

function KeyField({ p, busy, run }: { p: MediaProvider; busy: boolean; run: Run }) {
  const [key, setKey] = useState("");
  const id = `studio-key-${p.id}`;
  if (p.key === "providers") return <span className="text-[12.5px] text-text-2">In Providers</span>;
  if (p.key === "saved")
    return (
      <>
        <span className="font-code text-[12.5px] text-text-3">••••••••••••</span>
        <Button size="sm" disabled={busy} onClick={() => void run("media_key", { id: p.id, key: "" }, `Removed the API key for ${p.name}.`)}>
          Remove key
        </Button>
      </>
    );
  const save = () => {
    if (key.trim()) void run("media_key", { id: p.id, key }, `Saved the API key for ${p.name}.`).then((ok) => ok && setKey(""));
  };
  return (
    <>
      <input
        id={id}
        type="password"
        aria-label={`${p.name} API key`}
        placeholder="API key"
        autoComplete="off"
        spellCheck={false}
        className="field w-[200px] max-w-full py-[5px] text-[12.5px] text-text"
        value={key}
        onChange={(e) => setKey(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            save();
          }
        }}
      />
      <Button size="sm" variant="primary" disabled={busy || !key.trim()} onClick={save}>
        Save
      </Button>
    </>
  );
}

function ProviderRows({ p, busy, run }: { p: MediaProvider; busy: boolean; run: Run }) {
  return (
    <>
      <Row label={p.name}>
        <KeyField p={p} busy={busy} run={run} />
        <Button variant="ghost" size="icon" aria-label={`Remove ${p.name}`} title="Remove" disabled={busy} onClick={() => void run("media_remove", { id: p.id }, `Removed ${p.name}.`)}>
          <Trash2 />
        </Button>
      </Row>
      {p.custom && (
        <Row label={p.api} htmlFor={`studio-base-${p.id}`}>
          <Field id={`studio-base-${p.id}`} value={p.base} busy={busy} wide onSave={(b) => void run("media_base", { id: p.id, base: b })} />
        </Row>
      )}
    </>
  );
}

function AddProvider({ data, busy, run }: { data: MediaBlock; busy: boolean; run: Run }) {
  const [custom, setCustom] = useState(false);
  const [name, setName] = useState("");
  const [api, setApi] = useState(data.apis[0]?.id ?? "openai");
  const [base, setBase] = useState("");
  const add = () =>
    void run("media_add", { name, api, base }, `Added ${name.trim()}.`).then((ok) => {
      if (!ok) return;
      setCustom(false);
      setName("");
      setBase("");
    });
  return (
    <>
      <Row label="Add provider" htmlFor="studio-add-provider">
        <Select<string>
          // A new list after an add starts the picker over, so it shows "Choose…" again rather than the provider just added.
          key={data.add.map((a) => a.id).join(" ")}
          id="studio-add-provider"
          size="sm"
          className="w-[240px] max-w-full"
          value={custom ? CUSTOM : ""}
          placeholder="Choose…"
          disabled={busy}
          onChange={(v) => {
            if (v === CUSTOM) setCustom(true);
            else {
              setCustom(false);
              const s = data.add.find((a) => a.id === v);
              void run("media_add", { known: v }, s ? `Added ${s.name}.` : undefined);
            }
          }}
          options={[...data.add.map((a) => ({ value: a.id, label: a.name })), { value: CUSTOM, label: "Custom endpoint" }]}
        />
      </Row>
      {custom && (
        <>
          <Row label="Name" htmlFor="studio-new-name">
            <input id="studio-new-name" spellCheck={false} autoComplete="off" className="field w-[300px] max-w-full py-[5px] text-[12.5px] text-text" value={name} onChange={(e) => setName(e.target.value)} />
          </Row>
          <Row label="API" htmlFor="studio-new-api">
            <Select<string> id="studio-new-api" size="sm" className="w-[300px] max-w-full" value={api} onChange={setApi} options={data.apis.map((a) => ({ value: a.id, label: a.label }))} />
          </Row>
          <Row label="Base URL" htmlFor="studio-new-base">
            <input
              id="studio-new-base"
              spellCheck={false}
              autoComplete="off"
              placeholder="https://"
              className="field w-[300px] max-w-full py-[5px] text-[12.5px] text-text"
              value={base}
              onChange={(e) => setBase(e.target.value)}
            />
          </Row>
          <div className="flex justify-end gap-2 border-b border-border py-2">
            <Button size="sm" disabled={busy} onClick={() => setCustom(false)}>
              Cancel
            </Button>
            <Button size="sm" variant="primary" disabled={busy || !name.trim() || !base.trim()} onClick={add}>
              Add
            </Button>
          </div>
        </>
      )}
    </>
  );
}

// Generation's rows, then the providers with their keys.
export function StudioMedia({ data, busy, run }: { data: MediaBlock; busy: boolean; run: Run }) {
  const made = data.kinds.filter((k) => GENERATED.includes(k.id));
  return (
    <>
      <section className="flex flex-col">
        <PaneHead>Generation</PaneHead>
        {made.map((k) => (
          <KindRow key={k.id} k={k} busy={busy} run={run} />
        ))}
      </section>
      <section className="flex flex-col">
        <PaneHead>Providers</PaneHead>
        {data.providers.map((p) => (
          <ProviderRows key={p.id} p={p} busy={busy} run={run} />
        ))}
        <AddProvider data={data} busy={busy} run={run} />
      </section>
    </>
  );
}
