// Settings > Default model: the provider and model new sessions start with, how hard they think and when they stop.
// Keys and sign-ins live with each provider, under Providers; this page says whether the chosen one is ready and
// links there.
import { ArrowRight, ChevronRight } from "lucide-react";
import { useEffect, useState } from "react";
import { useFormContext } from "react-hook-form";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/cn";
import { invoke } from "@/lib/transport";
import type { AppInfo, ModelList, ProviderInfo } from "@/lib/types";
import { useApp } from "@/store/app";
import type { Form } from "./form";
import { Help, NoProviders, Setting } from "./parts";
import { useProviderPage } from "./sections";
import { FormSelect } from "@/components/ui/select";
import { EFFORTS_LONG } from "./efforts";

const KEY_WORDS: Record<string, string> = { saved: "saved in Leeway", environment: "taken from the environment", missing: "not set" };

// Whether a provider can be used as things stand, and the words for it.
export function providerStatus(p: ProviderInfo, info: AppInfo): { ready: boolean; text: string } {
  switch (p.auth) {
    case "account":
      return info.chatgpt?.signed_in
        ? { ready: true, text: `Signed in as ${info.chatgpt.label || "your ChatGPT account"}` }
        : { ready: false, text: "Sign in with your ChatGPT account" };
    case "optional-key":
      return { ready: true, text: p.key && p.key !== "missing" ? `Key ${KEY_WORDS[p.key] || p.key}` : "No key needed" };
    case "cloud":
      return p.key !== "missing" ? { ready: true, text: `Key ${KEY_WORDS[p.key || ""] || p.key}` } : { ready: true, text: "Uses your cloud sign-in" };
    default:
      return p.key && p.key !== "missing" ? { ready: true, text: `Key ${KEY_WORDS[p.key] || p.key}` } : { ready: false, text: `Needs a key (${p.key_env})` };
  }
}

export const providerName = (p?: ProviderInfo) => (p ? p.label || p.name : "");

// The models a provider is known to have, for suggestions in a model field.
export function useModelList(provider: string) {
  const [list, setList] = useState<ModelList | null>(null);
  useEffect(() => {
    let live = true;
    setList(null);
    if (!provider) return;
    void invoke<ModelList>("provider_models", { provider, refresh: false })
      .then((l) => live && setList(l))
      .catch(() => live && setList({ provider, models: [] }));
    return () => {
      live = false;
    };
  }, [provider]);
  return list;
}

export function openProvider(name: string) {
  useProviderPage.setState({ provider: name, adding: false, form: null });
  useApp.setState({ settings: "providers" });
}

export function ModelPane() {
  const info = useApp((s) => s.info);
  const { register, watch } = useFormContext<Form>();
  const provider = watch("provider");
  const model = watch("model");
  const list = useModelList(provider);
  const [more, setMore] = useState(() => !!(watch("api_base") || watch("api_key_env")));
  if (!info) return null;
  const p = info.providers.find((x) => x.name === provider);
  const status = p ? providerStatus(p, info) : null;
  const shown = model.trim() || p?.default_model || "";
  // Only the providers added under Providers are offered (and the one in use, if it isn't one of them).
  const sorted = info.providers.filter((x) => x.listed || x.name === provider).sort((a, b) => providerName(a).localeCompare(providerName(b)));
  const none = !info.providers.some((x) => x.listed);
  return (
    <div className="flex flex-col gap-6">
      {none ? (
        <NoProviders then="then pick the model new sessions start with" />
      ) : (
      <>
      <div className="flex items-center gap-4 rounded-md border border-border bg-side px-4 py-3.5">
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="text-[11px] font-semibold uppercase tracking-[.07em] text-text-3">New sessions start with</span>
          <span className="truncate text-[15px] font-semibold">
            {providerName(p) || provider || "no provider"} <span className="font-normal text-text-3">/</span>{" "}
            <span className="font-code text-[13.5px]">{shown || "pick a model"}</span>
          </span>
          {status && (
            <span className="flex items-center gap-1.5 text-[12.5px] text-text-2">
              <span className={cn("size-1.5 rounded-full", status.ready ? "bg-text" : "border border-text-3")} />
              {status.text}
            </span>
          )}
        </div>
        {p && (
          <Button variant={status?.ready ? "outline" : "primary"} onClick={() => openProvider(p.name)}>
            {status?.ready ? "Provider settings" : "Set up"}
            <ArrowRight />
          </Button>
        )}
      </div>

      <div className="grid grid-cols-2 gap-x-4 gap-y-4 max-sm:grid-cols-1">
        <Labelled label="Provider" htmlFor="m-provider">
          <FormSelect<Form>
            id="m-provider"
            name="provider"
            options={sorted.map((x) => ({ value: x.name, label: providerName(x), hint: !x.listed ? "Not added" : providerStatus(x, info).ready ? undefined : "Not set up yet" }))}
          />
        </Labelled>
        <Labelled label="Model" htmlFor="m-model">
          <input
            id="m-model"
            list="m-models"
            className="field font-code text-[12.5px] text-text"
            spellCheck={false}
            autoComplete="off"
            placeholder={p?.default_model ? `${p.default_model} (the provider's default)` : "model name"}
            {...register("model")}
          />
          <datalist id="m-models">
            {(list?.models || []).map((m) => (
              <option key={m.id} value={m.id}>
                {m.name && m.name !== m.id ? m.name : ""}
              </option>
            ))}
          </datalist>
        </Labelled>
      </div>
      <Help className="-mt-3">
        {list?.models.length
          ? `${list.models.length} models known for ${providerName(p)}: start typing to pick one. Their sizes and prices are under Providers.`
          : "Leave the model empty to use the provider's default."}{" "}
        The open session keeps its model; switch it with the picker beside Send.
      </Help>
      </>
      )}

      <div>
        <Setting label="Reasoning effort" htmlFor="m-effort">
          <FormSelect<Form> id="m-effort" name="reasoning_effort" className="max-w-[280px]" options={EFFORTS_LONG} />
          <Help>For models that reason before they answer. Higher costs more and takes longer.</Help>
        </Setting>
        <Setting label="Stop at cost" htmlFor="m-cost">
          <div className="flex max-w-[280px] items-center gap-2">
            <span className="text-text-3">$</span>
            <input id="m-cost" className="field flex-1 text-text" type="number" min="0" step="0.5" placeholder="No limit" {...register("max_cost")} />
          </div>
          <Help>A session stops before it spends more than this, in US dollars, where the model's prices are known.</Help>
        </Setting>
      </div>

      <div className="flex flex-col gap-3">
        <button type="button" aria-expanded={more} onClick={() => setMore(!more)} className="flex items-center gap-1.5 self-start text-[13px] font-semibold text-text-2 hover:text-text">
          <ChevronRight className={cn("size-4 transition-transform", more && "rotate-90")} />
          Address and key variable
        </button>
        {more && (
          <div className="grid grid-cols-2 gap-x-4 gap-y-4 max-sm:grid-cols-1">
            <Labelled label="API base URL" htmlFor="m-base">
              <input id="m-base" className="field font-code text-[12.5px] text-text" placeholder={p?.api_base || "the provider's own"} spellCheck={false} {...register("api_base")} />
            </Labelled>
            <Labelled label="Key variable" htmlFor="m-env">
              <input id="m-env" className="field font-code text-[12.5px] text-text" placeholder={p?.key_env || "the provider's own"} spellCheck={false} {...register("api_key_env")} />
            </Labelled>
            <Help className="col-span-2 max-sm:col-span-1">
              For a server of your own that speaks the provider's API, such as a proxy or a model on another computer. Leave both empty to use the provider's.
            </Help>
          </div>
        )}
      </div>
    </div>
  );
}

function Labelled({ label, htmlFor, children }: { label: string; htmlFor: string; children: React.ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-1.5">
      <label htmlFor={htmlFor} className="text-[13px] font-semibold">
        {label}
      </label>
      {children}
    </div>
  );
}
