import { ImagePlus } from "lucide-react";
import { useId, useRef } from "react";
import { BOT_ICONS, BotPicture } from "@/components/bots/BotPicture";
import { Tip } from "@/components/ui/tip";
import { BOT_AVATARS } from "@/lib/botAvatars";
import { cn } from "@/lib/cn";
import type { BotPictureValue } from "@/lib/types";
import { toast } from "@/store/toast";

// Picking a bot's picture, in New bot and its Settings: its first letter, the built-in icons, and an image of the
// person's own (once chosen, it stays in the row to pick again).
export function PicturePicker({
  name,
  value,
  onChange,
  own,
}: {
  name: string;
  value: BotPictureValue;
  onChange: (p: BotPictureValue) => void;
  own?: BotPictureValue | null; // an image chosen earlier, kept in the row while another picture is picked
}) {
  const group = useId();
  const file = useRef<HTMLInputElement>(null);
  const letter: BotPictureValue = value.kind === "letter" ? value : { kind: "letter", tone: 0 };
  const image = value.kind === "image" ? value : own?.kind === "image" ? own : null;
  const choices: [string, BotPictureValue][] = [
    ["Letter", letter],
    ...BOT_ICONS.map(([n]): [string, BotPictureValue] => [n[0].toUpperCase() + n.slice(1), { kind: "icon", name: n }]),
    ...(image ? [["Your image", image] as [string, BotPictureValue]] : []),
  ];
  const same = (a: BotPictureValue, b: BotPictureValue) =>
    a.kind === b.kind &&
    (a.kind === "letter" ||
      (a.kind === "icon" && b.kind === "icon" && a.name === b.name) ||
      (a.kind === "image" && b.kind === "image" && a.data === b.data));
  return (
    <div className="min-w-0 space-y-2">
      <fieldset className="min-w-0">
        <legend className="mb-1 text-[11px] font-medium text-text-2">Bot avatars ({BOT_AVATARS.length})</legend>
        <div className="grid max-h-[216px] grid-cols-[repeat(auto-fit,minmax(56px,1fr))] gap-1 overflow-y-auto p-1">
          {BOT_AVATARS.map(({ id, label }) => {
            const p: BotPictureValue = { kind: "icon", name: id };
            return (
              <label key={id} className="relative min-w-0 cursor-pointer">
                <input
                  type="radio"
                  name={group}
                  aria-label={label + " avatar"}
                  checked={same(value, p)}
                  onChange={() => onChange(p)}
                  className="peer sr-only"
                />
                <span className="flex flex-col items-center gap-1 rounded-lg border border-transparent p-1 text-center text-[10px] text-text-2 peer-checked:border-text peer-checked:bg-surface-2 peer-focus-visible:ring-2 peer-focus-visible:ring-text">
                  <BotPicture name={label} picture={p} size="md" />
                  <span className="w-full break-words">{label}</span>
                </span>
              </label>
            );
          })}
        </div>
      </fieldset>
      <div role="radiogroup" aria-label="Other pictures" className="flex flex-wrap items-center gap-1">
        {choices.map(([label, p]) => {
          const on = same(value, p);
          return (
            <button
              key={label}
              type="button"
              role="radio"
              aria-checked={on}
              aria-label={label}
              onClick={() => onChange(p)}
              className={cn("rounded-full p-[2px] outline-offset-2", on ? "ring-[1.5px] ring-text" : "ring-0")}
            >
              <BotPicture name={name || "?"} picture={p} size="pick" />
            </button>
          );
        })}
        <Tip label="Choose image">
          <button
            type="button"
            aria-label="Choose image"
            onClick={() => file.current?.click()}
            className="grid size-9 place-items-center rounded-full border border-dashed border-border-strong text-text-2 hover:bg-surface-2 hover:text-text m-[2px]"
          >
            <ImagePlus size={16} strokeWidth={1.75} />
          </button>
        </Tip>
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
    </div>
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
