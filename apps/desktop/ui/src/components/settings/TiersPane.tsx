// Settings > Subagent models: the three tiers a subagent can ask for, each with the model it runs on (one of the models
// the added providers offer in the picker) and an optional reasoning effort. An empty tier runs on the session's own
// model. Fields are part of the settings form, saved with Save.
import { X } from "lucide-react";
import { useEffect } from "react";
import { useFormContext } from "react-hook-form";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/cn";
import type { AppInfo, TierName } from "@/lib/types";
import { useApp } from "@/store/app";
import { TIERS, type Form } from "./form";
import { providerName, useModelList } from "./ModelPane";
import { Help, NoProviders } from "./parts";
import { FormSelect } from "@/components/ui/select";
import { effortOptions, fitEffort, levelsOf } from "./efforts";

// The models a tier can run on: the ones each added provider offers in the model picker.
function choices(info: AppInfo): { value: string; label: string; hint?: string }[] {
  const out: { value: string; label: string; hint?: string }[] = [];
  for (const p of info.providers.filter((x) => x.listed).sort((a, b) => providerName(a).localeCompare(providerName(b)))) {
    const ids = p.picker ?? (p.default_model ? [p.default_model] : []);
    for (const id of ids) {
      const own = p.own_models?.find((m) => m.id === id);
      out.push({ value: `${p.name}/${id}`, label: own?.name || id, hint: providerName(p) });
    }
  }
  return out;
}

export function TiersPane() {
  const info = useApp((s) => s.info);
  if (!info) return null;
  if (!info.providers.some((p) => p.listed)) return <NoProviders then="then pick the models subagents run on" />;
  return (
    <div className="flex flex-col gap-4">
      <Help>A subagent runs on the model of the tier it asks for. Leave a tier on the session's model to use whatever the session runs on.</Help>
      <div className="flex flex-col gap-3">
        {TIERS.map((t) => (
          <TierCard key={t.id} tier={t.id} label={t.label} help={t.help} info={info} />
        ))}
      </div>
    </div>
  );
}

function TierCard({ tier, label, help, info }: { tier: TierName; label: string; help: string; info: AppInfo }) {
  const { watch, setValue } = useFormContext<Form>();
  const value = watch(`tier_${tier}`).trim();
  const effort = watch(`tier_${tier}_effort`);
  const [provider, ...rest] = value.split("/");
  const levels = levelsOf(useModelList(value ? provider : ""), rest.join("/"));
  const fitted = levels?.length ? fitEffort(levels, effort) : effort;
  useEffect(() => {
    if (fitted !== effort) setValue(`tier_${tier}_effort`, fitted, { shouldDirty: true });
  }, [fitted, effort, setValue, tier]);
  const list = choices(info);
  // A model set before (by hand, or from a provider no longer added) stays choosable rather than vanishing.
  if (value && !list.some((c) => c.value === value)) list.unshift({ value, label: value.split("/").slice(1).join("/"), hint: "Not in the picker" });
  const options = [{ value: "", label: "The session's model" }, ...list];
  return (
    <section className="flex flex-col gap-3 rounded-md border border-border bg-bg px-4 py-3.5">
      <div className="flex items-start gap-3">
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <h4 className="m-0 text-[14px] font-semibold">{label}</h4>
          <span className="text-[12.5px] text-text-2">{help}</span>
        </div>
        <Button
          size="sm"
          variant="ghost"
          disabled={!value}
          onClick={() => {
            setValue(`tier_${tier}`, "", { shouldDirty: true });
            setValue(`tier_${tier}_effort`, "", { shouldDirty: true });
          }}
        >
          <X />
          Clear
        </Button>
      </div>
      <div className={cn("grid gap-2 max-sm:grid-cols-1", levels?.length ? "grid-cols-[minmax(0,1fr)_180px]" : "grid-cols-1")}>
        <label className="flex min-w-0 flex-col gap-1 text-[12px] font-medium text-text-2">
          Model
          <FormSelect<Form> name={`tier_${tier}`} size="sm" options={options} />
        </label>
        {!!levels?.length && (
          <label className="flex min-w-0 flex-col gap-1 text-[12px] font-medium text-text-2">
            Reasoning effort
            <FormSelect<Form> name={`tier_${tier}_effort`} size="sm" options={effortOptions(levels)} />
          </label>
        )}
      </div>
    </section>
  );
}
