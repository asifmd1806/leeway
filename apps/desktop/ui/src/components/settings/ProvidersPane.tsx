// Settings > Providers: every provider Leeway knows, ready ones first. Open one for its page: how it signs in (key or
// account) and its models with what is known of each (context size, prices, abilities). Lists come from the provider's
// own API through `provider_models`, cached a day; details its API doesn't give come from Leeway's notes or
// config.json. A model can be made the default for new sessions or given to a subagent tier; those are form fields,
// saved with Save. Keys and sign-ins are saved at once.
import { ArrowLeft, Brain, ChevronDown, ChevronRight, Eye, RefreshCw, Wrench } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useFormContext } from "react-hook-form";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { ago } from "@/lib/format";
import { invoke, WEB } from "@/lib/transport";
import type { AppInfo, ModelDetail, ModelList, ProviderInfo, TierName } from "@/lib/types";
import { saveSettings, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { TIERS, type Form } from "./form";
import { providerName, providerStatus } from "./ModelPane";
import { Help } from "./parts";
import { useProviderPage } from "./sections";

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

async function chatgptSignIn() {
  try {
    const url = await invoke<string | null>("chatgpt_login");
    const info = useApp.getState().info;
    if (info) useApp.setState({ info: { ...info, chatgpt: { ...(info.chatgpt || {}), signing_in: true } } });
    if (url && WEB) toast("If no browser tab opened, check the terminal where leeway serve runs.", 8000);
  } catch (e) {
    toast(String(e), 8000);
  }
}

async function chatgptSignOut() {
  try {
    const a = await invoke<Record<string, unknown>>("chatgpt_logout");
    const info = useApp.getState().info;
    if (info) useApp.setState({ info: { ...info, chatgpt: a } });
    toast("Signed out of ChatGPT.");
  } catch (e) {
    toast(String(e), 8000);
  }
}

export function ProvidersPane() {
  const info = useApp((s) => s.info);
  const open = useProviderPage((s) => s.provider);
  if (!info) return null;
  const p = open ? info.providers.find((x) => x.name === open) : null;
  return p ? <ProviderPage key={p.name} p={p} info={info} /> : <ProviderList info={info} />;
}

// ---- the list -------------------------------------------------------------------------------------------------------

function ProviderList({ info }: { info: AppInfo }) {
  const { watch } = useFormContext<Form>();
  const current = watch("provider");
  const byName = (a: ProviderInfo, b: ProviderInfo) => providerName(a).localeCompare(providerName(b));
  const ready = info.providers.filter((p) => providerStatus(p, info).ready).sort(byName);
  const rest = info.providers.filter((p) => !providerStatus(p, info).ready).sort(byName);
  return (
    <div className="flex flex-col gap-6">
      <ListGroup title="Ready to use" count={ready.length}>
        {ready.map((p) => (
          <ProviderRow key={p.name} p={p} info={info} current={p.name === current} />
        ))}
      </ListGroup>
      <ListGroup title="Not set up" count={rest.length}>
        {rest.map((p) => (
          <ProviderRow key={p.name} p={p} info={info} current={p.name === current} />
        ))}
      </ListGroup>
      <Help>
        Add your own under <code className="font-code text-[12px]">providers</code> in <code className="font-code text-[12px]">{info.home}/config.json</code>: any service
        that speaks the OpenAI or Anthropic API.
      </Help>
    </div>
  );
}

function ListGroup({ title, count, children }: { title: string; count: number; children: ReactNode }) {
  if (!count) return null;
  return (
    <section className="flex flex-col gap-2">
      <h3 className="m-0 flex items-baseline gap-2 text-[13px] font-semibold">
        {title}
        <span className="font-normal text-text-3">{count}</span>
      </h3>
      <div className="flex flex-col overflow-hidden rounded-md border border-border">{children}</div>
    </section>
  );
}

function ProviderRow({ p, info, current }: { p: ProviderInfo; info: AppInfo; current: boolean }) {
  const st = providerStatus(p, info);
  return (
    <button
      type="button"
      onClick={() => useProviderPage.setState({ provider: p.name })}
      className="grid grid-cols-[minmax(0,1.3fr)_minmax(0,1fr)_minmax(0,1fr)_16px] items-center gap-4 border-b border-border bg-bg px-4 py-3 text-left last:border-b-0 hover:bg-surface max-sm:grid-cols-[1fr_16px]"
    >
      <span className="flex min-w-0 flex-col gap-0.5">
        <span className="flex min-w-0 items-center gap-2">
          <span className="truncate text-[13.5px] font-semibold">{providerName(p)}</span>
          {current && <Tag>Default</Tag>}
          {p.custom && <Tag>config.json</Tag>}
        </span>
        <code className="truncate font-code text-[11.5px] text-text-3">{p.name}</code>
      </span>
      <span className="flex min-w-0 items-center gap-1.5 text-[12.5px] text-text-2 max-sm:hidden">
        <span className={cn("size-1.5 shrink-0 rounded-full", st.ready ? "bg-text" : "border border-text-3")} />
        <span className="truncate">{st.text}</span>
      </span>
      <span className="truncate font-code text-[12px] text-text-3 max-sm:hidden" title="Its default model">
        {p.default_model || "no default model"}
      </span>
      <ChevronRight className="size-4 text-text-3" />
    </button>
  );
}

// ---- one provider ---------------------------------------------------------------------------------------------------

function ProviderPage({ p, info }: { p: ProviderInfo; info: AppInfo }) {
  const { watch, setValue } = useFormContext<Form>();
  const [list, setList] = useState<ModelList | null>(null);
  const [loading, setLoading] = useState(false);
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState<string | null>(null);
  const live = useRef(true);
  const st = providerStatus(p, info);
  const defaultProvider = watch("provider");
  const defaultModel = watch("model").trim();
  const tiers = { fast: watch("tier_fast"), standard: watch("tier_standard"), deep: watch("tier_deep") } as Record<TierName, string>;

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

  const models = useMemo(() => {
    const q = query.trim().toLowerCase();
    const all = list?.models || [];
    return q ? all.filter((m) => m.id.toLowerCase().includes(q) || (m.name || "").toLowerCase().includes(q)) : all;
  }, [list, query]);

  const isDefault = (id: string) => defaultProvider === p.name && (defaultModel || p.default_model) === id;
  const tiersOf = (id: string) => TIERS.filter((t) => tiers[t.id] === `${p.name}/${id}`).map((t) => t.label);
  const useForNew = (id: string) => {
    setValue("provider", p.name, { shouldDirty: true });
    setValue("model", id, { shouldDirty: true });
    toast(`New sessions will start with ${p.name}/${id} once you save.`);
  };
  const useForTier = (tier: TierName, id: string) => {
    setValue(`tier_${tier}`, `${p.name}/${id}`, { shouldDirty: true });
    toast(`${TIERS.find((t) => t.id === tier)?.label} subagents will run on ${p.name}/${id} once you save.`);
  };

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-3">
        <Button variant="ghost" className="-ml-2 self-start py-[5px] pl-1.5 pr-[9px] text-text-3" onClick={() => useProviderPage.setState({ provider: null })}>
          <ArrowLeft />
          All providers
        </Button>
        <div className="flex flex-wrap items-center gap-2.5">
          <h3 className="m-0 text-[17px] font-semibold">{providerName(p)}</h3>
          <code className="font-code text-[12px] text-text-3">{p.name}</code>
          {defaultProvider === p.name && <Tag>Default</Tag>}
          {p.custom && <Tag>config.json</Tag>}
        </div>
        {p.note && <Help>{p.note}</Help>}
      </div>

      <section className="flex flex-col gap-2">
        <h4 className="m-0 text-[13px] font-semibold">Connection</h4>
        <div className="flex flex-col overflow-hidden rounded-md border border-border">
          <Line label="Status">
            <span className="flex items-center gap-1.5">
              <span className={cn("size-1.5 rounded-full", st.ready ? "bg-text" : "border border-text-3")} />
              {st.text}
            </span>
          </Line>
          <Line label="Address">{p.api_base ? <code className="font-code text-[12px]">{p.api_base}</code> : <span className="text-text-3">the provider's own</span>}</Line>
          {p.auth === "account" ? <AccountLine info={info} /> : p.key_env ? <KeyLine p={p} info={info} onSaved={() => p.lists_models && void load(true)} /> : null}
        </div>
      </section>

      <section className="flex flex-col gap-2">
        <div className="flex items-center gap-2">
          <h4 className="m-0 text-[13px] font-semibold">Models</h4>
          <span className="min-w-0 flex-1 truncate text-[12.5px] text-text-3">
            {!list
              ? "loading…"
              : `${list.models.length}, ` +
                (list.fetched_at ? `listed by ${providerName(p)} ${ago(list.fetched_at)}` : p.lists_models ? "not fetched yet" : "Leeway's own list (its API doesn't list models)")}
          </span>
          {(list?.models.length || 0) > 6 && (
            <input
              type="search"
              className="field w-[180px] shrink-0 py-[5px] text-[12.5px] text-text"
              placeholder="Filter models"
              aria-label="Filter models"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              spellCheck={false}
            />
          )}
          {p.lists_models && (
            <Button size="sm" variant="ghost" className="shrink-0" disabled={loading} onClick={() => void load(true)}>
              <RefreshCw className={cn(loading && "animate-spin")} />
              Refresh
            </Button>
          )}
        </div>
        {list?.error && <p className="m-0 rounded-sm border border-border-strong px-3 py-2 text-[12.5px] text-text-2">Couldn't fetch the list: {list.error}</p>}
        <div className="flex flex-col overflow-hidden rounded-md border border-border">
          <div className="grid grid-cols-[minmax(0,1fr)_72px_72px_112px_64px] gap-3 border-b border-border bg-side px-3.5 py-2 text-[11px] font-semibold uppercase tracking-[.06em] text-text-3 max-sm:grid-cols-[minmax(0,1fr)_64px]">
            <span>Model</span>
            <span className="text-right">Context</span>
            <span className="text-right max-sm:hidden">Output</span>
            <span className="text-right max-sm:hidden" title="US dollars per million tokens, input / output">Price / 1M</span>
            <span className="text-right max-sm:hidden">Can</span>
          </div>
          {models.map((m) => (
            <ModelRow
              key={m.id}
              m={m}
              open={open === m.id}
              isDefault={isDefault(m.id)}
              tiers={tiersOf(m.id)}
              onToggle={() => setOpen(open === m.id ? null : m.id)}
              onUse={() => useForNew(m.id)}
              onTier={(t) => useForTier(t, m.id)}
            />
          ))}
          {list && !models.length && <p className="m-0 px-3.5 py-3 text-[12.5px] text-text-3">{query ? "No model matches." : "No models known yet."}</p>}
        </div>
      </section>
    </div>
  );
}

function Line({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[120px_minmax(0,1fr)] items-center gap-3 border-b border-border px-4 py-2.5 text-[13px] last:border-b-0 max-sm:grid-cols-1 max-sm:gap-1">
      <span className="text-text-3">{label}</span>
      <div className="min-w-0">{children}</div>
    </div>
  );
}

function AccountLine({ info }: { info: AppInfo }) {
  const a = info.chatgpt || {};
  return (
    <Line label="Account">
      <div className="flex flex-wrap items-center gap-2.5">
        <span className="flex-1 text-text-2">
          {a.signing_in ? "Finish signing in in your browser…" : a.signed_in ? `Signed in as ${a.label}. Sessions use your ChatGPT plan.` : "Sessions use your ChatGPT plan once you sign in."}
        </span>
        {a.signed_in ? (
          <Button size="sm" variant="danger" onClick={() => void chatgptSignOut()}>
            Sign out
          </Button>
        ) : (
          <Button size="sm" variant="primary" disabled={!!a.signing_in} onClick={() => void chatgptSignIn()}>
            Sign in with ChatGPT
          </Button>
        )}
      </div>
    </Line>
  );
}

function KeyLine({ p, info, onSaved }: { p: ProviderInfo; info: AppInfo; onSaved: () => void }) {
  const [key, setKey] = useState("");
  const env = p.key_env!;
  const st = info.keys?.[env] || p.key || "missing";
  const save = async (value: string) => {
    try {
      await saveSettings(info.settings, { [env]: value });
      setKey("");
      toast(value ? `Saved the key for ${providerName(p)}.` : `Removed the saved key for ${providerName(p)}.`);
      if (value) onSaved();
    } catch (e) {
      toast(String(e), 8000);
    }
  };
  return (
    <Line label="API key">
      <div className="flex flex-col gap-1.5">
        <div className="flex items-center gap-2">
          <input
            className="field min-w-0 flex-1 text-text"
            type="password"
            autoComplete="off"
            aria-label={`API key for ${providerName(p)}`}
            placeholder={st === "missing" ? "Paste a key" : "Paste a new key to replace it"}
            value={key}
            onChange={(e) => setKey(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                if (key.trim()) void save(key.trim());
              }
            }}
          />
          <Button size="sm" variant={st === "missing" ? "primary" : "outline"} disabled={!key.trim()} onClick={() => void save(key.trim())}>
            Save key
          </Button>
          {st === "saved" && (
            <Button size="sm" variant="ghost" onClick={() => void save("")}>
              Remove
            </Button>
          )}
        </div>
        <span className="text-[12px] text-text-3">
          Kept in <code className="font-code text-[11.5px]">{env}</code>:{" "}
          {st === "saved" ? "saved in Leeway" : st === "environment" ? "set in the environment" : "not set"}
          {p.auth === "cloud" ? ". Without a key it uses your cloud sign-in." : p.auth === "optional-key" ? ". This provider works without one." : "."}
        </span>
      </div>
    </Line>
  );
}

const yes = (b?: boolean) => (b == null ? "unknown" : b ? "yes" : "no");

function Abilities({ m }: { m: ModelDetail }) {
  const items: [boolean | undefined, ReactNode, string][] = [
    [m.reasoning, <Brain key="r" />, "Reasons before it answers"],
    [m.tools, <Wrench key="t" />, "Calls tools"],
    [m.vision, <Eye key="v" />, "Reads images"],
  ];
  return (
    <span className="flex justify-end gap-1 [&_svg]:size-3.5">
      {items.map(([on, icon, label]) => (
        <Tip key={label} label={`${label}: ${yes(on)}`}>
          <span className={cn(on ? "text-text" : "text-text-3 opacity-35")}>{icon}</span>
        </Tip>
      ))}
    </span>
  );
}

function ModelRow({
  m,
  open,
  isDefault,
  tiers,
  onToggle,
  onUse,
  onTier,
}: {
  m: ModelDetail;
  open: boolean;
  isDefault: boolean;
  tiers: string[];
  onToggle: () => void;
  onUse: () => void;
  onTier: (t: TierName) => void;
}) {
  const price = m.price_per_million;
  return (
    <div className="border-b border-border bg-bg last:border-b-0">
      <button
        type="button"
        aria-expanded={open}
        onClick={onToggle}
        className="grid w-full grid-cols-[minmax(0,1fr)_72px_72px_112px_64px] items-center gap-3 px-3.5 py-2 text-left text-[12.5px] hover:bg-surface max-sm:grid-cols-[minmax(0,1fr)_64px]"
      >
        <span className="flex min-w-0 items-center gap-1.5">
          {open ? <ChevronDown className="size-3.5 shrink-0 text-text-3" /> : <ChevronRight className="size-3.5 shrink-0 text-text-3" />}
          <span className="truncate font-code text-[12.5px]" title={m.id}>
            {m.id}
          </span>
          {isDefault && <Tag>Default</Tag>}
          {tiers.map((t) => (
            <Tag key={t}>{t}</Tag>
          ))}
        </span>
        <span className="text-right tabular-nums text-text-2">{size(m.context_window) || "–"}</span>
        <span className="text-right tabular-nums text-text-2 max-sm:hidden">{size(m.max_output_tokens) || "–"}</span>
        <span className="text-right tabular-nums text-text-2 max-sm:hidden">{price ? `${usd(price.input)} / ${usd(price.output)}` : "–"}</span>
        <span className="max-sm:hidden">
          <Abilities m={m} />
        </span>
      </button>
      {open && (
        <div className="flex flex-col gap-3 border-t border-border bg-side px-4 pb-3.5 pt-3">
          {(m.name || m.description) && (
            <p className="m-0 text-[12.5px] leading-snug text-text-2">
              {m.name && m.name !== m.id && <strong className="text-text">{m.name}. </strong>}
              {m.description}
            </p>
          )}
          <dl className="m-0 grid grid-cols-[repeat(auto-fill,minmax(170px,1fr))] gap-x-4 gap-y-2 text-[12.5px]">
            <Fact k="Context window" v={m.context_window != null ? `${m.context_window.toLocaleString()} tokens` : "unknown"} />
            <Fact k="Longest reply" v={m.max_output_tokens != null ? `${m.max_output_tokens.toLocaleString()} tokens` : "unknown"} />
            <Fact k="Input / 1M tokens" v={price ? usd(price.input) : "unknown"} />
            <Fact k="Output / 1M tokens" v={price ? usd(price.output) : "unknown"} />
            {price?.cached_input != null && <Fact k="Cached input / 1M" v={usd(price.cached_input)} />}
            {price?.cache_write != null && <Fact k="Cache write / 1M" v={usd(price.cache_write)} />}
            {price?.long && <Fact k={`Above ${size(price.long.above_tokens)} input`} v={`${usd(price.long.input)} in, ${usd(price.long.output)} out`} />}
            <Fact k="Reasons" v={yes(m.reasoning)} />
            <Fact k="Calls tools" v={yes(m.tools)} />
            <Fact k="Reads images" v={yes(m.vision)} />
            {!!m.sources?.length && <Fact k="Details from" v={m.sources.join(", ")} />}
          </dl>
          <div className="flex flex-wrap items-center gap-1.5">
            <Button size="sm" variant={isDefault ? "outline" : "primary"} disabled={isDefault} onClick={onUse}>
              {isDefault ? "Default for new sessions" : "Use for new sessions"}
            </Button>
            <span className="ml-2 text-[12px] text-text-3">Run subagents on it:</span>
            {TIERS.map((t) => (
              <Button key={t.id} size="sm" variant="ghost" disabled={tiers.includes(t.label)} onClick={() => onTier(t.id)} title={t.help}>
                {t.label}
              </Button>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

function Fact({ k, v }: { k: string; v: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col">
      <dt className="text-[11.5px] text-text-3">{k}</dt>
      <dd className="m-0 truncate">{v}</dd>
    </div>
  );
}
