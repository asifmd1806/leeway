import { cn } from "@/lib/cn";

// Leeway's mark: a rounded square in the accent color with a bar on its right.
export function Mark({ big }: { big?: boolean }) {
  return (
    <span
      aria-hidden
      className={cn("relative shrink-0 bg-accent", big ? "size-11 rounded-[12px]" : "size-[18px] rounded-[5px]")}
    >
      <span
        className={cn(
          "absolute bg-accent-text",
          big ? "inset-[12px_12px_12px_22px] rounded-[3px]" : "inset-[5px_5px_5px_9px] rounded-[1.5px]",
        )}
      />
    </span>
  );
}
