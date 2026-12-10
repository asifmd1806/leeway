import { Select as S } from "radix-ui";
import { Check, ChevronDown, ChevronUp } from "lucide-react";
import { useRef, type ReactNode } from "react";
import { useController, type Control, type FieldValues, type Path } from "react-hook-form";
import { cn } from "@/lib/cn";

// The app's one dropdown, on Radix's Select: a button that shows the choice, and a list that opens under it with the
// choice ticked. Arrow keys, typeahead and Escape come with it. Every pick list in the app uses this, not a native
// <select>, so they all look and behave the same.

export type Option<T extends string = string> = {
  value: T;
  label: ReactNode;
  // A second, quieter line under the label in the open list.
  hint?: ReactNode;
  disabled?: boolean;
};

// Radix keeps "" for "nothing picked", so an option whose value is "" (a "None" or "Default" choice) goes in under
// this stand-in and comes back out as "".
const EMPTY = "\u0000empty";
const inner = (v: string) => (v === "" ? EMPTY : v);
const outer = (v: string) => (v === EMPTY ? "" : v);

export function Select<T extends string>({
  value,
  onChange,
  options,
  id,
  label,
  placeholder = "Choose…",
  disabled,
  size = "md",
  className,
  contentClassName,
  listClassName,
}: {
  value: T;
  onChange: (v: T) => void;
  options: Option<T>[];
  id?: string;
  // The name a screen reader gives the button, when no <label> points at its id.
  label?: string;
  placeholder?: string;
  disabled?: boolean;
  size?: "sm" | "md";
  className?: string;
  contentClassName?: string;
  // The open list's height, when the usual one doesn't suit.
  listClassName?: string;
}) {
  const known = options.some((o) => o.value === value);
  // The list always opens at its top, so its first choices show; the picked one is ticked (and has the keyboard)
  // wherever it is. Radix scrolls to the picked choice as the list opens, so this scrolls back once that is done.
  const fresh = useRef(false);
  const toTop = (el: HTMLElement) => {
    if (!fresh.current) return;
    fresh.current = false;
    requestAnimationFrame(() => (el.scrollTop = 0));
  };
  return (
    <S.Root
      value={known ? inner(value) : undefined}
      onValueChange={(v) => onChange(outer(v) as T)}
      onOpenChange={(open) => (fresh.current = open)}
      disabled={disabled}
    >
      <S.Trigger
        id={id}
        aria-label={label}
        className={cn(
          "group inline-flex min-w-0 items-center justify-between gap-2 rounded-[6px] border border-border-strong bg-bg text-left text-text transition-colors",
          "hover:border-text-3 focus-visible:border-text focus-visible:outline-none data-[state=open]:border-text",
          "disabled:cursor-default disabled:opacity-50 data-[placeholder]:text-text-3",
          size === "sm" ? "h-[30px] px-2.5 text-[12.5px]" : "h-[36px] px-3",
          className,
        )}
      >
        <span className="min-w-0 flex-1 truncate">
          <S.Value placeholder={placeholder} />
        </span>
        <S.Icon asChild>
          <ChevronDown className="size-4 shrink-0 text-text-3 transition-transform group-data-[state=open]:rotate-180" />
        </S.Icon>
      </S.Trigger>
      <S.Portal>
        <S.Content
          position="popper"
          sideOffset={4}
          collisionPadding={8}
          className={cn(
            "z-50 min-w-[var(--radix-select-trigger-width)] max-w-[min(420px,calc(100vw-16px))] overflow-hidden rounded-md border border-border-strong bg-bg shadow-pop",
            contentClassName,
          )}
        >
          <S.ScrollUpButton className="flex h-6 cursor-default items-center justify-center border-b border-border text-text-3">
            <ChevronUp className="size-4" />
          </S.ScrollUpButton>
          <S.Viewport
            onFocusCapture={(e) => toTop(e.currentTarget)}
            className={cn("p-[5px]", listClassName || "max-h-[min(360px,var(--radix-select-content-available-height))]")}
          >
            {options.map((o) => (
              <S.Item
                key={o.value}
                value={inner(o.value)}
                disabled={o.disabled}
                className={cn(
                  "relative flex cursor-pointer select-none flex-col rounded-sm py-[7px] pl-2.5 pr-8 outline-none",
                  "data-[disabled]:cursor-default data-[disabled]:opacity-40 data-[highlighted]:bg-surface-2 data-[state=checked]:font-semibold",
                  size === "sm" && "text-[12.5px]",
                )}
              >
                <S.ItemText>{o.label}</S.ItemText>
                {o.hint && <span className="text-[12px] font-normal text-text-3">{o.hint}</span>}
                <S.ItemIndicator className="absolute right-2.5 top-[9px]">
                  <Check className="size-4" />
                </S.ItemIndicator>
              </S.Item>
            ))}
          </S.Viewport>
          <S.ScrollDownButton className="flex h-6 cursor-default items-center justify-center border-t border-border text-text-3">
            <ChevronDown className="size-4" />
          </S.ScrollDownButton>
        </S.Content>
      </S.Portal>
    </S.Root>
  );
}

// The same dropdown tied to a React Hook Form field, for forms that `register` their other fields. Inside a
// FormProvider it finds the form itself; otherwise pass `control`.
export function FormSelect<F extends FieldValues>({
  name,
  control,
  ...rest
}: { name: Path<F>; control?: Control<F> } & Omit<Parameters<typeof Select<string>>[0], "value" | "onChange">) {
  const { field } = useController<F>({ name, control });
  return <Select {...rest} value={String(field.value ?? "")} onChange={(v) => field.onChange(v)} />;
}
