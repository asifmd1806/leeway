import { Cpu, Laptop, Pencil, Server, ShieldCheck, Sparkles, UserRound, type LucideIcon } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { BotPicture } from "@/components/bots/BotPicture";
import { Button } from "@/components/ui/button";
import { PictureEditor } from "@/components/bots/PicturePicker";
import { Select } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/cn";
import { invoke } from "@/lib/transport";
import type { Bot, BotPictureValue, Catalog, ModelChoice, VoiceStatus } from "@/lib/types";
import { call, refreshProjects, setPrimaryBot } from "@/store/app";
import { useVoiceReady } from "@/store/talk";
import "./bot-settings.css";

// A bot's Settings tab, in sections: the bot itself (name, picture, purpose), where it runs (set when it was made),
// its one permission setting, and its model and voice model (Pause and Delete are in the page's header).
// Durable identity, execution location, and model/approval settings use distinct cards.
export function BotSettings({ b }: { b: Bot }) {
  const save = async (edit: Record<string, unknown>) => {
    try {
      await call("update_bot", { id: b.id, ...edit });
    } finally {
      await refreshProjects();
    }
  };
  return (
    <div className="bot-settings-grid grid gap-4">
      <Section
        title="Identity"
        detail="How this bot introduces itself and what it works on."
        Icon={UserRound}
        tone="identity"
        className="bot-settings-identity"
      >
        <div className="bot-settings-profile">
          <PictureField b={b} save={save} />
          <div className="flex min-w-0 flex-1 flex-col gap-3">
            <Field label="Name">
              <NameField b={b} save={save} />
            </Field>
            <Field label="Purpose">
              <PurposeField b={b} save={save} />
            </Field>
          </div>
        </div>
        <div className="flex items-center gap-3 rounded-lg border border-border bg-bg p-3">
          <span className="bot-setting-symbol bot-setting-symbol--primary">
            <Sparkles className="size-[18px]" aria-hidden />
          </span>
          <div className="min-w-0 flex-1">
            <h3 className="m-0 text-[13px] font-semibold">Primary bot</h3>
            <p className="m-0 mt-1 text-[12px] leading-normal text-text-3">
              The default bot for quick access and voice shortcuts.
            </p>
          </div>
          <Switch
            on={!!b.primary}
            disabled={!!b.primary}
            onChange={() => void setPrimaryBot(b.id)}
            label="Primary bot"
            tip=""
          />
        </div>
      </Section>
      <Section
        title="Runs on"
        detail="The location and workbench set when this bot was created."
        Icon={Laptop}
        tone="host"
        className="bot-settings-host"
      >
        <dl className="m-0 flex flex-col gap-2">
          <ReadOnly label="Computer">
            <span className="flex min-w-0 flex-wrap items-center gap-2">
              {b.workdir.kind === "ssh" ? (
                <Server className="size-4 shrink-0" />
              ) : (
                <Laptop className="size-4 shrink-0" />
              )}
              <span className="min-w-0 break-words">{b.workdir.kind === "ssh" ? b.workdir.host : "This computer"}</span>
              <span className="rounded-full border border-border px-1.5 text-[10px] text-text-3">
                {b.offline ? "Offline" : "Online"}
              </span>
            </span>
          </ReadOnly>
          <ReadOnly label="Home folder">
            <span title={b.workdir.path} className="break-all font-mono text-[12px]">
              {b.workdir.path}
            </span>
          </ReadOnly>
          <ReadOnly label="Workbench">
            <Workbench name={b.workbench} />
          </ReadOnly>
        </dl>
      </Section>
      <Section title="Models" detail="Choose the defaults for this bot's work and voice." Icon={Cpu} tone="model">
        <Field label="Model">
          <ModelField b={b} save={save} />
        </Field>
        {b.workdir.kind !== "ssh" && <VoiceModelRow b={b} save={save} />}
      </Section>
      <Section
        title="Permissions"
        detail="Control when the bot can act without asking."
        Icon={ShieldCheck}
        tone="permissions"
      >
        <Field label="Approval policy">
          <Select
            label="Permissions"
            value={b.permissions}
            onChange={(v) => void save({ permissions: v })}
            options={[
              { value: "allow_safe", label: "Allow safe, ask otherwise" },
              { value: "always_allow", label: "Always allow" },
            ]}
            className="w-full"
          />
        </Field>
      </Section>
    </div>
  );
}

type Save = (edit: Record<string, unknown>) => Promise<void>;

// Compact, semantic cards use the app's appearance tokens in both Classic and Glass.
function Section({
  title,
  detail,
  Icon,
  tone,
  className,
  children,
}: {
  title: string;
  detail: string;
  Icon: LucideIcon;
  tone: string;
  className?: string;
  children: ReactNode;
}) {
  return (
    <section
      aria-label={title}
      className={cn("flex min-w-0 flex-col gap-3 rounded-xl border border-border bg-surface p-4", className)}
    >
      <header className="flex items-start gap-3">
        <span className={`bot-setting-symbol bot-setting-symbol--${tone}`}>
          <Icon className="size-[18px]" aria-hidden />
        </span>
        <div className="min-w-0">
          <h2 className="m-0 text-[15px] font-semibold">{title}</h2>
          <p className="m-0 mt-0.5 text-[12px] leading-normal text-text-3">{detail}</p>
        </div>
      </header>
      {children}
    </section>
  );
}
function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-1.5">
      <span className="text-[12px] font-medium text-text-2">{label}</span>
      {children}
    </div>
  );
}
function ReadOnly({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[88px_minmax(0,1fr)] items-start gap-3 rounded-md bg-bg px-3 py-2">
      <dt className="text-[12px] text-text-3">{label}</dt>
      <dd className="m-0 min-w-0 text-[13px]">{children}</dd>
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
          e.preventDefault();
          setV(b.name);
        }
      }}
      className={FIELD}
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
  return (
    <PictureEditor
      name={b.name}
      value={b.picture}
      own={own}
      onChange={(picture) => void save({ picture })}
      trigger={(open) => (
        <div className="bot-settings-picture flex flex-col items-center justify-center gap-2 rounded-xl border border-border bg-bg p-2">
          <div className="w-[min(128px,100%)]">
            <BotPicture name={b.name} picture={b.picture} size="wizard" />
          </div>
          <Button size="act" className="w-full justify-center gap-1.5" onClick={open}>
            <Pencil />
            Change icon
          </Button>
        </div>
      )}
    />
  );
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
      className="w-full"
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
    <Field label="Voice model">
      <Select
        label="Voice model"
        value={value}
        onChange={(v) => void save({ voice_model: v || null })}
        options={options}
        className="w-full"
      />
    </Field>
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
