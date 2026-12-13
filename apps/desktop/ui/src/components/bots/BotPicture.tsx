import { cn } from "@/lib/cn";
import type { BotPictureValue } from "@/lib/types";

// A bot's picture: the first letter of its name on one of three tones, darkest first, or an image picked in its
// Settings. Sizes: sm in lists, md on cards. A paused bot's picture is dimmed.
const TONES = ["border-text bg-text text-bg", "border-border-strong bg-surface-2 text-text", "border-border-strong bg-bg text-text-2"];

export function BotPicture({ name, picture, tone, size = "md", dim }: {
  name: string;
  picture?: BotPictureValue;
  tone?: number;
  size?: "sm" | "md";
  dim?: boolean;
}) {
  const box = cn("shrink-0 rounded-full border", size === "sm" ? "size-[18px] text-[10px]" : "size-11 text-[17px]", dim && "opacity-50");
  if (picture?.kind === "image") return <img aria-hidden alt="" src={picture.data} className={cn(box, "border-border object-cover")} />;
  const t = picture?.kind === "letter" ? picture.tone : (tone ?? 0);
  const letter = (name.trim()[0] || "?").toUpperCase();
  return (
    <span aria-hidden className={cn(box, "grid place-items-center font-semibold", TONES[t] || TONES[0])}>
      {letter}
    </span>
  );
}

export const BOT_TONES = TONES.length;
