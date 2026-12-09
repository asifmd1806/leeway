// Settings > Providers: every provider Leeway knows, its address and key, and its models with what is known of each
// (context size, prices, abilities). Lists come from the provider's own API through `provider_models`, cached a day;
// details its API doesn't give come from Leeway's notes or config.json. A model can be picked for new sessions or for
// one of the three tiers subagents run on. Picks are form fields, saved with the dialog's Save; a key is saved at once.
import { ChevronDown, ChevronRight, RefreshCw, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { useFormContext } from "react-hook-form";
import { Facts } from "@/components/side/Workbench";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { ago } from "@/lib/format";
import { invoke } from "@/lib/transport";
import type { AppInfo, ModelDetail, ModelList, ProviderInfo, TierName } from "@/lib/types";
import { saveSettings, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { TIERS, type Form } from "./form";
import { Help, PaneHead } from "./parts";

const KEY_WORDS: Record<string, string> = { saved: "saved in the app", environment: "from the environment", missing: "not set" };

function size(n?: number) {
  if (n == null) return "";
  if (n >= 1e6) return `${+(n / 1e6).toFixed(2)}M`;
  if (n >= 1000) return `${Math.round(n / 1000)}k`;
  return String(n);
}

function usd(n?: number) {
  if (n == null) return "";
  return `$${n >= 10 ? n.toFixed(0) : n >= 0.1 ? n.toFixed(2) : n.toFixed(3)}`;
}

// Whether a provider can be used as things stand: its key is set, or it needs none of its own.
function ready(p: ProviderInfo, info: AppInfo) {
  if (p.auth === "account") return !!info.chatgpt?.signed_in;
  if (p.auth === "optional-key") return true;
  return p.key !== "missing";
}

function signIn(p: ProviderInfo, info: AppInfo) {
  switch (p.auth) {
    case "account":
      return info.chatgpt?.signed_in ? `ChatGPT account (${info.chatgpt.label || "signed in"})` : "ChatGPT account, not signed in (Model tab)";
    case "cloud":
      return `${p.key_env}: ${KEY_WORDS[p.key || "missing"]}, or the cloud's own sign-in`;
    case "optional-key":
      return `No key needed; ${p.key_env} is used if set`;
    default:
      return `${p.key_env}: ${KEY_WORDS[p.key || "missing"] || p.key}`;
  }
}

export function ProvidersPane() {
  const info = useApp((s) => s.info);
  const { watch, setValue } = useFormContext<Form>();
  const current = watch("provider");
  const [picked, setPicked] = useState<string>(current || info?.effective.provider || "");
  if (!info) return null;
  const provider = info.providers.find((p) => p.name === picked) || info.providers[0];

  const sorted = [...info.providers].sort((a, b) => Number(ready(b, info)) - Number(ready(a, info)) || (a.label || a.name).localeCompare(b.label || b.name));
  const tierValues = { fast: watch("tier_fast"), standard: watch("tier_standard"), deep: watch("tier_deep") } as Record<TierName, string>;
  const assign = (tier: TierName, value: string) => setValue(`tier_${tier}`, value, { shouldDirty: true });

  return (
    <div className="flex flex-col gap-3">
      <PaneHead>Subagent models</PaneHead>
      <Help>
        The main agent can hand a job to a subagent and say which tier it needs. Each tier runs on the model you pick here; an empty tier runs on the session's
        own model. Pick a model below, or type <code className="font-code text-[12px]">provider/model</code>.
      </Help>
      <div className="flex flex-col gap-1.5">
        {TIERS.map((t) => (
          <TierRow key={t.id} tier={t.id} label={t.label} help={t.help} info={info} />
        ))}
      </div>

      <PaneHead>Providers</PaneHead>
      <div className="grid grid-cols-[176px_1fr] gap-3 max-sm:grid-cols-1">
        <div role="listbox" aria-label="Providers" className="flex max-h-[420px] flex-col gap-px overflow-y-auto rounded-md border border-border p-1 max-sm:max-h-40">
          {sorted.map((p) => (
            <button
              key={p.name}
              type="button"
              role="option"
              aria-selected={p.name === provider?.name}
              onClick={() => setPicked(p.name)}
              className={cn(
                "flex items-center gap-2 rounded-sm px-2 py-1.5 text-left text-[12.5px] hover:bg-surface",
                p.name === provider?.name && "bg-surface-2 font-semibold",
              )}
            >
              <span
                className={cn("size-1.5 shrink-0 rounded-full", ready(p, info) ? "bg-text" : "border border-text-3")}
                title={ready(p, info) ? "Ready to use" : "Needs a key or sign-in"}
              />
              <span className="min-w-0 flex-1 truncate">{p.label || p.name}</span>
            </button>
          ))}
        </div>
        {provider && (
          <ProviderDetail
            key={provider.name}
            p={provider}
            info={info}
            tiers={tierValues}
            onUse={(model) => {
              setValue("provider", provider.name, { shouldDirty: true });
              setValue("model", model, { shouldDirty: true });
              toast(`New sessions will use ${provider.name}/${model} once you save.`);
            }}
            onTier={(tier, model) => assign(tier, `${provider.name}/${model}`)}
          />
        )}
      </div>
    </div>
  );
}

function TierRow({ tier, label, help, info }: { tier: TierName; label: string; help: string; info: AppInfo }) {
  const { register, watch, setValue } = useFormContext<Form>();
  const value = watch(`tier_${tier}`);
  const fallback = info.tiers?.find((t) => t.tier === tier && !t.assigned);
  const session = fallback ? `${fallback.provider}/${fallback.model}` : `${info.effective.provider}/${info.effective.model || ""}`;
  return (
    <div className="grid grid-cols-[120px_1fr_auto_auto] items-center gap-2 max-sm:grid-cols-[1fr_auto_auto]">
      <div className="flex flex-col max-sm:col-span-3">
        <span className="text-[12.5px] font-semibold">{label}</span>
        <span className="text-[11.5px] leading-snug text-text-3">{help}</span>
      </div>
      <input className="field font-code text-[12px] text-text" spellCheck={false} placeholder={`session's model (${session})`} aria-label={`${label} model`} {...register(`tier_${tier}`)} />
      <select className="field text-[12.5px] text-text" aria-label={`${label} reasoning effort`} title="Reasoning effort for this tier" {...register(`tier_${tier}_effort`)}>
        <option value="">effort: model default</option>
        <option value="low">effort: low</option>
        <option value="medium">effort: medium</option>
        <option value="high">effort: high</option>
      </select>
      <Button
        size="icon"
        variant="ghost"
        aria-label={`Clear ${label}`}
        title="Clear"
        disabled={!value}
        onClick={() => {
          setValue(`tier_${tier}`, "", { shouldDirty: true });
          setValue(`tier_${tier}_effort`, "", { shouldDirty: true });
        }}
      >
        <X />
      </Button>
    </div>
  );
}

function ProviderDetail({
  p,
  info,
  tiers,
  onUse,
  onTier,
}: {
  p: ProviderInfo;
  info: AppInfo;
  tiers: Record<TierName, string>;
  onUse: (model: string) => void;
  onTier: (tier: TierName, model: string) => void;
}) {
  const [list, setList] = useState<ModelList | null>(null);
  const [loading, setLoading] = useState(false);
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState<string | null>(null);
  const [key, setKey] = useState("");
  const live = useRef(true);

  const load = async (refresh: boolean) => {
    setLoading(true);
    try {
      const l = await invoke<ModelList>("provider_models", { provider: p.name, refresh });
      if (live.current) setList(l);
    } catch (e) {
      if (live.current) setList({ provider: p.name, models: [], error: String(e) });
    } finally {
      if (live.current) setLoading(false);
    }
  };

  useEffect(() => {
    live.current = true;
    void load(false);
    return () => {
      live.current = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.name]);

  const saveKey = async () => {
    if (!p.key_env || !key.trim()) return;
    try {
      await saveSettings(info.settings, { [p.key_env]: key.trim() });
      setKey("");
      toast(`Saved the key for ${p.label || p.name}.`);
      if (p.lists_models) void load(true);
    } catch (e) {
      toast(String(e), 8000);
    }
  };

  const models = useMemo(() => {
    const q = query.trim().toLowerCase();
    const all = list?.models || [];
    return q ? all.filter((m) => m.id.toLowerCase().includes(q) || (m.name || "").toLowerCase().includes(q)) : all;
  }, [list, query]);

  const tierOf = (id: string) => TIERS.filter((t) => tiers[t.id] === `${p.name}/${id}`).map((t) => t.label);
  const wantsKey = p.auth === "key" || p.auth === "cloud" || p.auth === "optional-key";

  return (
    <div className="flex min-w-0 flex-col gap-2.5">
      <div className="flex flex-wrap items-baseline gap-2">
        <strong className="text-[14px]">{p.label || p.name}</strong>
        <code className="font-code text-[11.5px] text-text-3">{p.name}</code>
        {p.custom && <Tag>config.json</Tag>}
      </div>
      <Facts
        rows={[
          ["Address", p.api_base ? <code className="font-code text-[11.5px]">{p.api_base}</code> : null],
          ["Sign-in", signIn(p, info)],
          ["Default model", p.default_model || "none: pick one below"],
          ["Note", p.note],
        ]}
      />
      {wantsKey && p.key_env && (
        <div className="flex items-center gap-2">
          <input
            className="field min-w-0 flex-1 text-text"
            type="password"
            autoComplete="off"
            aria-label={`API key for ${p.label || p.name}`}
            placeholder={p.key === "missing" ? `Paste a key for ${p.key_env}` : `Replace the key in ${p.key_env}`}
            value={key}
            onChange={(e) => setKey(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                void saveKey();
              }
            }}
          />
          <Button size="sm" disabled={!key.trim()} onClick={() => void saveKey()}>
            Save key
          </Button>
        </div>
      )}

      <div className="mt-1 flex items-center gap-2">
        <span className="flex-1 text-[12px] text-text-2">
          {!list
            ? "Loading models…"
            : `${list.models.length} ${list.models.length === 1 ? "model" : "models"}, ` +
              (list.fetched_at ? `list from ${p.label || p.name} ${ago(list.fetched_at)}` : p.lists_models ? "not fetched yet" : "built-in list (its API doesn't list models)")}
        </span>
        {p.lists_models && (
          <Button size="sm" variant="ghost" disabled={loading} onClick={() => void load(true)} title="Fetch the list again">
            <RefreshCw className={cn(loading && "animate-spin")} />
            Refresh
          </Button>
        )}
      </div>
      {list?.error && <p className="m-0 rounded-sm border border-border-strong px-2.5 py-1.5 text-[12px] text-text-2">Couldn't fetch the list: {list.error}</p>}
      {(list?.models.length || 0) > 8 && (
        <input className="field text-text" placeholder="Filter models" aria-label="Filter models" value={query} onChange={(e) => setQuery(e.target.value)} spellCheck={false} />
      )}
      <div className="flex max-h-[360px] flex-col overflow-y-auto rounded-md border border-border">
        <div className="sticky top-0 grid grid-cols-[1fr_64px_64px_88px] gap-2 border-b border-border bg-bg px-2.5 py-1.5 text-[11px] font-semibold uppercase tracking-[.06em] text-text-3 max-sm:grid-cols-[1fr_64px]">
          <span>Model</span>
          <span className="text-right">Context</span>
          <span className="text-right max-sm:hidden">Output</span>
          <span className="text-right max-sm:hidden" title="USD per million tokens, input / output">$ in / out</span>
        </div>
        {models.map((m) => (
          <ModelRow
            key={m.id}
            m={m}
            open={open === m.id}
            tiers={tierOf(m.id)}
            current={info.effective.provider === p.name && info.effective.model === m.id}
            onToggle={() => setOpen(open === m.id ? null : m.id)}
            onUse={() => onUse(m.id)}
            onTier={(t) => onTier(t, m.id)}
          />
        ))}
        {list && !models.length && <p className="m-0 px-2.5 py-3 text-[12.5px] text-text-3">{query ? "No model matches." : "No models known yet."}</p>}
      </div>
    </div>
  );
}

function ModelRow({
  m,
  open,
  tiers,
  current,
  onToggle,
  onUse,
  onTier,
}: {
  m: ModelDetail;
  open: boolean;
  tiers: string[];
  current: boolean;
  onToggle: () => void;
  onUse: () => void;
  onTier: (t: TierName) => void;
}) {
  const price = m.price_per_million;
  const yes = (b?: boolean) => (b == null ? "unknown" : b ? "yes" : "no");
  return (
    <div className="border-b border-border last:border-b-0">
      <button
        type="button"
        aria-expanded={open}
        onClick={onToggle}
        className="grid w-full grid-cols-[1fr_64px_64px_88px] items-center gap-2 px-2.5 py-1.5 text-left text-[12.5px] hover:bg-surface max-sm:grid-cols-[1fr_64px]"
      >
        <span className="flex min-w-0 items-center gap-1.5">
          {open ? <ChevronDown className="size-3.5 shrink-0 text-text-3" /> : <ChevronRight className="size-3.5 shrink-0 text-text-3" />}
          <span className="truncate font-code text-[12px]" title={m.id}>
            {m.id}
          </span>
          {current && <Tag>new sessions</Tag>}
          {tiers.map((t) => (
            <Tag key={t}>{t}</Tag>
          ))}
        </span>
        <span className="text-right tabular-nums text-text-2">{size(m.context_window) || "–"}</span>
        <span className="text-right tabular-nums text-text-2 max-sm:hidden">{size(m.max_output_tokens) || "–"}</span>
        <span className="text-right tabular-nums text-text-2 max-sm:hidden">{price ? `${usd(price.input)} / ${usd(price.output)}` : "–"}</span>
      </button>
      {open && (
        <div className="flex flex-col gap-2 bg-surface px-3 pb-3 pt-1.5">
          {m.description && <p className="m-0 text-[12px] leading-snug text-text-2">{m.description}</p>}
          <Facts
            rows={[
              ["Name", m.name],
              ["Context window", m.context_window != null ? `${m.context_window.toLocaleString()} tokens` : "unknown"],
              ["Max output", m.max_output_tokens != null ? `${m.max_output_tokens.toLocaleString()} tokens` : "unknown"],
              [
                "Price per 1M tokens",
                price
                  ? `${usd(price.input)} in, ${usd(price.output)} out` +
                    (price.cached_input != null ? `, ${usd(price.cached_input)} cached in` : "") +
                    (price.cache_write != null ? `, ${usd(price.cache_write)} cache write` : "")
                  : "unknown",
              ],
              ["Long prompts", price?.long ? `above ${size(price.long.above_tokens)} input: ${usd(price.long.input)} in, ${usd(price.long.output)} out` : null],
              ["Reasons", yes(m.reasoning)],
              ["Calls tools", yes(m.tools)],
              ["Reads images", yes(m.vision)],
              ["Details from", m.sources?.join(", ")],
            ]}
          />
          <div className="flex flex-wrap gap-1.5">
            <Button size="sm" onClick={onUse}>
              Use for new sessions
            </Button>
            {TIERS.map((t) => (
              <Button key={t.id} size="sm" variant="ghost" onClick={() => onTier(t.id)} title={`Run ${t.label.toLowerCase()} subagents on this model`}>
                Set as {t.label}
              </Button>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
