import { Check, ImagePlus, Search, X } from "lucide-react";
import { useId, useRef, useState, type ReactNode } from "react";
import { BOT_ICONS, BotPicture } from "@/components/bots/BotPicture";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { AVATAR_FILTERS, BOT_AVATARS, filterAvatars, matchesPictureStyle } from "@/lib/botAvatars";
import { cn } from "@/lib/cn";
import type { BotPictureValue } from "@/lib/types";
import { toast } from "@/store/toast";

type Props = {
  name: string;
  value: BotPictureValue;
  onChange: (p: BotPictureValue) => void;
  own?: BotPictureValue | null;
};

function same(a: BotPictureValue, b: BotPictureValue) {
  return (
    a.kind === b.kind &&
    (a.kind === "letter" ||
      (a.kind === "icon" && b.kind === "icon" && a.name === b.name) ||
      (a.kind === "image" && b.kind === "image" && a.data === b.data))
  );
}
function pictureLabel(p: BotPictureValue) {
  return p.kind === "letter"
    ? "Initial"
    : p.kind === "image"
      ? "Custom image"
      : BOT_AVATARS.find((a) => a.id === p.name)?.label || p.name[0].toUpperCase() + p.name.slice(1);
}

// Shared by the four-step wizard and the wide edit dialog. Native radios keep keyboard choice available.
export function PicturePicker({ name, value, onChange, own }: Props) {
  const group = useId();
  const file = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<string>("All");
  const letter: BotPictureValue = value.kind === "letter" ? value : { kind: "letter", tone: 0 };
  const image = value.kind === "image" ? value : own?.kind === "image" ? own : null;
  const choices: [string, BotPictureValue, string][] = [
    ["Initial", letter, "letter name text initials"],
    ...BOT_ICONS.map(([n]): [string, BotPictureValue, string] => [
      n[0].toUpperCase() + n.slice(1),
      { kind: "icon", name: n },
      "simple icon symbol outline",
    ]),
    ...(image ? [["Your image", image, "custom upload photo file"] as [string, BotPictureValue, string]] : []),
  ];
  const avatars = filterAvatars(query, category);
  const styles =
    category === "All" || category === "Other styles"
      ? choices.filter(([label, , tags]) => matchesPictureStyle(query, label, tags))
      : [];
  const upload =
    (category === "All" || category === "Other styles") &&
    matchesPictureStyle(query, "Upload image", "custom own picture photo file");
  const empty = !avatars.length && !styles.length && !upload;
  const reset = () => {
    setQuery("");
    setCategory("All");
  };
  const card = (label: string, p: BotPictureValue, src?: string) => (
    <label key={label} className="relative min-w-0 cursor-pointer">
      <input
        type="radio"
        name={group}
        aria-label={src ? label + " avatar" : label}
        checked={same(value, p)}
        onChange={() => onChange(p)}
        className="peer sr-only"
      />
      <span className="group flex h-full min-h-[112px] flex-col items-center justify-center gap-1 rounded-xl border border-border bg-surface px-2 py-2 text-center text-[12px] font-medium text-text outline-offset-2 transition-[border-color,background-color,box-shadow,transform] duration-150 hover:border-border-strong hover:bg-surface-2 motion-safe:hover:-translate-y-0.5 motion-reduce:transition-none peer-checked:border-text peer-checked:bg-surface-2 peer-checked:ring-1 peer-checked:ring-text peer-focus-visible:ring-2 peer-focus-visible:ring-text">
        {same(value, p) && (
          <span
            aria-hidden
            className="absolute right-1.5 top-1.5 grid size-5 place-items-center rounded-full bg-text text-bg"
          >
            <Check size={13} />
          </span>
        )}
        {src ? (
          <img src={src} alt="" className="size-[82px] object-contain sm:size-[95px]" />
        ) : (
          <BotPicture name={name} picture={p} size="lg" />
        )}
        <span className="w-full break-words">{label}</span>
      </span>
    </label>
  );
  return (
    <div className="min-w-0 space-y-3">
      <div className="flex flex-wrap items-center gap-3">
        <div className="relative min-w-[180px] flex-1">
          <Search
            size={17}
            aria-hidden
            className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-text-3"
          />
          <input
            type="text"
            role="searchbox"
            inputMode="search"
            aria-label="Search icons"
            placeholder="Search characters, roles, or icons…"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") e.preventDefault();
            }}
            className="field h-10 w-full pl-9 pr-8"
          />
          {query && (
            <button
              type="button"
              aria-label="Clear search"
              className="absolute right-2 top-1/2 -translate-y-1/2 text-text-2"
              onClick={() => setQuery("")}
            >
              <X size={16} />
            </button>
          )}
        </div>
        <div
          className="flex min-w-[145px] items-center gap-2 rounded-lg border border-border px-2 py-1"
          aria-live="polite"
        >
          <BotPicture name={name} picture={value} size="pick" />
          <div>
            <div className="text-[10px] text-text-3">Selected icon</div>
            <div className="text-[12px] font-semibold">{pictureLabel(value)}</div>
          </div>
        </div>
      </div>
      <div className="flex flex-wrap gap-1.5" aria-label="Icon categories">
        {AVATAR_FILTERS.map((item) => (
          <button
            key={item}
            type="button"
            aria-pressed={category === item}
            onClick={() => setCategory(item)}
            className={cn(
              "rounded-full border px-3 py-1.5 text-[11px] font-medium transition-colors motion-reduce:transition-none",
              category === item
                ? "border-text bg-text text-bg"
                : "border-border text-text-2 hover:bg-surface-2 hover:text-text",
            )}
          >
            {item}
          </button>
        ))}
      </div>
      <div className="flex items-center justify-between gap-2 text-[11px] text-text-2">
        <span role="status">
          {avatars.length + styles.length + Number(upload)}{" "}
          {avatars.length + styles.length + Number(upload) === 1 ? "option" : "options"} {query ? "found" : "available"}
          {category === "All" && !query ? " · 64 characters" : ""}
        </span>
        {(query || category !== "All") && (
          <button type="button" onClick={reset} className="underline">
            Reset filters
          </button>
        )}
      </div>
      <fieldset className="min-w-0">
        <legend className="sr-only">Bot icon choices</legend>
        {empty ? (
          <div className="grid min-h-[180px] place-content-center rounded-lg border border-dashed border-border px-4 text-center">
            <Search className="mx-auto mb-2 text-text-3" size={22} />
            <strong>No matching icons</strong>
            <span className="text-[12px] text-text-2">Try another name or role, or reset the filters.</span>
            <Button type="button" className="mx-auto mt-3" onClick={reset}>
              Show all icons
            </Button>
          </div>
        ) : (
          <div className="min-h-[140px] rounded-xl border border-border p-2">
            {avatars.length > 0 && (
              <div className="grid grid-cols-[repeat(auto-fill,minmax(94px,1fr))] gap-2 sm:grid-cols-[repeat(auto-fill,minmax(116px,1fr))]">
                {avatars.map((a) => card(a.label, { kind: "icon", name: a.id }, a.path))}
              </div>
            )}
            {(styles.length > 0 || upload) && (
              <div className={cn(avatars.length > 0 && "mt-4 border-t border-border pt-3")}>
                <div className="mb-2 text-[12px] font-semibold text-text-2">Other styles</div>
                <div className="grid grid-cols-[repeat(auto-fill,minmax(94px,1fr))] gap-2 sm:grid-cols-[repeat(auto-fill,minmax(116px,1fr))]">
                  {styles.map(([label, p]) => card(label, p))}
                  {upload && (
                    <button
                      type="button"
                      onClick={() => file.current?.click()}
                      className="flex min-h-[112px] flex-col items-center justify-center gap-2 rounded-xl border border-dashed border-border-strong p-2 text-[12px] text-text-2 hover:bg-surface-2 hover:text-text"
                    >
                      <ImagePlus size={25} />
                      Upload image
                    </button>
                  )}
                </div>
              </div>
            )}
          </div>
        )}
      </fieldset>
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
              .then((data) => onChange({ kind: "image", data }))
              .catch(() => toast("That file isn't an image Leeway can use.", 6000));
        }}
      />
    </div>
  );
}

// Settings and task header open the same roomy picker; only Apply commits a change.
export function PictureEditor({
  name,
  value,
  onChange,
  own,
  trigger,
}: Props & { trigger?: (open: () => void) => ReactNode }) {
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState(value);
  const [uploaded, setUploaded] = useState<BotPictureValue | null>(null);
  const start = () => {
    setDraft(value);
    setUploaded(own || null);
    setOpen(true);
  };
  return (
    <>
      {trigger ? (
        trigger(start)
      ) : (
        <Button type="button" onClick={start}>
          <BotPicture name={name} picture={value} size="pick" />
          Change icon
        </Button>
      )}
      <Dialog
        open={open}
        onClose={() => setOpen(false)}
        title="Change bot icon"
        describe="Choose a character, icon, or your own image."
        preventOutsideDismiss
        className="h-[min(82dvh,690px)] max-h-[calc(100dvh-20px)] w-[min(920px,calc(100vw-20px))]"
        footer={
          <>
            <Button type="button" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button
              type="button"
              variant="primary"
              onClick={() => {
                onChange(draft);
                setOpen(false);
              }}
            >
              Apply icon
            </Button>
          </>
        }
      >
        {open && (
          <PicturePicker
            name={name}
            value={draft}
            own={uploaded}
            onChange={(p) => {
              if (p.kind === "image") setUploaded(p);
              setDraft(p);
            }}
          />
        )}
      </Dialog>
    </>
  );
}

// An image file cut to its middle square and drawn at 128 pixels, as a PNG data URL. (The page may show data: images
// but not blob: ones, so the file is read as a data URL first.)
export function squareImage(f: File): Promise<string> {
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
        c.getContext("2d")!.drawImage(
          img,
          (img.naturalWidth - side) / 2,
          (img.naturalHeight - side) / 2,
          side,
          side,
          0,
          0,
          128,
          128,
        );
        resolve(c.toDataURL("image/png"));
      };
      img.onerror = () => reject(new Error("not an image"));
      img.src = String(reader.result);
    };
    reader.readAsDataURL(f);
  });
}
