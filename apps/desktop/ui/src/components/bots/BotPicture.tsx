import { cn } from "@/lib/cn";

// A bot's picture: the first letter of its name on one of three tones, darkest first. Sizes: sm in lists, md on cards.
const TONES = ["border-text bg-text text-bg", "border-border-strong bg-surface-2 text-text", "border-border-strong bg-bg text-text-2"];

export function BotPicture({ name, tone, size = "md", dim }: { name: string; tone: number; size?: "sm" | "md"; dim?: boolean }) {
  const letter = (name.trim()[0] || "?").toUpperCase();
  return (
    <span
      aria-hidden
      className={cn(
        "grid shrink-0 place-items-center rounded-full border font-semibold",
        TONES[tone] || TONES[0],
        size === "sm" ? "size-[18px] text-[10px]" : "size-11 text-[17px]",
        dim && "opacity-50",
      )}
    >
      {letter}
    </span>
  );
}

export const BOT_TONES = TONES.length;
