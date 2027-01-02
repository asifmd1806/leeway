// Settings > Providers: one provider's page, its account and its models with their details.
import {
  Brain,
  ChevronDown,
  ChevronRight,
  Eye,
  LoaderCircle,
  Pencil,
  RefreshCw,
  Search,
  Trash2,
  Wrench,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useFormContext } from "react-hook-form";
import { Button } from "@/components/ui/button";
import { Segmented, Tag } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { ago } from "@/lib/format";
import { invoke } from "@/lib/transport";
import type { AppInfo, ModelDetail, ModelList, ProviderInfo } from "@/lib/types";
import { refreshSessionModels, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import type { Form } from "./form";
import { providerName, providerStatus } from "./ModelPane";
import { does, isChat, outputRank } from "./modelKinds";
import { Help } from "./parts";
import { resetProviderPage, useProviderPage } from "./sections";
import {
  size,
  usd,
  host,
  kindLabel,
  shortStatus,
  pickerOf,
  useModelCheck,
  saveProvider,
  chatgptSignIn,
  chatgptSignOut,
  BackLink,
  Dot,
  CheckFailed,
  Summary,
  Line,
  yes,
  Fact,
  ROW_GRID,
  unitPrice,
  sourceName,
} from "./providerParts";
import { ownEntry, type ManualRow, fromRow, AddModel, ManualModels } from "./ProviderModels";

export function ProviderPage({ p, info }: { p: ProviderInfo; info: AppInfo }) {
  const { watch } = useFormContext<Form>();
  const [list, setList] = useState<ModelList | null>(null);
  const [loading, setLoading] = useState(false);
  const [query, setQuery] = useState("");
  const [only, setOnly] = useState<"popular" | "all" | "picked">("popular");
  const [open, setOpen] = useState<string | null>(null);
  const [tried, setTried] = useState("");
  const [confirm, setConfirm] = useState(false);
  const live = useRef(true);
  const st = shortStatus(p, info);
  const long = providerStatus(p, info).text;
  const defaultProvider = watch("provider");
  const picked = pickerOf(p);
  const checks = useModelCheck(p.name);
  // A provider whose API can't list its models shows the ones Leeway knows, as discovery would.
  const manual = !!p.lists_models && !p.discover;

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
  }, [p.name, p.discover, p.api_base, JSON.stringify(p.headers), JSON.stringify(p.own_models)]);

  // A gateway's catalog (OpenRouter's has hundreds) opens on the popular models; a search looks through all of them.
  const top = useMemo(() => popular(list?.models || [], picked), [list, picked]);
  const view = top ? only : only === "popular" ? "all" : only;
  const models = useMemo(() => {
    const q = query.trim().toLowerCase();
    let all = list?.models || [];
    if (q) return all.filter((m) => m.id.toLowerCase().includes(q) || (m.name || "").toLowerCase().includes(q));
    if (view === "picked") all = all.filter((m) => picked.includes(m.id));
    if (view === "popular" && top) all = top;
    // Chat models first, then the media models by what they make.
    return [...all].sort((a, b) => outputRank(a) - outputRank(b));
  }, [list, query, view, picked, top]);

  const update = async (entry: Record<string, unknown>) => {
    try {
      await saveProvider({ name: p.name, original: p.name, entry });
    } catch (e) {
      toast(String(e), 8000);
    }
  };
  const togglePick = async (id: string) => {
    if (picked.includes(id)) {
      checks.forget(id);
      return update({ picker: picked.filter((x) => x !== id) });
    }
    if (await checks.check(id))
      await update({
        picker: [...pickerOf(useApp.getState().info?.providers.find((x) => x.name === p.name) || p), id],
      });
  };
  // A model the list doesn't show: a chat model joins the picker once its test request answers; a media model is
  // saved with what it does and costs.
  const addOwn = async (r: ManualRow) => {
    const id = r.id.trim();
    if (r.kind === "chat") {
      setTried(id);
      if (picked.includes(id) || !(await checks.check(id))) return;
    }
    // Another model may have been saved while this one was being checked.
    const now = useApp.getState().info?.providers.find((x) => x.name === p.name) || p;
    const own = Object.fromEntries((now.own_models || []).map((m) => [m.id, ownEntry(m)]));
    const entry = { ...(own[id] || {}), ...ownEntry(fromRow(r)) };
    await update({
      models: { ...own, [id]: entry },
      ...(r.kind === "chat" ? { picker: [...new Set([...pickerOf(now), id])] } : {}),
    });
  };
  const remove = async () => {
    if (!confirm) return setConfirm(true);
    try {
      const next = await invoke<AppInfo>("remove_provider", { provider: p.name });
      useApp.setState({ info: next });
      void refreshSessionModels();
      resetProviderPage();
      toast(`Removed ${providerName(p)}.`);
    } catch (e) {
      toast(String(e), 8000);
      setConfirm(false);
    }
  };

  const headerCount = Object.keys(p.headers || {}).length;
  const isTheDefault = defaultProvider === p.name;

  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-col gap-3">
        <BackLink onClick={resetProviderPage}>All providers</BackLink>
        <div className="flex flex-wrap items-center gap-2.5">
          <h3 className="m-0 text-[17px] font-semibold">{providerName(p)}</h3>
          <code className="font-code text-[12px] text-text-3">{p.name}</code>
          {isTheDefault && <Tag>Default</Tag>}
          {p.custom && <Tag>Custom</Tag>}
          <span className="flex-1" />
          {!isTheDefault && (
            <Button
              size="sm"
              variant={confirm ? "danger" : "ghost"}
              onClick={() => void remove()}
              onBlur={() => setConfirm(false)}
            >
              <Trash2 />
              {confirm ? (p.custom ? "Remove it and its saved keys" : "Remove from the list") : "Remove"}
            </Button>
          )}
        </div>
      </div>

      <div className="grid grid-cols-[minmax(0,1.2fr)_minmax(0,1fr)_minmax(0,.8fr)_auto] items-center gap-4 rounded-md border border-border px-4 py-3 max-sm:grid-cols-1">
        <Summary label={`Base URL${p.kind ? ` · ${kindLabel(p.kind)}` : ""}`}>
          <code className="font-code text-[12.5px]" title={p.api_base || undefined}>
            {host(p.api_base) || "from your cloud settings"}
          </code>
        </Summary>
        <Summary label={p.auth === "account" ? "Account" : "API key"}>
          <span className="flex min-w-0 items-center gap-1.5" title={long}>
            <Dot on={st.ready} />
            <span className="truncate">{st.text}</span>
          </span>
        </Summary>
        <Summary label="Headers">{headerCount ? `${headerCount} set` : "none"}</Summary>
        <Button size="sm" variant="ghost" onClick={() => useProviderPage.setState({ form: { name: p.name } })}>
          <Pencil />
          Edit
        </Button>
      </div>
      {p.auth === "account" && (
        <div className="flex flex-col overflow-hidden rounded-md border border-border">
          <AccountLine info={info} />
        </div>
      )}

      <section className="flex flex-col gap-2.5">
        <div className="flex flex-wrap items-center gap-2.5">
          <h4 className="m-0 text-[13px] font-semibold">Models</h4>
          {p.lists_models && (
            <Segmented
              label="Where its models come from"
              value={manual ? "manual" : "discover"}
              onChange={(v) => void update({ list_models: v === "manual" ? false : null })}
              options={[
                { value: "discover", label: `Discover from ${p.custom ? "the endpoint" : providerName(p)}` },
                { value: "manual", label: "Enter them yourself" },
              ]}
            />
          )}
          <span className="min-w-0 flex-1 truncate text-right text-[12.5px] text-text-3">
            {manual
              ? ""
              : !list
                ? "loading…"
                : `${list.models.length} ${list.fetched_at ? `listed ${ago(list.fetched_at)}` : p.lists_models ? "known, not fetched yet" : "known (its API doesn't list models)"}`}
          </span>
          {p.lists_models && !manual && (
            <Button size="sm" variant="ghost" className="shrink-0" disabled={loading} onClick={() => void load(true)}>
              <RefreshCw className={cn(loading && "animate-spin")} />
              Refresh
            </Button>
          )}
        </div>
        {manual ? (
          <ManualModels p={p} picked={picked} checks={checks} onSave={update} />
        ) : (
          <>
            {list?.error && (
              <p className="m-0 rounded-sm border border-border-strong px-3 py-2 text-[12.5px] text-text-2">
                Couldn't fetch the list: {list.error}
              </p>
            )}
            <div className="flex items-center gap-2">
              <label className="relative min-w-0 flex-1">
                <Search className="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-text-3" />
                <input
                  type="search"
                  className="field w-full py-[6px] pl-8 text-[12.5px] text-text"
                  placeholder={
                    top
                      ? `Search all ${list?.models.length} models`
                      : `Filter ${list?.models.length || ""} models`.replace("  ", " ")
                  }
                  aria-label="Filter models"
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  spellCheck={false}
                />
              </label>
              <Segmented
                label="Which models to show"
                value={view}
                onChange={setOnly}
                options={[
                  ...(top ? [{ value: "popular" as const, label: "Popular" }] : []),
                  { value: "all" as const, label: top ? `All ${list?.models.length}` : "All" },
                  ...(p.media_only ? [] : [{ value: "picked" as const, label: `In the picker ${picked.length}` }]),
                ]}
              />
            </div>
            <div className="flex flex-col overflow-hidden rounded-md border border-border">
              <div className="flex items-center border-b border-border bg-side text-[11px] font-semibold uppercase tracking-[.06em] text-text-3">
                <span className="w-[34px] shrink-0" />
                <div className={cn(ROW_GRID, "py-2 pl-2.5 pr-3.5")}>
                  <span>Model</span>
                  <span className="max-sm:hidden">Does</span>
                  <span className="text-right">Context</span>
                  <span
                    className="text-right max-sm:hidden"
                    title="Chat: US dollars per million tokens, input / output. Media: US dollars for each use"
                  >
                    Price
                  </span>
                  <span className="text-right max-sm:hidden">Can</span>
                </div>
              </div>
              {models.map((m) => (
                <ModelRow
                  key={m.id}
                  m={m}
                  picked={picked.includes(m.id)}
                  checking={checks.checking.includes(m.id)}
                  failed={checks.failed[m.id]}
                  onPick={() => void togglePick(m.id)}
                  open={open === m.id}
                  onToggle={() => setOpen(open === m.id ? null : m.id)}
                />
              ))}
              {!list && (
                <p className="m-0 px-3.5 py-3 text-[12.5px] text-text-3">Asking {providerName(p)} for its models…</p>
              )}
              {list && !models.length && (
                <p className="m-0 px-3.5 py-3 text-[12.5px] text-text-3">
                  {query || view === "picked" ? "No model matches." : "No models known yet."}
                </p>
              )}
              <AddModel
                lead="Not listed?"
                className="border-t border-border"
                busy={(id) => checks.checking.includes(id)}
                onAdd={addOwn}
              />
              {tried && checks.failed[tried] && !models.some((m) => m.id === tried) && (
                <CheckFailed id={tried} why={checks.failed[tried]} className="border-t border-border bg-side" />
              )}
            </div>
            {!p.media_only && (
              <Help>
                Ticked models show in the message box's model picker. Untick all to hide {providerName(p)} from the
                picker. Open a model for its details.
              </Help>
            )}
          </>
        )}
      </section>
    </div>
  );
}

export function AccountLine({ info }: { info: AppInfo }) {
  const a = info.chatgpt || {};
  return (
    <Line label="Account">
      <div className="flex flex-wrap items-center gap-2.5">
        <span className="flex-1 text-text-2">
          {a.signing_in
            ? "Finish signing in in your browser…"
            : a.signed_in
              ? `Signed in as ${a.label}. Sessions use your ChatGPT plan.`
              : "Sessions use your ChatGPT plan once you sign in."}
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

export function Abilities({ m }: { m: ModelDetail }) {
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

export function ModelRow({
  m,
  open,
  onToggle,
  picked,
  checking,
  failed,
  onPick,
}: {
  m: ModelDetail;
  picked: boolean;
  checking?: boolean;
  failed?: string;
  onPick: () => void;
  open: boolean;
  onToggle: () => void;
}) {
  const price = m.price_per_million;
  const chat = isChat(m.input, m.output);
  return (
    <div className="border-b border-border bg-bg last:border-b-0">
      <div className="flex items-center hover:bg-surface">
        <label className="flex w-[34px] shrink-0 cursor-pointer items-center self-stretch pl-3.5 pr-1">
          {!chat ? null : checking ? (
            <LoaderCircle className="size-[13px] animate-spin text-text-3" aria-label={`Checking ${m.id}`} />
          ) : (
            <input type="checkbox" checked={picked} onChange={onPick} aria-label={`Show ${m.id} in the model picker`} />
          )}
        </label>
        <button
          type="button"
          aria-expanded={open}
          onClick={onToggle}
          className={cn(ROW_GRID, "items-center px-2.5 py-2 pr-3.5 text-left text-[12.5px]")}
        >
          <span className="flex min-w-0 items-center gap-1.5">
            {open ? (
              <ChevronDown className="size-3.5 shrink-0 text-text-3" />
            ) : (
              <ChevronRight className="size-3.5 shrink-0 text-text-3" />
            )}
            <span className="truncate font-code text-[12.5px]" title={m.id}>
              {m.id}
            </span>
          </span>
          <span className="truncate text-text-2 max-sm:hidden" title={does(m)}>
            {does(m)}
          </span>
          <span className="text-right tabular-nums text-text-2">{size(m.context_window) || "–"}</span>
          <span
            className="truncate text-right tabular-nums text-text-2 max-sm:hidden"
            title={unitPrice(m) || undefined}
          >
            {chat && price ? `${usd(price.input)} / ${usd(price.output)}` : unitPrice(m) || "–"}
          </span>
          <span className="max-sm:hidden">{chat && <Abilities m={m} />}</span>
        </button>
      </div>
      {failed && <CheckFailed id={m.id} why={failed} className="border-t border-border pl-9" />}
      {open && (
        <div className="flex flex-col gap-3 border-t border-border bg-side px-4 pb-3.5 pt-3">
          {(m.name || m.description) && (
            <p className="m-0 text-[12.5px] leading-snug text-text-2">
              {m.name && m.name !== m.id && <strong className="text-text">{m.name}. </strong>}
              {m.description}
            </p>
          )}
          {!chat ? (
            <dl className="m-0 grid grid-cols-[repeat(auto-fill,minmax(170px,1fr))] gap-x-4 gap-y-2 text-[12.5px]">
              <Fact k="Does" v={does(m)} />
              <Fact k="Price" v={unitPrice(m) || "unknown"} />
              {!!m.sources?.length && <Fact k="Details from" v={m.sources.map(sourceName).join(", ")} />}
            </dl>
          ) : (
            <dl className="m-0 grid grid-cols-[repeat(auto-fill,minmax(170px,1fr))] gap-x-4 gap-y-2 text-[12.5px]">
              <Fact k="Does" v={does(m)} />
              <Fact
                k="Context window"
                v={m.context_window != null ? `${m.context_window.toLocaleString()} tokens` : "unknown"}
              />
              <Fact
                k="Longest reply"
                v={m.max_output_tokens != null ? `${m.max_output_tokens.toLocaleString()} tokens` : "unknown"}
              />
              <Fact k="Input / 1M tokens" v={price ? usd(price.input) : "unknown"} />
              <Fact k="Output / 1M tokens" v={price ? usd(price.output) : "unknown"} />
              {price?.cached_input != null && <Fact k="Cached input / 1M" v={usd(price.cached_input)} />}
              {price?.cache_write != null && <Fact k="Cache write / 1M" v={usd(price.cache_write)} />}
              {price?.long && (
                <Fact
                  k={`Above ${size(price.long.above_tokens)} input`}
                  v={`${usd(price.long.input)} in, ${usd(price.long.output)} out`}
                />
              )}
              <Fact k="Reasons" v={yes(m.reasoning)} />
              <Fact k="Calls tools" v={yes(m.tools)} />
              <Fact k="Reads images" v={yes(m.vision)} />
              {!!m.sources?.length && <Fact k="Details from" v={m.sources.map(sourceName).join(", ")} />}
            </dl>
          )}
        </div>
      )}
    </div>
  );
}

// The makers whose models a gateway's popular view starts with, most used first.
export const MAKERS = [
  "anthropic",
  "openai",
  "google",
  "x-ai",
  "deepseek",
  "qwen",
  "moonshotai",
  "z-ai",
  "mistralai",
  "meta-llama",
];

// The popular part of a long gateway list (model ids written maker/model): the ticked models, then each well-known
// maker's newest few. Null for a list short enough to show whole, or one that isn't a gateway's.
export function popular(all: ModelDetail[], picked: string[]): ModelDetail[] | null {
  if (all.length <= 40 || all.filter((m) => m.id.includes("/")).length < all.length / 2) return null;
  const out = all.filter((m) => picked.includes(m.id));
  for (const maker of MAKERS) {
    const mine = all
      .filter((m) => m.id.startsWith(`${maker}/`) && !m.id.endsWith(":free") && !out.includes(m))
      .sort((a, b) => (b.created || 0) - (a.created || 0));
    out.push(...mine.slice(0, 3));
  }
  return out.length ? out : null;
}
