// Settings > Subagent models: the three tiers a subagent can ask for, each with the model it runs on and an optional
// reasoning effort. An empty tier runs on the session's own model. Fields are part of the settings form, saved with
// Save. Picking a model from a provider's page (Providers) fills the same fields.
import { X } from "lucide-react";
import { useFormContext } from "react-hook-form";
import { Button } from "@/components/ui/button";
import type { AppInfo, TierName } from "@/lib/types";
import { useApp } from "@/store/app";
import { TIERS, type Form } from "./form";
import { Help } from "./parts";

// "provider/model" choices for the datalist: every provider's default model, and the session's.
function suggestions(info: AppInfo): string[] {
  const out = new Set<string>();
  if (info.effective.provider && info.effective.model) out.add(`${info.effective.provider}/${info.effective.model}`);
  for (const p of info.providers) if (p.default_model) out.add(`${p.name}/${p.default_model}`);
  return [...out];
}

export function TiersPane() {
  const info = useApp((s) => s.info);
  if (!info) return null;
  return (
    <div className="flex flex-col gap-4">
      <Help>
        The main agent can hand a job to a subagent and say which tier it needs. Each tier runs on the model you give it here, written as provider/model.
        A tier left empty runs on the session's own model. A model's page under Providers can fill these in too.
      </Help>
      <datalist id="tier-models">
        {suggestions(info).map((m) => (
          <option key={m} value={m} />
        ))}
      </datalist>
      <div className="flex flex-col gap-3">
        {TIERS.map((t) => (
          <TierCard key={t.id} tier={t.id} label={t.label} help={t.help} info={info} />
        ))}
      </div>
    </div>
  );
}

function TierCard({ tier, label, help, info }: { tier: TierName; label: string; help: string; info: AppInfo }) {
  const { register, watch, setValue } = useFormContext<Form>();
  const value = watch(`tier_${tier}`).trim();
  const now = info.tiers?.find((t) => t.tier === tier);
  const session = `${info.effective.provider}/${info.effective.model || ""}`;
  const runsOn = value || (now?.assigned ? `${now.provider}/${now.model}` : null);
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
      <div className="grid grid-cols-[minmax(0,1fr)_180px] gap-2 max-sm:grid-cols-1">
        <label className="flex min-w-0 flex-col gap-1 text-[12px] font-medium text-text-2">
          Model
          <input
            className="field font-code text-[12.5px] text-text"
            list="tier-models"
            spellCheck={false}
            autoComplete="off"
            placeholder={`the session's model (${session})`}
            {...register(`tier_${tier}`)}
          />
        </label>
        <label className="flex min-w-0 flex-col gap-1 text-[12px] font-medium text-text-2">
          Reasoning effort
          <select className="field text-[12.5px] text-text" {...register(`tier_${tier}_effort`)}>
            <option value="">The model's default</option>
            <option value="low">Low</option>
            <option value="medium">Medium</option>
            <option value="high">High</option>
          </select>
        </label>
      </div>
      <span className="text-[12px] text-text-3">
        {runsOn ? (
          <>
            Runs on <code className="font-code text-[11.5px] text-text-2">{runsOn}</code>
          </>
        ) : (
          <>
            Runs on the session's model, now <code className="font-code text-[11.5px] text-text-2">{session}</code>
          </>
        )}
      </span>
    </section>
  );
}
