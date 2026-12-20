import { Check, Copy, FolderOpen } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { cn } from "@/lib/cn";
import { copyText } from "@/lib/format";
import { invoke, CAN_OPEN_FOLDERS } from "@/lib/transport";
import { toast } from "@/store/toast";
import { Button } from "./button";
import { Tip } from "./tip";

export const Caption = ({ children, className }: { children: ReactNode; className?: string }) => (
  <div className={cn("text-[11px] font-semibold uppercase tracking-[.07em] text-text-3", className)}>{children}</div>
);

export const Tag = ({ children, className, title }: { children: ReactNode; className?: string; title?: string }) => (
  <span
    title={title}
    className={cn(
      "whitespace-nowrap rounded-full border border-border-strong px-[7px] py-px text-[10.5px] font-semibold uppercase tracking-[.05em] text-text-3",
      className,
    )}
  >
    {children}
  </span>
);

// A row of mutually exclusive choices that sit on one bar.
export function Segmented<T extends string>({
  value,
  onChange,
  options,
  label,
  className,
}: {
  value: T;
  onChange: (v: T) => void;
  options: { value: T; label: ReactNode }[];
  label: string;
  className?: string;
}) {
  return (
    <div
      role="radiogroup"
      aria-label={label}
      className={cn(
        "inline-flex gap-0.5 self-start rounded-sm border border-border-strong bg-surface p-0.5",
        className,
      )}
    >
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          role="radio"
          aria-checked={value === o.value}
          onClick={() => onChange(o.value)}
          className={cn(
            "rounded-[4px] px-3.5 py-[5px] font-medium text-text-2",
            value === o.value && "bg-bg font-semibold text-text shadow-[0_0_0_1px_var(--border-strong)]",
          )}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

// Copies a value; the icon turns into a tick for a moment.
export function CopyButton({ value, what, className }: { value: string; what?: string; className?: string }) {
  const [done, setDone] = useState(false);
  const timer = useRef(0);
  useEffect(() => () => clearTimeout(timer.current), []);
  const label = done ? "Copied" : what ? `Copy the ${what}` : "Copy the path";
  return (
    <Tip label={label}>
      <Button
        variant="ghost"
        size="act"
        aria-label={label}
        className={cn(
          "opacity-55 hover:opacity-100 focus-visible:opacity-100",
          done && "text-text opacity-100",
          className,
        )}
        onClick={async () => {
          await copyText(value);
          setDone(true);
          clearTimeout(timer.current);
          timer.current = window.setTimeout(() => setDone(false), 1400);
        }}
      >
        {done ? <Check /> : <Copy />}
      </Button>
    </Tip>
  );
}

// Opens a folder in the file manager (desktop app only; the web app's server may be on another computer).
export function OpenFolderButton({
  path,
  label = "Open the folder",
  className,
}: {
  path: string;
  label?: string;
  className?: string;
}) {
  if (!CAN_OPEN_FOLDERS) return null;
  return (
    <Tip label={label}>
      <Button
        variant="ghost"
        size="act"
        aria-label={label}
        className={cn("opacity-55 hover:opacity-100 focus-visible:opacity-100", className)}
        onClick={() => invoke("open_folder", { path }).catch((e) => toast(String(e), 6000))}
      >
        <FolderOpen />
      </Button>
    </Tip>
  );
}

// A path that loses its start, not its end, when it doesn't fit.
export const TailPath = ({ path, className }: { path: string; className?: string }) => (
  <span className={cn("tail-cut block min-w-0", className)} title={path}>
    <bdi>{path}</bdi>
  </span>
);

export function Empty({ children, className }: { children: ReactNode; className?: string }) {
  return <p className={cn("text-text-3", className)}>{children}</p>;
}
