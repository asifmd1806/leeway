import type { ReactNode } from "react";
import { Select } from "@/components/ui/select";
import { PaneHead } from "./parts";
import { VideoCapabilitySummary, type VideoCapabilities } from "./VideoCapabilitySummary";

// Settings > Studio's slots (what Studio makes), each with the provider and model it is made with, as the backend's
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
  capabilities?: VideoCapabilities | null;
}

export interface MediaBlock {
  kinds: MediaKind[];
}

export type Run = (action: string, args: Record<string, unknown>, done?: string) => Promise<boolean>;

const GENERATED = ["image", "video", "sound"];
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

// A slot's provider, then that provider's media models for it.
export function KindRow({ k, label, busy, run }: { k: MediaKind; label?: string; busy: boolean; run: Run }) {
  const pick = (provider: string, model = "", voice = "") =>
    void run("media_pick", { kind: k.id, provider, model, voice });
  // A model picked before that the provider no longer lists stays a choice.
  const models = k.model && !k.models.includes(k.model) ? [k.model, ...k.models] : k.models;
  return (
    <Row label={label ?? k.label} htmlFor={`studio-media-${k.id}`}>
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
      {k.provider && (
        <Select<string>
          id={`studio-model-${k.id}`}
          label={`${k.label} model`}
          size="sm"
          className="w-[200px] min-w-0 flex-1"
          value={k.model}
          disabled={busy}
          placeholder="Model"
          onChange={(m) => m !== k.model && pick(k.provider, m, k.voice ?? "")}
          options={models.map((m) => ({ value: m, label: m }))}
        />
      )}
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
      {/* Where the provider box is in the rows above, so the voice lines up with the model box. */}
      <span className="w-[160px] max-w-full shrink-0" />
      <Select<string>
        id="studio-media-voice"
        size="sm"
        className="w-[200px] min-w-0 flex-1"
        value={k.voice ?? ""}
        disabled={busy}
        onChange={(v) =>
          v !== k.voice && void run("media_pick", { kind: k.id, provider: k.provider, model: k.model, voice: v })
        }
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
        <div key={k.id}>
          <KindRow k={k} busy={busy} run={run} />
          {k.id === "video" && <VideoCapabilitySummary value={k.capabilities} />}
        </div>
      ))}
    </section>
  );
}
