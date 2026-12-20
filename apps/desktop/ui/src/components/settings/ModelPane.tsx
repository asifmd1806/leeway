// Settings > Default model: the one model every new chat and thread starts on, picked from the models in the picker,
// and its reasoning effort. Keys, sign-ins and which models are in the picker live with each provider, under Providers.
import { useEffect, useState } from "react";
import { useFormContext } from "react-hook-form";
import { invoke } from "@/lib/transport";
import type { AppInfo, ModelList, ProviderInfo } from "@/lib/types";
import { useApp } from "@/store/app";
import type { Form } from "./form";
import { NoProviders, Setting } from "./parts";
import { useProviderPage } from "./sections";
import { FormSelect, Select } from "@/components/ui/select";
import { effortOptions, fitEffort, levelsOf } from "./efforts";

const KEY_WORDS: Record<string, string> = {
  saved: "saved in Leeway",
  environment: "taken from the environment",
  missing: "not set",
};

// Whether a provider can be used as things stand, and the words for it.
export function providerStatus(p: ProviderInfo, info: AppInfo): { ready: boolean; text: string } {
  if (p.key_command) return { ready: true, text: "Key from a command" };
  switch (p.auth) {
    case "account":
      return info.chatgpt?.signed_in
        ? { ready: true, text: `Signed in as ${info.chatgpt.label || "your ChatGPT account"}` }
        : { ready: false, text: "Sign in with your ChatGPT account" };
    case "optional-key":
      return { ready: true, text: p.key && p.key !== "missing" ? `Key ${KEY_WORDS[p.key] || p.key}` : "No key needed" };
    case "cloud":
      return p.key !== "missing"
        ? { ready: true, text: `Key ${KEY_WORDS[p.key || ""] || p.key}` }
        : { ready: true, text: "Uses your cloud sign-in" };
    default:
      return p.key && p.key !== "missing"
        ? { ready: true, text: `Key ${KEY_WORDS[p.key] || p.key}` }
        : { ready: false, text: `Needs a key (${p.key_env})` };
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

// The models a session can start on: the ones each added provider offers in the picker, as "provider/model".
export function pickerChoices(info: AppInfo): { value: string; label: string; hint?: string }[] {
  const out: { value: string; label: string; hint?: string }[] = [];
  for (const p of info.providers
    .filter((x) => x.listed)
    .sort((a, b) => providerName(a).localeCompare(providerName(b)))) {
    const ids = p.picker ?? (p.default_model ? [p.default_model] : []);
    for (const id of ids) {
      const own = p.own_models?.find((m) => m.id === id);
      out.push({ value: `${p.name}/${id}`, label: own?.name || id, hint: providerName(p) });
    }
  }
  return out;
}

// Settings > Default model: one model, from the models in the picker across every added provider, that every new
// chat and thread starts on (each chat can still switch with the picker beside Send), and its reasoning effort.
export function ModelPane() {
  const info = useApp((s) => s.info);
  const { watch, setValue } = useFormContext<Form>();
  const provider = watch("provider");
  const model = watch("model");
  const effort = watch("reasoning_effort");
  const p = info?.providers.find((x) => x.name === provider);
  // With the model left empty a session starts with the provider's default, else the first model ticked for its picker.
  const fallback =
    (provider === info?.effective?.provider && info?.effective?.model) || p?.default_model || p?.picker?.[0] || "";
  const shown = model.trim() || fallback;
  const list = useModelList(provider);
  // The effort levels the model takes; a level picked for another model moves to its nearest one.
  const levels = levelsOf(list, shown);
  const fitted = levels?.length ? fitEffort(levels, effort) : effort;
  useEffect(() => {
    if (fitted !== effort) setValue("reasoning_effort", fitted, { shouldDirty: true });
  }, [fitted, effort, setValue]);
  if (!info) return null;
  if (!info.providers.some((x) => x.listed)) return <NoProviders then="then pick the model new sessions start with" />;
  const value = provider && shown ? `${provider}/${shown}` : "";
  const options = pickerChoices(info);
  // A model set before (by hand, or from a provider no longer added) stays choosable rather than vanishing.
  if (value && !options.some((o) => o.value === value))
    options.unshift({ value, label: shown, hint: providerName(p) || provider });
  const pick = (v: string) => {
    const [prov, ...rest] = v.split("/");
    if (prov !== provider) {
      // An address or key variable set for one provider means nothing to another.
      setValue("api_base", "", { shouldDirty: true });
      setValue("api_key_env", "", { shouldDirty: true });
    }
    setValue("provider", prov, { shouldDirty: true });
    setValue("model", rest.join("/"), { shouldDirty: true });
  };
  return (
    <div className="flex flex-col">
      <Setting label="Default model" htmlFor="m-model">
        <Select
          id="m-model"
          value={value}
          onChange={pick}
          options={options}
          placeholder="Pick a model"
          className="max-w-[420px]"
        />
      </Setting>
      {!!levels?.length && (
        <Setting label="Reasoning effort" htmlFor="m-effort">
          <FormSelect<Form>
            id="m-effort"
            name="reasoning_effort"
            className="max-w-[420px]"
            options={effortOptions(levels)}
          />
        </Setting>
      )}
    </div>
  );
}
