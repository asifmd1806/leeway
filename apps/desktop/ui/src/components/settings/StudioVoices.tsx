import { useEffect, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { bytes } from "@/lib/format";
import { PaneHead } from "./parts";

// Settings > Studio's speech to text and text to speech, the API keys they need and the models on this computer,
// as the backend's `studio` block gives them (see `leeway_workbench_studio::voices::view`).

interface Named {
  id: string;
  name: string;
}

interface Model {
  id: string;
  name: string;
  does: string;
  bytes: number;
  present: boolean;
  running: boolean;
  fraction: number;
  preparing: boolean;
  error: string | null;
}

export interface StudioBlock {
  hear: { on: string; model: string; service: string; models: Named[]; services: string[] };
  say: {
    on: string;
    voice: string;
    service: string;
    voices: Named[];
    services: string[];
    api_voice: string;
    api_voices: Named[];
    api_voices_error: string | null;
  };
  keys: { service: string; env: string; saved: boolean }[];
  models: Model[];
}

type Run = (action: string, args: Record<string, unknown>, done?: string) => Promise<boolean>;

const WHERE = ["This computer", "API"].map((v) => ({ value: v, label: v }));

function Row({ label, htmlFor, children }: { label: string; htmlFor?: string; children: ReactNode }) {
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

function Pick({ id, value, options, busy, onPick }: { id: string; value: string; options: Named[]; busy: boolean; onPick: (v: string) => void }) {
  return (
    <Select<string>
      id={id}
      size="sm"
      className="w-[240px] max-w-full"
      value={value}
      disabled={busy}
      onChange={(v) => v !== value && onPick(v)}
      options={options.map((o) => ({ value: o.id, label: o.name }))}
    />
  );
}

// Download, how far it is, or Remove.
function ModelButton({ m, busy, run, removable }: { m: Model; busy: boolean; run: Run; removable: boolean }) {
  if (m.running)
    return (
      <>
        <span className="text-[12.5px] tabular-nums text-text-2">{m.preparing ? "Preparing…" : `${Math.round(m.fraction * 100)}%`}</span>
        <Button size="sm" disabled={busy || m.preparing} onClick={() => void run("model_cancel", { id: m.id })}>
          Stop
        </Button>
      </>
    );
  if (m.present)
    return removable ? (
      <Button size="sm" disabled={busy} onClick={() => void run("model_remove", { id: m.id }, `Removed ${m.name}.`)}>
        Remove
      </Button>
    ) : null;
  return (
    <Button size="sm" disabled={busy} onClick={() => void run("model_download", { id: m.id })}>
      Download
    </Button>
  );
}

function KeyRow({ service, saved, busy, run }: { service: string; saved: boolean; busy: boolean; run: Run }) {
  const [key, setKey] = useState("");
  const id = `studio-key-${service}`;
  const save = () => {
    if (key.trim()) void run("studio_key", { service, key }, `Saved the API key for ${service}.`).then((ok) => ok && setKey(""));
  };
  return (
    <Row label={`${service} API key`} htmlFor={saved ? undefined : id}>
      {saved ? (
        <>
          <span className="font-code text-[12.5px] text-text-3">••••••••••••</span>
          <Button size="sm" disabled={busy} onClick={() => void run("studio_key", { service, key: "" }, `Removed the API key for ${service}.`)}>
            Remove
          </Button>
        </>
      ) : (
        <>
          <input
            id={id}
            type="password"
            autoComplete="off"
            spellCheck={false}
            className="field w-[240px] max-w-full py-[5px] text-[12.5px] text-text"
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
      )}
    </Row>
  );
}

export function StudioVoices({ data, busy, run, refresh }: { data: StudioBlock; busy: boolean; run: Run; refresh: () => void }) {
  const { hear, say, keys, models } = data;
  const set = (key: string, value: string) => void run("studio_set", { key, value });
  const model = (id: string) => models.find((m) => m.id === id);
  const keyRow = (service: string) => {
    const k = keys.find((k) => k.service === service);
    return k ? <KeyRow key={service} service={service} saved={k.saved} busy={busy} run={run} /> : null;
  };
  const heard = model(hear.model);
  const kokoro = models.find((m) => m.does === "text to speech");
  // A model picked but not here offers its download beside the pick.
  const fetchHere = (m?: Model) => (m && !m.present ? <ModelButton m={m} busy={busy} run={run} removable={false} /> : null);

  // While a download runs, read how far it is every second.
  const downloading = models.some((m) => m.running);
  useEffect(() => {
    if (!downloading) return;
    const t = window.setInterval(refresh, 1000);
    return () => window.clearInterval(t);
  }, [downloading, refresh]);

  return (
    <>
      <section className="flex flex-col">
        <Row label="Speech to text">
          <Segmented<string> label="Speech to text" value={hear.on} onChange={(v) => v !== hear.on && set("hear_on", v)} options={WHERE} />
        </Row>
        {hear.on === "API" ? (
          <>
            <Row label="Provider" htmlFor="studio-hear-service">
              <Pick id="studio-hear-service" value={hear.service} options={hear.services.map((s) => ({ id: s, name: s }))} busy={busy} onPick={(v) => set("hear_service", v)} />
            </Row>
            {keyRow(hear.service)}
          </>
        ) : (
          <Row label="Model" htmlFor="studio-hear-model">
            {fetchHere(heard)}
            <Pick id="studio-hear-model" value={hear.model} options={hear.models} busy={busy} onPick={(v) => set("hear_model", v)} />
          </Row>
        )}
        <Row label="Text to speech">
          <Segmented<string> label="Text to speech" value={say.on} onChange={(v) => v !== say.on && set("say_on", v)} options={WHERE} />
        </Row>
        {say.on === "API" ? (
          <>
            <Row label="Provider" htmlFor="studio-say-service">
              <Pick id="studio-say-service" value={say.service} options={say.services.map((s) => ({ id: s, name: s }))} busy={busy} onPick={(v) => set("say_service", v)} />
            </Row>
            {say.service !== hear.service || hear.on !== "API" ? keyRow(say.service) : null}
            {say.api_voices.length > 0 && (
              <Row label="Voice" htmlFor="studio-say-api-voice">
                <Pick id="studio-say-api-voice" value={say.api_voice} options={say.api_voices} busy={busy} onPick={(v) => set("say_api_voice", v)} />
              </Row>
            )}
            {say.api_voices_error && keys.find((k) => k.service === say.service)?.saved && (
              <p className="m-0 py-2 text-right text-[12.5px] text-text-2">{say.api_voices_error}</p>
            )}
          </>
        ) : (
          <Row label="Voice" htmlFor="studio-say-voice">
            {fetchHere(kokoro)}
            <Pick id="studio-say-voice" value={say.voice} options={say.voices} busy={busy} onPick={(v) => set("say_voice", v)} />
          </Row>
        )}
      </section>
      <section className="flex flex-col">
        <PaneHead>Models</PaneHead>
        {models.map((m) => (
          <div key={m.id} className="flex min-h-[48px] items-center gap-3 border-b border-border py-2">
            <div className="flex min-w-0 flex-1 flex-col">
              <span className="font-semibold">{m.name}</span>
              <span className="text-[12.5px] text-text-2">
                {m.error ? m.error : `${m.does[0].toUpperCase()}${m.does.slice(1)} · ${bytes(m.bytes)}`}
              </span>
            </div>
            <ModelButton m={m} busy={busy} run={run} removable />
          </div>
        ))}
      </section>
    </>
  );
}
