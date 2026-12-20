import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";

// An on/off switch that acts straight away (not a form field).
export function Switch({
  on,
  onChange,
  label,
  disabled,
  tip,
}: {
  on: boolean;
  onChange: () => void;
  label: string;
  disabled?: boolean;
  tip?: string;
}) {
  return (
    <Tip label={tip ?? (on ? "On for new sessions" : "Off")}>
      <button
        type="button"
        role="switch"
        aria-checked={on}
        aria-label={label}
        disabled={disabled}
        onClick={onChange}
        className={cn(
          "relative h-[20px] w-[34px] shrink-0 rounded-full border transition-colors disabled:opacity-50",
          on ? "border-invert bg-invert" : "border-border-strong bg-surface-2",
        )}
      >
        <span
          className={cn(
            "absolute top-[2px] size-[14px] rounded-full transition-[left]",
            on ? "left-[16px] bg-invert-text" : "left-[2px] bg-bg shadow-sm",
          )}
        />
      </button>
    </Tip>
  );
}
