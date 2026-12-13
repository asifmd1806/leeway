import { Laptop, Server, Trash2 } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { BOT_TONES, BotPicture } from "@/components/bots/BotPicture";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/cn";
import { invoke } from "@/lib/transport";
import type { Bot, BotPictureValue, Catalog, ModelChoice } from "@/lib/types";
import { ask, call, refreshProjects, removeBot } from "@/store/app";
import { clearBrowserData } from "@/store/browser";
import { toast } from "@/store/toast";

// A bot's Settings tab, in sections: the bot itself (name, picture, purpose), where it runs (set when it was made),
// its one permission setting, its model, and what can be done to it. Labels and controls only. On a wide window the
// sections sit two by two, with Actions across the bottom and its three controls side by side.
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
      </Section>
      <Section title="Actions" wide>
        <Row label="Browser data">
          <Button
            size="sm"
            onClick={async () => {
              if (!(await ask(`Clear ${b.name}'s browser data?`, "Closes its browser tabs and signs it out of every site.", "Clear"))) return;
              clearBrowserData(b.id)
                .then(() => toast("Browser data cleared."))
                .catch((e) => toast(String(e), 6000));
            }}
          >
            Clear
          </Button>
        </Row>
        <Row label="Pause bot">
          <Switch on={b.paused} label="Pause bot" tip={b.paused ? "On" : "Off"} onChange={() => void save({ paused: !b.paused })} />
        </Row>
        <Row label="Delete bot">
          <Button size="sm" variant="danger" onClick={() => void removeBot(b)}>
            <Trash2 />
            Delete
          </Button>
        </Row>
      </Section>
    </div>
  );
}

type Save = (edit: Record<string, unknown>) => Promise<void>;

// A section's card. Wide: across both columns, its rows side by side.
function Section({ title, wide, children }: { title: string; wide?: boolean; children: ReactNode }) {
  return (
    <section aria-label={title} className={cn("flex flex-col gap-1 rounded-md border border-border px-4 pb-3 pt-3.5", wide && "min-[1180px]:col-span-2")}>
      <h2 className="m-0 mb-1 text-[11px] font-semibold uppercase tracking-[.06em] text-text-3">{title}</h2>
      <div className={cn("flex flex-col gap-1", wide && "min-[1180px]:grid min-[1180px]:grid-cols-3 min-[1180px]:gap-x-6")}>{children}</div>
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

const FIELD = "w-full rounded-sm border border-border-strong bg-bg px-2.5 py-[7px] text-text outline-none focus:border-text";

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
  return <textarea aria-label="Purpose" value={v} rows={3} onChange={(e) => setV(e.target.value)} onBlur={commit} className={cn(FIELD, "resize-y")} />;
}

// The letter on each tone, then an image picked from a file, made 128 pixels square.
function PictureField({ b, save }: { b: Bot; save: Save }) {
  const file = useRef<HTMLInputElement>(null);
  const pick = (picture: BotPictureValue) => void save({ picture });
  const image = b.picture.kind === "image" ? b.picture : null;
  return (
    <div role="radiogroup" aria-label="Picture" className="flex flex-wrap items-center gap-1.5">
      {Array.from({ length: BOT_TONES }, (_, i) => {
        const on = b.picture.kind === "letter" && b.picture.tone === i;
        return (
          <button
            key={i}
            type="button"
            role="radio"
            aria-checked={on}
            aria-label={`Tone ${i + 1}`}
            onClick={() => pick({ kind: "letter", tone: i })}
            className={cn("rounded-full p-[2px]", on ? "ring-[1.5px] ring-text" : "ring-0")}
          >
            <BotPicture name={b.name} tone={i} size="sm" />
          </button>
        );
      })}
      {image && (
        <span role="radio" aria-checked aria-label="Image" className="rounded-full p-[2px] ring-[1.5px] ring-text">
          <BotPicture name={b.name} picture={image} size="sm" />
        </span>
      )}
      <Button size="sm" className="ml-1" onClick={() => file.current?.click()}>
        Choose image
      </Button>
      <input
        ref={file}
        type="file"
        accept="image/png,image/jpeg,image/webp,image/gif"
        className="hidden"
        onChange={(e) => {
          const f = e.target.files?.[0];
          e.target.value = "";
          if (f)
            squareImage(f)
              .then((data) => pick({ kind: "image", data }))
              .catch(() => toast("That file isn't an image Leeway can use.", 6000));
        }}
      />
    </div>
  );
}

// An image file cut to its middle square and drawn at 128 pixels, as a PNG data URL. (The page may show data: images
// but not blob: ones, so the file is read as a data URL first.)
function squareImage(f: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error("unreadable"));
    reader.onload = () => {
      const img = new Image();
      img.onload = () => {
        const side = Math.min(img.naturalWidth, img.naturalHeight);
        if (!side) return reject(new Error("empty"));
        const c = document.createElement("canvas");
        c.width = c.height = 128;
        c.getContext("2d")!.drawImage(img, (img.naturalWidth - side) / 2, (img.naturalHeight - side) / 2, side, side, 0, 0, 128, 128);
        resolve(c.toDataURL("image/png"));
      };
      img.onerror = () => reject(new Error("not an image"));
      img.src = String(reader.result);
    };
    reader.readAsDataURL(f);
  });
}

function ModelField({ b, save }: { b: Bot; save: Save }) {
  const [models, setModels] = useState<ModelChoice[] | null>(null);
  useEffect(() => {
    invoke<ModelChoice[]>("configured_models")
      .then(setModels)
      .catch(() => setModels([]));
  }, []);
  if (models === null) return null;
  const options = [{ value: "", label: "Default" }, ...models.filter((m) => m.value).map((m) => ({ value: m.value, label: m.name || m.value }))];
  const value = b.model || "";
  if (value && !options.some((o) => o.value === value)) options.push({ value, label: value });
  return <Select label="Model" value={value} onChange={(v) => void save({ model: v || null })} options={options} className="w-full max-w-[280px]" />;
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
