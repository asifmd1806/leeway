import { Laptop, Server } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { PicturePicker } from "@/components/bots/PicturePicker";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/cn";
import { invoke } from "@/lib/transport";
import type { Bot, BotPictureValue, Catalog, ModelChoice, VoiceStatus } from "@/lib/types";
import { ask, call, refreshProjects } from "@/store/app";
import { clearBrowserData } from "@/store/browser";
import { useVoiceReady } from "@/store/talk";
import { toast } from "@/store/toast";

// A bot's Settings tab, in sections: the bot itself (name, picture, purpose), where it runs (set when it was made),
// its one permission setting, its model and voice model, and clearing its browser data (Pause and Delete are in the page's header).
// Labels and controls only. On a wide window the sections sit two by two.
export function BotSettings({ b }: { b: Bot }) {
  const save = async (edit: Record<string, unknown>) => {
    try {
      await call("update_bot", { id: b.id, ...edit });
    } finally {
      await refreshProjects();
    }
  };
  return (
    <div className="grid grid-cols-1 gap-4 min-[1180px]:grid-cols-2">
      <Section title="Bot">
        <Row label="Name">
          <NameField b={b} save={save} />
        </Row>
        <Row label="Picture">
          <PictureField b={b} save={save} />
        </Row>
        <Row label="Purpose" top>
          <PurposeField b={b} save={save} />
        </Row>
        <Row label="Primary bot">
          <Switch
            on={!!b.primary}
            disabled={!!b.primary}
            onChange={() => void save({ primary: true })}
            label="Primary bot"
            tip=""
          />
        </Row>
      </Section>
      <Section title="Runs on">
        <Row label="Computer">
          <span className="flex items-center gap-1.5">
            {b.workdir.kind === "ssh" ? <Server className="size-4" /> : <Laptop className="size-4" />}
            {b.workdir.kind === "ssh" ? b.workdir.host : "This computer"}
          </span>
        </Row>
        <Row label="Home folder">
          <span className="truncate font-mono text-[12.5px]">{b.workdir.path}</span>
        </Row>
        <Row label="Workbench">
          <Workbench name={b.workbench} />
        </Row>
      </Section>
      <Section title="Permissions">
        <Row label="Permissions">
          <Select
            label="Permissions"
            value={b.permissions}
            onChange={(v) => void save({ permissions: v })}
            options={[
              { value: "allow_safe", label: "Allow safe, ask otherwise" },
              { value: "always_allow", label: "Always allow" },
            ]}
            className="w-full max-w-[280px]"
          />
        </Row>
      </Section>
      <Section title="Model">
        <Row label="Model">
          <ModelField b={b} save={save} />
        </Row>
        {b.workdir.kind !== "ssh" && <VoiceModelRow b={b} save={save} />}
      </Section>
      <Section title="Actions">
        <Row label="Browser data">
          <Button
            size="sm"
            onClick={async () => {
              if (
                !(await ask(
                  `Clear ${b.name}'s browser data?`,
                  "Closes its browser tabs and signs it out of every site.",
                  "Clear",
                ))
              )
                return;
              clearBrowserData(b.id)
                .then(() => toast("Browser data cleared."))
                .catch((e) => toast(String(e), 6000));
            }}
          >
            Clear
          </Button>
        </Row>
      </Section>
    </div>
  );
}

type Save = (edit: Record<string, unknown>) => Promise<void>;

// A section's card.
function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="flex flex-col gap-1 rounded-md border border-border px-4 pb-3 pt-3.5">
      <h2 className="m-0 mb-1 text-[11px] font-semibold uppercase tracking-[.06em] text-text-3">{title}</h2>
      {children}
    </section>
  );
}

function Row({ label, top, children }: { label: string; top?: boolean; children: ReactNode }) {
  return (
    <div className={cn("grid grid-cols-[120px_minmax(0,1fr)] gap-3 py-1", top ? "items-start" : "items-center")}>
      <span className={cn("text-text-2", top && "pt-[7px]")}>{label}</span>
      <div className="flex min-w-0 items-center">{children}</div>
    </div>
  );
}

const FIELD =
  "w-full rounded-sm border border-border-strong bg-bg px-2.5 py-[7px] text-text outline-none focus:border-text";

// Saved when the field loses focus or on Enter; a blank or unchanged name is put back.
function NameField({ b, save }: { b: Bot; save: Save }) {
  const [v, setV] = useState(b.name);
  useEffect(() => setV(b.name), [b.name]);
  const commit = () => {
    const name = v.trim();
    if (!name || name === b.name) return setV(b.name);
    save({ name }).catch(() => setV(b.name));
  };
  return (
    <input
      aria-label="Name"
      value={v}
      maxLength={60}
      onChange={(e) => setV(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.currentTarget.blur();
        if (e.key === "Escape") {
          setV(b.name);
          e.currentTarget.blur();
        }
      }}
      className={cn(FIELD, "max-w-[280px]")}
    />
  );
}

function PurposeField({ b, save }: { b: Bot; save: Save }) {
  const [v, setV] = useState(b.purpose);
  useEffect(() => setV(b.purpose), [b.purpose]);
  const commit = () => {
    const purpose = v.trim();
    if (!purpose || purpose === b.purpose) return setV(b.purpose);
    save({ purpose }).catch(() => setV(b.purpose));
  };
  return (
    <textarea
      aria-label="Purpose"
      value={v}
      rows={3}
      onChange={(e) => setV(e.target.value)}
      onBlur={commit}
      className={cn(FIELD, "resize-y")}
    />
  );
}

// The letter, the built-in icons, or an image of the person's own. An image picked earlier stays in the row.
function PictureField({ b, save }: { b: Bot; save: Save }) {
  const [own, setOwn] = useState<BotPictureValue | null>(b.picture.kind === "image" ? b.picture : null);
  useEffect(() => {
    if (b.picture.kind === "image") setOwn(b.picture);
  }, [b.picture]);
  return <PicturePicker name={b.name} value={b.picture} own={own} onChange={(picture) => void save({ picture })} />;
}

function ModelField({ b, save }: { b: Bot; save: Save }) {
  const [models, setModels] = useState<ModelChoice[] | null>(null);
  useEffect(() => {
    invoke<ModelChoice[]>("configured_models")
      .then(setModels)
      .catch(() => setModels([]));
  }, []);
  if (models === null) return null;
  const options = [
    { value: "", label: "Default" },
    ...models.filter((m) => m.value).map((m) => ({ value: m.value, label: m.name || m.value })),
  ];
  const value = b.model || "";
  if (value && !options.some((o) => o.value === value)) options.push({ value, label: value });
  return (
    <Select
      label="Model"
      value={value}
      onChange={(v) => void save({ model: v || null })}
      options={options}
      className="w-full max-w-[280px]"
    />
  );
}

// The speech-to-speech model the bot's voice mode uses: Default (the one in Settings > Voice), or one of its own.
function VoiceModelRow({ b, save }: { b: Bot; save: Save }) {
  const ready = useVoiceReady();
  const [status, setStatus] = useState<VoiceStatus | null>(null);
  useEffect(() => {
    if (!ready) return;
    invoke<VoiceStatus>("voice_status")
      .then(setStatus)
      .catch(() => setStatus(null));
  }, [ready]);
  const models = status?.models || [];
  if (!ready || !models.length) return null;
  const name = (value: string | null | undefined) => {
    const m = models.find((m) => m.value === value);
    return m ? `${m.label} (${m.provider_label})` : value || "";
  };
  const fallback = name(status?.model);
  const options = [
    { value: "", label: fallback ? `Default (${fallback})` : "Default" },
    ...models.map((m) => ({ value: m.value, label: name(m.value) })),
  ];
  const value = b.voice_model || "";
  if (value && !options.some((o) => o.value === value)) options.push({ value, label: value });
  return (
    <Row label="Voice model">
      <Select
        label="Voice model"
        value={value}
        onChange={(v) => void save({ voice_model: v || null })}
        options={options}
        className="w-full max-w-[280px]"
      />
    </Row>
  );
}

// A workbench by its title, as Settings lists it, or None.
function Workbench({ name }: { name?: string | null }) {
  const [title, setTitle] = useState<string | null>(null);
  useEffect(() => {
    if (!name) return;
    invoke<Catalog>("list_workbenches")
      .then((c) => setTitle(c.workbenches.find((w) => w.name === name)?.title || name))
      .catch(() => setTitle(name));
  }, [name]);
  return <span>{name ? title || name : "None"}</span>;
}
