import { ImagePlus } from "lucide-react";
import { useRef } from "react";
import { BOT_ICONS, BotPicture } from "@/components/bots/BotPicture";
import { Tip } from "@/components/ui/tip";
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
    <div role="radiogroup" aria-label="Picture" className="flex flex-wrap items-center gap-1">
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
