// Settings > Providers: the list of providers the person added, the keys saved for them, and Add provider.
import { ChevronRight, Globe, Plus, Search } from "lucide-react";
import { useState } from "react";
import { useFormContext } from "react-hook-form";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import type { AppInfo, ProviderInfo, SecretsStatus } from "@/lib/types";
import { chooseKeyStore } from "@/store/app";
import { toast } from "@/store/toast";
import type { Form } from "./form";
import { providerName } from "./ModelPane";
import { Help, NoProviders } from "./parts";
import { resetProviderPage, useProviderPage } from "./sections";
import { host, signInText, shortStatus, pickerOf, BackLink, Dot } from "./providerParts";
import { SettingsFormFooter } from "./formParts";

export function ProviderList({ info }: { info: AppInfo }) {
  const { watch } = useFormContext<Form>();
  const current = watch("provider");
  const [tag, setTag] = useState("");
  const all = info.providers.filter((p) => p.listed);
  const listed = all
    .filter((p) => !tag || p.tags?.includes(tag))
    .sort(
      (a, b) =>
        Number(b.name === current) - Number(a.name === current) || providerName(a).localeCompare(providerName(b)),
    );
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-2">
        <h3 className="m-0 flex flex-1 items-baseline gap-2 text-[13px] font-semibold">
          Your providers
          <span className="font-normal text-text-3">{listed.length}</span>
        </h3>
        {listed.length > 0 && (
          <Button size="sm" variant="primary" onClick={() => useProviderPage.setState({ adding: true })}>
            <Plus />
            Add provider
          </Button>
        )}
      </div>
      {all.length > 1 && <TagFilter providers={all} tag={tag} setTag={setTag} />}
      {listed.length ? (
        <div className="flex flex-col overflow-hidden rounded-md border border-border">
          {listed.map((p) => (
            <ProviderRow key={p.name} p={p} info={info} current={p.name === current} />
          ))}
        </div>
      ) : all.length ? (
        <p className="m-0 text-[12.5px] text-text-3">No provider has that tag.</p>
      ) : (
        <NoProviders then="like OpenAI, Anthropic or your company's own endpoint" />
      )}
      {info.secrets && <SavedKeys st={info.secrets} />}
    </div>
  );
}

// Chips that narrow a list of providers to those with one tag: what they make, or Local or Hosted.
function TagFilter({
  providers,
  tag,
  setTag,
}: {
  providers: ProviderInfo[];
  tag: string;
  setTag: (t: string) => void;
}) {
  const order = ["Chat", "Speech to text", "Video to text", "Speech", "Images", "Video", "Sound", "Local", "Hosted"];
  const tags = order.filter((t) => providers.some((p) => p.tags?.includes(t)));
  if (tags.length < 2) return null;
  const chip = (t: string, label: string) => (
    <button
      key={t || "all"}
      type="button"
      aria-pressed={tag === t}
      onClick={() => setTag(tag === t ? "" : t)}
      className={cn(
        "rounded-full border px-2.5 py-[3px] text-[12px]",
        tag === t ? "border-accent bg-accent text-accent-text" : "border-border text-text-2 hover:bg-surface",
      )}
    >
      {label}
    </button>
  );
  return (
    <div className="flex flex-wrap gap-1.5" role="group" aria-label="Show providers that make">
      {chip("", "All")}
      {tags.map((t) => chip(t, t))}
    </div>
  );
}

// Where saved keys and sign-ins are kept (they are encrypted; the key that opens them lives here).
export const KEY_PLACE: Record<string, string> = {
  passphrase: "Encrypted with a passphrase",
  file: "Key file in Leeway's folder",
  environment: "LEEWAY_VAULT_KEY",
};

export function SavedKeys({ st }: { st: SecretsStatus }) {
  const [busy, setBusy] = useState(false);
  const where = st.mode
    ? st.mode === "keychain"
      ? st.keychain_name.replace(/^the s/, "S")
      : KEY_PLACE[st.mode] || st.mode
    : null;
  const choose = !st.mode && !st.keychain;
  const pick = async (mode: "keychain" | "file") => {
    setBusy(true);
    try {
      await chooseKeyStore(mode);
    } catch (e) {
      toast(String(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="mt-2 flex flex-col gap-2 rounded-md border border-border px-4 py-3">
      <div className="flex items-center gap-3">
        <span className="flex-1 font-semibold">Saved keys</span>
        <span className="text-text-2">
          {where ?? (st.keychain ? st.keychain_name.replace(/^the s/, "S") : "Not set up")}
        </span>
      </div>
      {st.problem && !choose && <span className="text-[12.5px] text-text-2">{st.problem}</span>}
      {choose && (
        <div className="flex items-center gap-3">
          <span className="flex-1 text-[12.5px] text-text-2">No keychain on this computer</span>
          <Button size="sm" disabled={busy} onClick={() => void pick("file")}>
            Use a key file
          </Button>
        </div>
      )}
    </div>
  );
}

export function ProviderRow({ p, info, current }: { p: ProviderInfo; info: AppInfo; current: boolean }) {
  const st = shortStatus(p, info);
  const picked = pickerOf(p).length;
  const models = p.media_only
    ? p.model_count
      ? `${p.model_count} media models`
      : "Media models"
    : p.lists_models && !p.discover
      ? `${picked} of ${p.own_models?.length || 0} in the picker`
      : p.model_count
        ? `${picked} of ${p.model_count} in the picker`
        : `${picked} in the picker`;
  return (
    <button
      type="button"
      onClick={() => useProviderPage.setState({ provider: p.name })}
      className="grid grid-cols-[minmax(0,1.25fr)_minmax(0,1fr)_minmax(0,1fr)_minmax(0,.9fr)_16px] items-center gap-4 border-b border-border bg-bg px-4 py-3 text-left last:border-b-0 hover:bg-surface max-sm:grid-cols-[1fr_16px]"
    >
      <span className="flex min-w-0 flex-col gap-0.5">
        <span className="truncate text-[13.5px] font-semibold" title={providerName(p)}>
          {providerName(p)}
        </span>
        <span className="flex min-w-0 items-center gap-2">
          <code className="truncate font-code text-[11.5px] text-text-3">{p.name}</code>
          {current && <Tag>Default</Tag>}
          {p.custom && <Tag>Custom</Tag>}
        </span>
        {!!p.tags?.length && <span className="text-[11.5px] leading-snug text-text-3">{p.tags.join(" · ")}</span>}
      </span>
      <code
        className="truncate font-code text-[12px] text-text-2 [font-variant-ligatures:none] max-sm:hidden"
        title={p.api_base || undefined}
      >
        {host(p.api_base) || "from your cloud settings"}
      </code>
      <span className="flex min-w-0 items-center gap-1.5 text-[12.5px] text-text-2 max-sm:hidden">
        <Dot on={st.ready} />
        <span className="truncate">{st.text}</span>
      </span>
      <span className="truncate text-[12.5px] text-text-2 max-sm:hidden">{models}</span>
      <ChevronRight className="size-4 text-text-3" />
    </button>
  );
}

// ---- adding one -----------------------------------------------------------------------------------------------------

export function AddProvider({ info }: { info: AppInfo }) {
  const [query, setQuery] = useState("");
  const [tag, setTag] = useState("");
  // openai-chat with no address of its own is what a custom endpoint makes, so it isn't offered twice.
  const known = info.providers.filter((p) => !p.custom && !p.listed && p.name !== "openai-chat");
  const added = info.providers.filter((p) => !p.custom && p.listed);
  const q = query.trim().toLowerCase();
  const shown = known
    .filter((p) => !q || `${providerName(p)} ${p.name} ${signInText(p)}`.toLowerCase().includes(q))
    .filter((p) => !tag || p.tags?.includes(tag))
    .sort((a, b) => providerName(a).localeCompare(providerName(b)));
  const pick = (name: string | null) => useProviderPage.setState({ adding: false, form: { name } });
  const names = added.map(providerName);
  return (
    <div className="flex flex-col gap-4">
      <BackLink onClick={resetProviderPage}>All providers</BackLink>
      <div className="flex items-center gap-3">
        <h3 className="m-0 flex-1 text-[17px] font-semibold">Add a provider</h3>
        <label className="relative w-[240px] max-sm:w-[160px]">
          <Search className="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-text-3" />
          <input
            type="search"
            className="field w-full py-[6px] pl-8 text-[12.5px] text-text"
            placeholder="Search services"
            aria-label="Search services"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            spellCheck={false}
          />
        </label>
      </div>
      <button
        type="button"
        onClick={() => pick(null)}
        className="flex items-center gap-3.5 rounded-md border border-border-strong bg-bg px-4 py-3.5 text-left hover:bg-surface"
      >
        <span className="grid size-9 shrink-0 place-items-center rounded-sm border border-border bg-surface">
          <Globe className="size-[18px]" />
        </span>
        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="text-[13.5px] font-semibold">Custom endpoint</span>
          <span className="text-[12.5px] text-text-2">
            Any address that speaks the OpenAI or Anthropic API: a company gateway, LiteLLM, vLLM, Portkey or a model
            you host.
          </span>
        </span>
        <ChevronRight className="size-4 shrink-0 text-text-3" />
      </button>
      <section className="flex flex-col gap-2">
        <h4 className="m-0 flex items-baseline gap-2 text-[13px] font-semibold">
          Known services <span className="font-normal text-text-3">{shown.length}</span>
        </h4>
        <TagFilter providers={known} tag={tag} setTag={setTag} />
        {shown.length ? (
          <div className="grid grid-cols-3 gap-2.5 max-[900px]:grid-cols-2">
            {shown.map((p) => (
              <button
                key={p.name}
                type="button"
                onClick={() => pick(p.name)}
                title={providerName(p)}
                className="flex min-w-0 flex-col gap-0.5 overflow-hidden rounded-md border border-border bg-bg px-3.5 py-3 text-left hover:border-border-strong hover:bg-surface"
              >
                <span className="truncate text-[13px] font-semibold">{providerName(p)}</span>
                <span className="truncate text-[12px] text-text-2">{signInText(p)}</span>
                {!!p.tags?.length && (
                  <span className="text-[11.5px] leading-snug text-text-3">{p.tags.join(" · ")}</span>
                )}
              </button>
            ))}
          </div>
        ) : (
          <p className="m-0 text-[12.5px] text-text-3">
            {q || tag ? "No service matches. A custom endpoint takes any address." : "Every known service is added."}
          </p>
        )}
        <Help>
          Each one opens the same form with its address filled in. You can change the address, for example to go through
          your company's proxy.
        </Help>
      </section>
      <SettingsFormFooter>
        <span className="min-w-0 flex-1 truncate text-[12.5px] text-text-3">
          {names.length
            ? `${names.length > 1 ? `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]} are` : `${names[0]} is`} already added.`
            : "Pick a service, or a custom endpoint."}
        </span>
        <Button onClick={resetProviderPage}>Cancel</Button>
      </SettingsFormFooter>
    </div>
  );
}

// ---- the form that adds or changes one ------------------------------------------------------------------------------
