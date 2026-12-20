import { Plus } from "lucide-react";
import type { ReactNode } from "react";
import { Controller, useFormContext } from "react-hook-form";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { useApp } from "@/store/app";
import type { Form } from "./form";
import { useProviderPage } from "./sections";

// Shown wherever models are picked before any provider has been added: one line and the way to add one.
export function NoProviders({ then }: { then?: string }) {
  return (
    <div className="flex flex-col items-center gap-3 rounded-md border border-dashed border-border-strong px-6 py-8 text-center">
      <span className="text-[14px] font-semibold">No providers yet</span>
      <span className="max-w-[420px] text-[12.5px] text-text-2">
        Add a provider{then ? `, ${then}` : ""}. Its models show up here once it's added.
      </span>
      <Button
        size="sm"
        variant="primary"
        onClick={() => {
          useProviderPage.setState({ provider: null, adding: true, form: null });
          useApp.setState({ settings: "providers" });
        }}
      >
        <Plus />
        Add provider
      </Button>
    </div>
  );
}

export const Help = ({ children, className }: { children: ReactNode; className?: string }) => (
  <p className={cn("m-0 text-[12.5px] leading-normal text-text-2", className)}>{children}</p>
);

// One setting: its name, the control and a line of help.
export function Setting({ label, htmlFor, children }: { label?: string; htmlFor?: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-1.5 border-b border-border py-3.5 last:border-b-0">
      {label &&
        (htmlFor ? (
          <label htmlFor={htmlFor} className="font-semibold">
            {label}
          </label>
        ) : (
          <span className="font-semibold">{label}</span>
        ))}
      {children}
    </div>
  );
}

export const PaneHead = ({ children }: { children: ReactNode }) => (
  <h3 className="mb-0 mt-5 text-[11px] font-semibold uppercase tracking-[.07em] text-text-3 first:mt-0">{children}</h3>
);

// A labelled field in the Model pane's grid.
export function Field({
  label,
  extra,
  children,
  wide,
}: {
  label: string;
  extra?: ReactNode;
  children: ReactNode;
  wide?: boolean;
}) {
  return (
    <label className={cn("flex min-w-0 flex-col gap-1 text-[12.5px] font-medium text-text-2", wide && "col-span-2")}>
      <span>
        {label} {extra}
      </span>
      {children}
    </label>
  );
}

export function Check({ name, children }: { name: keyof Form; children: ReactNode }) {
  const { register } = useFormContext<Form>();
  return (
    <label className="flex cursor-pointer items-center gap-2">
      <input type="checkbox" {...register(name)} />
      {children}
    </label>
  );
}

// A row of choices on one bar, bound to a field.
export function SegmentedField<T extends string>({
  name,
  label,
  options,
}: {
  name: keyof Form;
  label: string;
  options: { value: T; label: string }[];
}) {
  const { control } = useFormContext<Form>();
  return (
    <Controller
      control={control}
      name={name}
      render={({ field }) => (
        <Segmented<T> label={label} value={field.value as T} onChange={field.onChange} options={options} />
      )}
    />
  );
}

const COLS = {
  2: "grid-cols-2 max-sm:grid-cols-1",
  3: "grid-cols-3 max-sm:grid-cols-1",
  4: "grid-cols-4 max-md:grid-cols-2 max-sm:grid-cols-1",
};

// Cards to pick one of, each with a title, help and an optional picture.
export function Choices<T extends string>({
  name,
  label,
  options,
  cols = 3,
}: {
  name: keyof Form;
  label: string;
  options: { value: T; title: string; help: string; picture?: ReactNode }[];
  cols?: 2 | 3 | 4;
}) {
  const { register } = useFormContext<Form>();
  return (
    <div role="radiogroup" aria-label={label} className={cn("grid gap-2", COLS[cols])}>
      {options.map((o) => (
        <label key={o.value} className="cursor-pointer">
          <input type="radio" value={o.value} {...register(name)} className="peer sr-only" />
          <span className="flex h-full flex-col gap-1 rounded-md border border-border-strong p-2.5 peer-checked:border-text peer-checked:shadow-[0_0_0_1px_var(--text)] peer-focus-visible:outline peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-text hover:bg-surface">
            {o.picture}
            <strong className="text-[13px]">{o.title}</strong>
            <span className="text-[12px] leading-snug text-text-2">{o.help}</span>
          </span>
        </label>
      ))}
    </div>
  );
}
