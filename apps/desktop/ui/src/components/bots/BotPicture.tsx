import { BookOpen, Bot, Calendar, ChartLine, Code, Mail, Search, Shield, type LucideIcon } from "lucide-react";
import { avatarSource } from "@/lib/botAvatars";
import { cn } from "@/lib/cn";
import type { BotPictureValue } from "@/lib/types";

// A bot's picture: the first letter of its name on one of three tones, darkest first, one of the built-in icons, or an
// image of the person's own. Sizes: sm in lists, pick in the picture pickers, md on cards, lg
// on top of its tasks. A paused bot's picture is dimmed.
const TONES = [
  "border-text bg-text text-bg",
  "border-border-strong bg-surface-2 text-text",
  "border-border-strong bg-bg text-text-2",
];

// The built-in icons, by the names the backend keeps (leeway_core::bot::ICONS).
export const BOT_ICONS: [string, LucideIcon][] = [
  ["bot", Bot],
  ["search", Search],
  ["book", BookOpen],
  ["code", Code],
  ["chart", ChartLine],
  ["shield", Shield],
  ["mail", Mail],
  ["calendar", Calendar],
];

const SIZES = {
  sm: { box: "size-[18px] text-[10px]", icon: 11 },
  pick: { box: "size-9 text-[14px]", icon: 17 },
  md: { box: "size-11 text-[17px]", icon: 21 },
  card: { box: "size-[76px] text-[30px]", icon: 34 },
  lg: { box: "size-[88px] text-[34px]", icon: 40 },
  wizard: { box: "aspect-square w-full text-[clamp(24px,5vw,48px)]", icon: 48 },
};

export function BotPicture({
  name,
  picture,
  tone,
  size = "md",
  dim,
}: {
  name: string;
  picture?: BotPictureValue;
  tone?: number;
  size?: keyof typeof SIZES;
  dim?: boolean;
}) {
  const s = SIZES[size];
  const box = cn("shrink-0 rounded-full border", s.box, dim && "opacity-50");
  const avatar = avatarSource(picture);
  if (avatar)
    return (
      <img
        aria-hidden
        alt=""
        src={avatar}
        className={cn(
          box,
          size === "card" || size === "wizard"
            ? "rounded-none border-0 bg-transparent object-contain"
            : "border-border bg-surface-2 object-contain",
        )}
      />
    );
  if (picture?.kind === "image")
    return <img aria-hidden alt="" src={picture.data} className={cn(box, "border-border object-cover")} />;
  if (picture?.kind === "icon") {
    const Icon = BOT_ICONS.find(([n]) => n === picture.name)?.[1] ?? Bot;
    return (
      <span aria-hidden className={cn(box, "grid place-items-center", TONES[1])}>
        <Icon size={s.icon} strokeWidth={1.75} />
      </span>
    );
  }
  const t = picture?.kind === "letter" ? picture.tone : (tone ?? 0);
  const letter = (name.trim()[0] || "?").toUpperCase();
  return (
    <span aria-hidden className={cn(box, "grid place-items-center font-semibold", TONES[t] || TONES[0])}>
      {letter}
    </span>
  );
}

export const BOT_TONES = TONES.length;
