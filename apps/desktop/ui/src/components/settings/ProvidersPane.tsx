// Settings > Providers: the providers the person has set up, a page for each, and a way to add more.
//
// The list shows only providers the person added: settings of their own, or a key or sign-in saved for that provider. "Add provider" offers a custom endpoint (any address that speaks the OpenAI or Anthropic API) and the services
// Leeway knows; both open one form: name, the API it speaks, base URL, key, extra headers, and whether to discover the
// models or enter them by hand. Everything here is written to `providers.NAME` in config.json at once, keys to Leeway's
// key store. On a provider's page, ticked models are the ones the message box's picker offers, and opening a model
// shows its details. A model joins the picker only once a tiny test request to it answers (`check_model`).
import {
  ArrowLeft,
  Brain,
  ChevronDown,
  ChevronRight,
  CircleAlert,
  Eye,
  Globe,
  LoaderCircle,
  Lock,
  LockOpen,
  Pencil,
  Plus,
  RefreshCw,
  Search,
  Trash2,
  Wrench,
  X,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useFormContext } from "react-hook-form";
import { Button } from "@/components/ui/button";
import { Segmented, Tag } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { Tip } from "@/components/ui/tip";
import { cn } from "@/lib/cn";
import { ago } from "@/lib/format";
import { invoke, WEB } from "@/lib/transport";
import type { AppInfo, ModelDetail, ModelList, OwnModel, ProviderInfo, SecretsStatus } from "@/lib/types";
import { chooseKeyStore, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import type { Form } from "./form";
import { providerName, providerStatus } from "./ModelPane";
import { does, isChat, kindNamed, kindOf, MODEL_KINDS, outputRank, UNITS } from "./modelKinds";
import { Help, NoProviders } from "./parts";
import { resetProviderPage, useProviderPage } from "./sections";

function size(n?: number | null) {
  if (n == null) return "";
  if (n >= 1e6) return `${+(n / 1e6).toFixed(2)}M`;
  if (n >= 1000) return `${Math.round(n / 1000)}k`;
  return String(n);
}

// "128k", "1M", "200000" -> a number of tokens.
function parseSize(s: string): number | null {
  const m = s
    .trim()
    .toLowerCase()
    .replace(/[,_\s]/g, "")
    .match(/^(\d+(?:\.\d+)?)([km]?)$/);
  if (!m) return null;
  return Math.round(Number(m[1]) * (m[2] === "m" ? 1e6 : m[2] === "k" ? 1000 : 1));
}

function usd(n?: number) {
  if (n == null) return "";
  return `$${n >= 10 ? n.toFixed(0) : n >= 0.1 ? n.toFixed(2) : n.toFixed(3)}`;
}

const host = (url?: string | null) => (url || "").replace(/^[a-z]+:\/\//i, "").replace(/\/+$/, "");

// The APIs a custom endpoint can speak, and what Leeway calls on each.
const KINDS = [
  { value: "openai-chat", label: "OpenAI Chat Completions", short: "Chat Completions", calls: "/chat/completions" },
  { value: "openai-responses", label: "OpenAI Responses", short: "Responses", calls: "/responses" },
  { value: "anthropic", label: "Anthropic Messages", short: "Anthropic Messages", calls: "/messages" },
] as const;
const kindLabel = (k?: string) =>
  KINDS.find((x) => x.value === k)?.short ||
  (
    {
      bedrock: "Bedrock",
      vertex: "Vertex AI",
      "azure-openai": "Azure OpenAI",
      chatgpt: "ChatGPT plan",
      elevenlabs: "ElevenLabs API",
      deepgram: "Deepgram API",
      cohere: "Cohere API",
      fal: "fal API",
      replicate: "Replicate API",
      runway: "Runway API",
    } as Record<string, string>
  )[k || ""] ||
  k ||
  "";

// How a service signs in, for its tile.
function signInText(p: ProviderInfo) {
  switch (p.name) {
    case "azure-openai":
      return "Key or Entra ID, your deployments";
    case "vertex":
      return "Google Cloud sign-in";
    case "bedrock":
      return "AWS sign-in or a key";
    case "anthropic":
      return "Claude models, API key";
    case "openai-responses":
      return "GPT models, API key";
  }
  if (p.auth === "account") return "Sign in with ChatGPT";
  if (p.auth === "optional-key") return "This computer, no key";
  if (p.auth === "cloud") return "Cloud sign-in or a key";
  return "API key";
}

// How it signs in, in a few words, for the list and a provider's page.
function shortStatus(p: ProviderInfo, info: AppInfo): { ready: boolean; text: string } {
  const key = info.keys?.[p.key_env || ""] || p.key || "missing";
  const keyText = p.key_command
    ? "Key command"
    : key === "saved"
      ? "Key saved"
      : key === "environment"
        ? "Key in env"
        : null;
  switch (p.auth) {
    case "account":
      return info.chatgpt?.signed_in ? { ready: true, text: "Signed in" } : { ready: false, text: "Not signed in" };
    case "optional-key":
      return { ready: true, text: keyText || "No key needed" };
    case "cloud":
      return { ready: true, text: keyText || "Cloud sign-in" };
    default:
      return keyText ? { ready: true, text: keyText } : { ready: false, text: "Needs a key" };
  }
}

// The models the picker offers for `p`: the ones ticked, or its default model until any are.
const pickerOf = (p: ProviderInfo) => p.picker ?? (p.default_model ? [p.default_model] : []);

// The test request a model gets before it joins the picker: which ones are being asked, and why the ones that
// didn't answer failed. `check(id)` resolves true when the model answered.
function useModelCheck(provider: string) {
  const [checking, setChecking] = useState<string[]>([]);
  const [failed, setFailed] = useState<Record<string, string>>({});
  useEffect(() => {
    setChecking([]);
    setFailed({});
  }, [provider]);
  const forget = (id: string) =>
    setFailed((f) => {
      if (!(id in f)) return f;
      const { [id]: _, ...rest } = f;
      return rest;
    });
  const check = async (id: string): Promise<boolean> => {
    setChecking((c) => [...c, id]);
    forget(id);
    try {
      const r = await invoke<{ ok: boolean; error?: string }>("check_model", { provider, model: id });
      if (!r.ok) setFailed((f) => ({ ...f, [id]: r.error || "It didn't answer." }));
      return r.ok;
    } catch (e) {
      setFailed((f) => ({ ...f, [id]: String(e) }));
      return false;
    } finally {
      setChecking((c) => c.filter((x) => x !== id));
    }
  };
  return { checking, failed, check, forget };
}

interface Edit {
  name: string;
  original?: string;
  entry: Record<string, unknown>;
  key?: string;
  secret_headers?: Record<string, string>;
}

async function saveProvider(edit: Edit): Promise<AppInfo> {
  const info = await invoke<AppInfo>("save_provider", { ...edit });
  useApp.setState({ info });
  return info;
}

// The settings footer, which the add and edit forms fill with their own buttons.
function Footer({ children }: { children: ReactNode }) {
  const [el, setEl] = useState<HTMLElement | null>(null);
  useEffect(() => setEl(document.getElementById("settings-footer")), []);
  return el ? createPortal(children, el) : null;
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
  const { provider, adding, form } = useProviderPage();
  if (!info) return null;
  if (form) return <ProviderForm key={form.name || "new"} name={form.name} info={info} />;
  if (adding) return <AddProvider info={info} />;
  const p = provider ? info.providers.find((x) => x.name === provider) : null;
  return p ? <ProviderPage key={p.name} p={p} info={info} /> : <ProviderList info={info} />;
}

const BackLink = ({ children, onClick }: { children: ReactNode; onClick: () => void }) => (
  <Button variant="ghost" className="-ml-2 self-start py-[5px] pl-1.5 pr-[9px] text-text-3" onClick={onClick}>
    <ArrowLeft />
    {children}
  </Button>
);

const Dot = ({ on }: { on: boolean }) => (
  <span className={cn("size-1.5 shrink-0 rounded-full", on ? "bg-text" : "border border-text-3")} />
);

// ---- the list -------------------------------------------------------------------------------------------------------

function ProviderList({ info }: { info: AppInfo }) {
  const { watch } = useFormContext<Form>();
  const current = watch("provider");
  const listed = info.providers
    .filter((p) => p.listed)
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
      {listed.length ? (
        <div className="flex flex-col overflow-hidden rounded-md border border-border">
          {listed.map((p) => (
            <ProviderRow key={p.name} p={p} info={info} current={p.name === current} />
          ))}
        </div>
      ) : (
        <NoProviders then="like OpenAI, Anthropic or your company's own endpoint" />
      )}
      {info.secrets && <SavedKeys st={info.secrets} />}
    </div>
  );
}

// Where saved keys and sign-ins are kept (they are encrypted; the key that opens them lives here).
const KEY_PLACE: Record<string, string> = {
  passphrase: "Encrypted with a passphrase",
  file: "Key file in Leeway's folder",
  environment: "LEEWAY_VAULT_KEY",
};

function SavedKeys({ st }: { st: SecretsStatus }) {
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

function ProviderRow({ p, info, current }: { p: ProviderInfo; info: AppInfo; current: boolean }) {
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

function AddProvider({ info }: { info: AppInfo }) {
  const [query, setQuery] = useState("");
  // openai-chat with no address of its own is what a custom endpoint makes, so it isn't offered twice.
  const known = info.providers.filter((p) => !p.custom && !p.listed && p.name !== "openai-chat");
  const added = info.providers.filter((p) => !p.custom && p.listed);
  const q = query.trim().toLowerCase();
  const shown = known
    .filter((p) => !q || `${providerName(p)} ${p.name} ${signInText(p)}`.toLowerCase().includes(q))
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
              </button>
            ))}
          </div>
        ) : (
          <p className="m-0 text-[12.5px] text-text-3">
            {q ? "No service matches. A custom endpoint takes any address." : "Every known service is added."}
          </p>
        )}
        <Help>
          Each one opens the same form with its address filled in. You can change the address, for example to go through
          your company's proxy.
        </Help>
      </section>
      <Footer>
        <span className="min-w-0 flex-1 truncate text-[12.5px] text-text-3">
          {names.length
            ? `${names.length > 1 ? `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]} are` : `${names[0]} is`} already added.`
            : "Pick a service, or a custom endpoint."}
        </span>
        <Button onClick={resetProviderPage}>Cancel</Button>
      </Footer>
    </div>
  );
}

// ---- the form that adds or changes one ------------------------------------------------------------------------------

interface HeaderRow {
  name: string;
  value: string;
  // Kept in Leeway's key store, with config.json naming it as $NAME.
  secret: boolean;
  // A secret already saved: its value is the $NAME that reads it.
  saved: boolean;
}

const slug = (s: string) =>
  s
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 40);

function ProviderForm({ name, info }: { name: string | null; info: AppInfo }) {
  const p = name ? info.providers.find((x) => x.name === name) : undefined;
  const isNew = !p || (!p.listed && !p.added);
  const custom = !p || !!p.custom;
  const [label, setLabel] = useState(p ? providerName(p) : "");
  const [kind, setKind] = useState<string>(p?.kind || "openai-chat");
  const [base, setBase] = useState(p?.api_base || "");
  const [key, setKey] = useState("");
  const [keyMode, setKeyMode] = useState<"paste" | "env" | "command">(p?.key_command ? "command" : "paste");
  const [command, setCommand] = useState(p?.key_command || "");
  const [env, setEnv] = useState(p?.key_env || "");
  const [headers, setHeaders] = useState<HeaderRow[]>(() =>
    Object.entries(p?.headers || {}).map(([n, v]) => ({
      name: n,
      value: v,
      secret: v.startsWith("$LEEWAY_"),
      saved: v.startsWith("$LEEWAY_"),
    })),
  );
  const [discover, setDiscover] = useState(p ? p.discover !== false : true);
  const [modelsUrl, setModelsUrl] = useState(p?.models_url || "");
  const [test, setTest] = useState<{ busy?: boolean; ok?: boolean; text?: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const id = p ? p.name : slug(label);
  const account = p?.auth === "account";
  const canList = custom || !!p?.lists_models;
  const kindInfo = KINDS.find((k) => k.value === kind);
  // Endpoints that speak one of these APIs may list their models at an address of their own.
  const ownListUrl = canList && discover && !!kindInfo && !account;

  const edit = (): Edit => {
    const entry: Record<string, unknown> = {};
    if (custom) {
      entry.label = label.trim();
      if (!p) entry.type = kind;
    } else if (label.trim() && label.trim() !== providerName(p)) entry.label = label.trim();
    if (base.trim() !== (p?.api_base || "")) entry.api_base = base.trim() || null;
    if (keyMode === "env" && env.trim() && env.trim() !== p?.key_env) entry.api_key_env = env.trim();
    if (keyMode === "command") entry.api_key_command = command.trim() || null;
    else if (p?.key_command) entry.api_key_command = null;
    const h: Record<string, string> = {};
    const secrets: Record<string, string> = {};
    for (const r of headers) {
      const n = r.name.trim();
      if (!n || !r.value.trim()) continue;
      if (r.secret && !r.saved) secrets[n] = r.value;
      else h[n] = r.value.trim();
    }
    entry.headers = h;
    if (canList) entry.list_models = discover ? null : false;
    if (ownListUrl) entry.models_url = modelsUrl.trim() || null;
    // Editing names the provider it changes, so it isn't taken for a new one with a name already in use.
    return {
      name: id,
      original: p?.name,
      entry,
      key: keyMode === "paste" ? key.trim() || undefined : undefined,
      secret_headers: secrets,
    };
  };

  const runTest = async () => {
    setTest({ busy: true, text: "Asking the endpoint for its models…" });
    try {
      const r = await invoke<{ ok: boolean; count?: number; error?: string }>("test_provider", { ...edit() });
      setTest(
        r.ok
          ? { ok: true, text: `Connected. It listed ${r.count} model${r.count === 1 ? "" : "s"}.` }
          : { ok: false, text: r.error || "It didn't answer." },
      );
    } catch (e) {
      setTest({ ok: false, text: String(e) });
    }
  };

  const save = async () => {
    if (!id) return setError("Give it a name.");
    if (custom && !base.trim()) return setError("Give the base URL it's reached at.");
    if (keyMode === "command" && !command.trim()) return setError("Give the command that prints the key.");
    setBusy(true);
    setError(null);
    try {
      await saveProvider(edit());
      useProviderPage.setState({ form: null, adding: false, provider: id });
      toast(isNew ? `Added ${label.trim() || id}.` : `Saved ${label.trim() || id}.`);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const cancel = () => useProviderPage.setState(isNew ? { form: null, adding: true } : { form: null });
  const setRow = (i: number, r: Partial<HeaderRow>) =>
    setHeaders((hs) => hs.map((x, j) => (j === i ? { ...x, ...r } : x)));
  const keyState = p ? info.keys?.[p.key_env || ""] || p.key || "missing" : "missing";

  return (
    <div className="flex flex-col gap-4">
      <BackLink onClick={cancel}>{isNew ? "Add a provider" : providerName(p)}</BackLink>
      <h3 className="m-0 text-[17px] font-semibold">
        {p ? (isNew ? providerName(p) : `Edit ${providerName(p)}`) : "Custom endpoint"}
      </h3>
      <div className="flex flex-col overflow-hidden rounded-md border border-border">
        <Row label="Name" htmlFor="pf-name">
          <input
            id="pf-name"
            className="field w-full text-text"
            placeholder="Acme AI gateway"
            value={label}
            onChange={(e) => setLabel(e.target.value)}
            spellCheck={false}
            autoFocus={!p}
          />
          <span className="text-[12px] text-text-3">
            Shown in the model picker. Its ID is{" "}
            <code className="font-code text-[11.5px] text-text-2">{id || "…"}</code>.
          </span>
        </Row>
        <Row label="Speaks">
          {custom && !p ? (
            <Segmented
              label="The API it speaks"
              value={kind}
              onChange={setKind}
              options={KINDS.map((k) => ({ value: k.value, label: k.label }))}
              className="max-w-full flex-wrap"
            />
          ) : (
            <span className="py-1 text-text-2">{KINDS.find((k) => k.value === kind)?.label || kindLabel(kind)}</span>
          )}
        </Row>
        <Row label="Base URL" htmlFor="pf-base">
          <input
            id="pf-base"
            className="field w-full font-code text-[12.5px] text-text [font-variant-ligatures:none]"
            placeholder={custom ? "https://llm.example.com/v1" : p?.api_base || "worked out from your cloud settings"}
            value={base}
            onChange={(e) => setBase(e.target.value)}
            spellCheck={false}
            disabled={account}
          />
          {kindInfo && (
            <span className="text-[12px] text-text-3">
              Leeway calls <code className="font-code text-[11.5px]">…{kindInfo.calls}</code> for replies
              {ownListUrl && modelsUrl.trim() ? (
                "."
              ) : (
                <>
                  {" "}
                  and <code className="font-code text-[11.5px]">…/models</code> for the model list.
                </>
              )}
            </span>
          )}
        </Row>
        {account ? (
          <AccountLine info={info} />
        ) : (
          <Row label="API key" htmlFor="pf-key">
            <Segmented
              label="Where the key comes from"
              value={keyMode}
              onChange={setKeyMode}
              options={[
                { value: "paste", label: "Paste" },
                { value: "env", label: "Environment variable" },
                { value: "command", label: "Command" },
              ]}
            />
            {keyMode === "env" ? (
              <input
                id="pf-key"
                className="field w-full font-code text-[12.5px] text-text"
                placeholder="ACME_LLM_KEY"
                value={env}
                onChange={(e) => setEnv(e.target.value)}
                spellCheck={false}
                aria-label="Environment variable that holds the key"
              />
            ) : keyMode === "command" ? (
              <input
                id="pf-key"
                className="field w-full font-code text-[12.5px] text-text [font-variant-ligatures:none]"
                placeholder="acme-cli auth print-token"
                value={command}
                onChange={(e) => setCommand(e.target.value)}
                spellCheck={false}
                aria-label="Command that prints the key"
              />
            ) : (
              <input
                id="pf-key"
                className="field w-full text-text"
                type="password"
                autoComplete="off"
                placeholder={
                  keyState === "saved"
                    ? "Saved in Leeway. Paste a new key to replace it"
                    : keyState === "environment"
                      ? `Taken from ${p?.key_env}. Paste one to save it here`
                      : "Paste a key, or leave empty"
                }
                value={key}
                onChange={(e) => setKey(e.target.value)}
              />
            )}
            {p?.auth === "cloud" && keyMode !== "command" && (
              <span className="text-[12px] text-text-3">Without a key it uses your cloud sign-in.</span>
            )}
          </Row>
        )}
        {!account && (
          <Row label="Headers">
            {headers.map((r, i) => (
              <div key={i} className="flex items-center gap-2">
                <input
                  className="field w-[42%] min-w-0 font-code text-[12.5px] text-text"
                  placeholder="X-Team"
                  aria-label="Header name"
                  value={r.name}
                  onChange={(e) => setRow(i, { name: e.target.value })}
                  spellCheck={false}
                />
                <input
                  className="field min-w-0 flex-1 font-code text-[12.5px] text-text"
                  type={r.secret && !r.saved ? "password" : "text"}
                  autoComplete="off"
                  placeholder="value, or $NAME"
                  aria-label="Header value"
                  value={r.value}
                  readOnly={r.saved}
                  onChange={(e) => setRow(i, { value: e.target.value })}
                  spellCheck={false}
                />
                <Tip
                  label={
                    r.saved
                      ? "Kept in Leeway's key store"
                      : r.secret
                        ? "Kept in Leeway's key store, not config.json"
                        : "Keep the value secret"
                  }
                >
                  <Button
                    variant="ghost"
                    size="icon"
                    aria-label="Keep the value secret"
                    aria-pressed={r.secret}
                    disabled={r.saved}
                    onClick={() => setRow(i, { secret: !r.secret })}
                  >
                    {r.secret ? <Lock /> : <LockOpen className="opacity-50" />}
                  </Button>
                </Tip>
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label="Remove the header"
                  onClick={() => setHeaders((hs) => hs.filter((_, j) => j !== i))}
                >
                  <X />
                </Button>
              </div>
            ))}
            <div className="flex flex-wrap items-center gap-3">
              <Button
                size="sm"
                variant="ghost"
                className="-ml-1"
                onClick={() => setHeaders((hs) => [...hs, { name: "", value: "", secret: false, saved: false }])}
              >
                <Plus />
                Add header
              </Button>
              <span className="text-[12px] text-text-3">
                Sent with every request, the model list too. <code className="font-code text-[11.5px]">$NAME</code>{" "}
                reads an environment variable or a saved key. The lock keeps a value out of config.json.
              </span>
            </div>
          </Row>
        )}
        {canList && (
          <Row label="Models">
            <Segmented
              label="Where its models come from"
              value={discover ? "discover" : "manual"}
              onChange={(v) => setDiscover(v === "discover")}
              options={[
                {
                  value: "discover",
                  label: custom ? "Discover from the endpoint" : `Discover from ${label.trim() || providerName(p)}`,
                },
                { value: "manual", label: "Enter them yourself" },
              ]}
            />
            <span className="text-[12px] text-text-3">
              {discover
                ? "Discover asks the API once a day. You tick which models show in the picker after it's added."
                : "Leeway won't ask for the model list. You add the models on the next page."}
            </span>
          </Row>
        )}
        {ownListUrl && (
          <Row label="Models URL" htmlFor="pf-models-url">
            <input
              id="pf-models-url"
              className="field w-full font-code text-[12.5px] text-text [font-variant-ligatures:none]"
              placeholder={`${(base.trim() || p?.api_base || "https://llm.example.com/v1").replace(/\/+$/, "")}/models`}
              value={modelsUrl}
              onChange={(e) => setModelsUrl(e.target.value)}
              spellCheck={false}
            />
          </Row>
        )}
      </div>
      <Footer>
        {canList && (
          <Button disabled={!!test?.busy || (custom && !base.trim())} onClick={() => void runTest()}>
            Test connection
          </Button>
        )}
        <span
          className="flex min-w-0 flex-1 items-center gap-1.5 truncate text-[12.5px] text-text-2"
          title={error || test?.text}
        >
          {error ? (
            <span className="truncate text-text">{error}</span>
          ) : test ? (
            <>
              {!test.busy && <Dot on={!!test.ok} />}
              <span className="truncate">{test.ok === false ? `Couldn't connect: ${test.text}` : test.text}</span>
            </>
          ) : null}
        </span>
        <Button onClick={cancel}>Cancel</Button>
        <Button variant="primary" disabled={busy || !id} onClick={() => void save()}>
          {isNew ? "Add provider" : "Save"}
        </Button>
      </Footer>
    </div>
  );
}

function Row({ label, htmlFor, children }: { label: string; htmlFor?: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[120px_minmax(0,1fr)] items-start gap-3 border-b border-border px-4 py-3 text-[13px] last:border-b-0 max-sm:grid-cols-1 max-sm:gap-1.5">
      {htmlFor ? (
        <label htmlFor={htmlFor} className="pt-[7px] text-text-3">
          {label}
        </label>
      ) : (
        <span className="pt-[7px] text-text-3">{label}</span>
      )}
      <div className="flex min-w-0 flex-col gap-1.5">{children}</div>
    </div>
  );
}

// ---- one provider ---------------------------------------------------------------------------------------------------

function ProviderPage({ p, info }: { p: ProviderInfo; info: AppInfo }) {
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
    const now = useApp.getState().info?.providers.find((x) => x.name === p.name) || p;
    const own = Object.fromEntries((now.own_models || []).map((m) => [m.id, ownEntry(m)]));
    const entry = { ...(own[id] || {}), ...ownEntry(fromRow(r)) };
    if (r.kind !== "chat") return update({ models: { ...own, [id]: entry } });
    setTried(id);
    if (picked.includes(id) || !(await checks.check(id))) return;
    await update({ models: { ...own, [id]: entry }, picker: [...pickerOf(now), id] });
  };
  const remove = async () => {
    if (!confirm) return setConfirm(true);
    try {
      const next = await invoke<AppInfo>("remove_provider", { provider: p.name });
      useApp.setState({ info: next });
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

// Why a model wasn't added to the picker.
function CheckFailed({ id, why, className }: { id: string; why: string; className?: string }) {
  return (
    <p role="alert" className={cn("m-0 flex items-start gap-1.5 px-3.5 py-2 text-[12.5px] text-text", className)}>
      <CircleAlert className="mt-[2px] size-3.5 shrink-0" />
      <span className="min-w-0 break-words">
        <span className="font-code">{id}</span> isn't available: {why}
      </span>
    </p>
  );
}

const Summary = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="flex min-w-0 flex-col gap-1">
    <span className="truncate text-[11.5px] text-text-3">{label}</span>
    <div className="min-w-0 truncate text-[13px]">{children}</div>
  </div>
);

// config.json's form of a model the person listed: a chat model's context window and prices per million tokens, or
// what a media model takes in and makes and its price for each use.
function ownEntry(m: OwnModel) {
  const e: Record<string, unknown> = {};
  if (m.name?.trim()) e.name = m.name.trim();
  if (m.makes) {
    e.input = m.takes || [];
    e.output = m.makes;
    if (m.price) e.price = m.price;
    return e;
  }
  if (m.context_window) e.context_window = m.context_window;
  if (m.input != null && m.output != null) e.pricing_per_million = { input: m.input, output: m.output };
  return e;
}

// A model being added or edited, as its fields read.
interface ManualRow {
  id: string;
  name: string;
  kind: string;
  takes: string[];
  makes: string;
  context: string;
  input: string;
  output: string;
  price: string;
  per: string;
}

const blankRow = (kind = "chat"): ManualRow => {
  const k = kindNamed(kind);
  return {
    id: "",
    name: "",
    kind,
    takes: k.takes || [],
    makes: k.makes || "",
    context: "",
    input: "",
    output: "",
    price: "",
    per: k.per || "run",
  };
};

// The row with another kind picked: what it takes in and makes, and the unit its price is usually in.
const withKind = (r: ManualRow, kind: string): ManualRow => {
  const k = kindNamed(kind);
  return { ...r, kind, takes: k.takes || [], makes: k.makes || "", per: k.per || r.per };
};

const toRow = (m: OwnModel): ManualRow => {
  const kind = kindOf(m.takes, m.makes);
  return {
    ...blankRow(kind),
    id: m.id,
    name: m.name || "",
    takes: m.takes || kindNamed(kind).takes || [],
    makes: m.makes || "",
    context: m.context_window ? size(m.context_window) : "",
    input: m.input != null ? String(m.input) : "",
    output: m.output != null ? String(m.output) : "",
    price: m.price ? String(m.price.usd) : "",
    per: m.price?.per || kindNamed(kind).per || "run",
  };
};

const num = (s: string) =>
  s.trim() && Number.isFinite(Number(s.trim())) && Number(s.trim()) >= 0 ? Number(s.trim()) : null;

const fromRow = (r: ManualRow): OwnModel => {
  if (r.kind === "chat")
    return {
      id: r.id.trim(),
      name: r.name,
      context_window: parseSize(r.context),
      input: num(r.input),
      output: num(r.output),
    };
  const usd = num(r.price);
  return {
    id: r.id.trim(),
    name: r.name,
    takes: r.takes,
    makes: r.makes,
    price: usd == null ? null : { usd, per: r.per },
  };
};

const KIND_OPTIONS = MODEL_KINDS.map((k) => ({ value: k.value, label: k.label }));
const UNIT_OPTIONS = UNITS.map((u) => ({ value: u, label: `per ${u}` }));

// What a model costs: a chat model's context window and prices per million tokens in and out, or a media model's
// price for each use and its unit.
function Costs({
  r,
  set,
  onBlur,
  cell,
}: {
  r: ManualRow;
  set: (r: Partial<ManualRow>) => void;
  onBlur?: () => void;
  cell: string;
}) {
  if (r.kind === "chat")
    return (
      <>
        <input
          className={cn(cell, "w-[64px] tabular-nums")}
          placeholder="Context"
          aria-label="Context window"
          value={r.context}
          onChange={(e) => set({ context: e.target.value })}
          onBlur={onBlur}
        />
        <input
          className={cn(cell, "w-[64px] tabular-nums")}
          placeholder="In $/1M"
          aria-label="Input price per million tokens"
          value={r.input}
          onChange={(e) => set({ input: e.target.value })}
          onBlur={onBlur}
        />
        <input
          className={cn(cell, "w-[64px] tabular-nums")}
          placeholder="Out $/1M"
          aria-label="Output price per million tokens"
          value={r.output}
          onChange={(e) => set({ output: e.target.value })}
          onBlur={onBlur}
        />
      </>
    );
  const units = UNIT_OPTIONS.some((u) => u.value === r.per)
    ? UNIT_OPTIONS
    : [...UNIT_OPTIONS, { value: r.per, label: `per ${r.per}` }];
  return (
    <>
      <input
        className={cn(cell, "w-[64px] tabular-nums")}
        placeholder="$"
        aria-label="Price in US dollars"
        value={r.price}
        onChange={(e) => set({ price: e.target.value })}
        onBlur={onBlur}
      />
      <Select
        size="sm"
        label="What the price is for"
        value={r.per}
        onChange={(per) => {
          set({ per });
        }}
        options={units}
        className="w-[136px] shrink-0"
      />
    </>
  );
}

// A row to add a model: what it does first, then its ID and what it costs.
function AddModel({
  lead,
  busy,
  onAdd,
  className,
}: {
  lead?: string;
  busy: (id: string) => boolean;
  onAdd: (r: ManualRow) => Promise<unknown>;
  className?: string;
}) {
  const [row, setRow] = useState<ManualRow>(blankRow());
  const id = row.id.trim();
  const set = (r: Partial<ManualRow>) => setRow((x) => ({ ...x, ...r }));
  const add = async () => {
    if (!id || busy(id)) return;
    setRow(blankRow(row.kind));
    await onAdd({ ...row, id });
  };
  const cell = "field min-w-0 py-[5px] text-[12.5px] text-text";
  return (
    <div className={cn("flex flex-wrap items-center gap-2 bg-side px-3.5 py-2", className)}>
      {lead && <span className="shrink-0 text-[12.5px] text-text-3">{lead}</span>}
      <Select
        size="sm"
        label="What the model does"
        value={row.kind}
        onChange={(k) => setRow((x) => withKind(x, k))}
        options={KIND_OPTIONS}
        className="w-[136px] shrink-0"
      />
      <input
        className={cn(cell, "min-w-[140px] flex-1 font-code text-[12px]")}
        placeholder="model id, like acme/private-model"
        aria-label="A model to add"
        value={row.id}
        onChange={(e) => set({ id: e.target.value })}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            void add();
          }
        }}
        spellCheck={false}
      />
      <Costs r={row} set={set} cell={cell} />
      <Button size="sm" disabled={!id || busy(id)} onClick={() => void add()}>
        {busy(id) ? <LoaderCircle className="animate-spin" /> : <Plus />}
        {busy(id) ? "Checking" : "Add model"}
      </Button>
    </div>
  );
}

// The models of a provider whose list the person keeps: each saved when its field loses focus.
function ManualModels({
  p,
  picked,
  checks,
  onSave,
}: {
  p: ProviderInfo;
  picked: string[];
  checks: ReturnType<typeof useModelCheck>;
  onSave: (entry: Record<string, unknown>) => Promise<void>;
}) {
  const [rows, setRows] = useState<ManualRow[]>(() => (p.own_models || []).map(toRow));
  const saved = useRef(JSON.stringify(rows));
  useEffect(() => {
    const next = (p.own_models || []).map(toRow);
    saved.current = JSON.stringify(next);
    setRows(next);
  }, [p.own_models]);

  const commit = (next: ManualRow[], pick: string[] = picked) => {
    const clean = next.filter((r) => r.id.trim());
    if (JSON.stringify(clean) === saved.current && pick === picked) return;
    const models: Record<string, unknown> = {};
    for (const r of clean) models[r.id.trim()] = ownEntry(fromRow(r));
    const ids = clean.filter((r) => r.kind === "chat").map((r) => r.id.trim());
    void onSave({ models, picker: pick.filter((x) => ids.includes(x)) });
  };
  const set = (i: number, r: Partial<ManualRow>) => setRows((rs) => rs.map((x, j) => (j === i ? { ...x, ...r } : x)));
  // A model is listed at once; a chat model is ticked for the picker once its test request answers.
  const addModel = async (r: ManualRow) => {
    if (rows.some((x) => x.id.trim() === r.id)) return;
    const next = [...rows, r];
    setRows(next);
    commit(next);
    if (r.kind === "chat" && (await checks.check(r.id))) commit(next, [...picked, r.id]);
  };
  const togglePick = async (id: string) => {
    if (picked.includes(id)) {
      checks.forget(id);
      return commit(
        rows,
        picked.filter((x) => x !== id),
      );
    }
    if (await checks.check(id)) commit(rows, [...picked, id]);
  };
  const cell = "field min-w-0 py-[5px] text-[12.5px] text-text";
  const grid = "grid grid-cols-[22px_minmax(0,1.3fr)_136px_minmax(0,1fr)_minmax(0,auto)_28px] items-center gap-2";
  return (
    <div className="flex flex-col gap-2">
      <Help>
        Leeway won't ask {p.custom ? "the endpoint" : providerName(p)} for its models. Use this when it has no model
        list, or lists more than your team may use.
      </Help>
      <div className="flex flex-col overflow-hidden rounded-md border border-border">
        <div
          className={cn(
            grid,
            "border-b border-border bg-side px-3.5 py-2 text-[11px] font-semibold uppercase tracking-[.06em] text-text-3",
          )}
        >
          <span />
          <span>Model ID</span>
          <span>Does</span>
          <span>Name in the picker</span>
          <span>Context and price</span>
          <span />
        </div>
        {rows.map((r, i) => (
          <div key={i} className="border-b border-border bg-bg">
            <div className={cn(grid, "px-3.5 py-2")}>
              {r.kind !== "chat" ? (
                <span />
              ) : checks.checking.includes(r.id.trim()) ? (
                <LoaderCircle className="size-[13px] animate-spin text-text-3" aria-label={`Checking ${r.id}`} />
              ) : (
                <input
                  type="checkbox"
                  checked={picked.includes(r.id.trim())}
                  aria-label={`Show ${r.id} in the model picker`}
                  onChange={() => void togglePick(r.id.trim())}
                />
              )}
              <input
                className={cn(cell, "font-code")}
                aria-label="Model ID"
                value={r.id}
                onChange={(e) => set(i, { id: e.target.value })}
                onBlur={() => commit(rows)}
                spellCheck={false}
              />
              <Select
                size="sm"
                label={`What ${r.id} does`}
                value={r.kind}
                onChange={(k) => {
                  const next = rows.map((x, j) => (j === i ? withKind(x, k) : x));
                  setRows(next);
                  commit(next);
                }}
                options={KIND_OPTIONS}
                className="w-full"
              />
              <input
                className={cell}
                placeholder="Display name"
                aria-label="Name in the picker"
                value={r.name}
                onChange={(e) => set(i, { name: e.target.value })}
                onBlur={() => commit(rows)}
              />
              <span className="flex items-center gap-2">
                <Costs
                  r={r}
                  set={(x) => {
                    set(i, x);
                    // A unit is picked, not typed, so it is saved at once.
                    if (x.per) commit(rows.map((y, j) => (j === i ? { ...y, ...x } : y)));
                  }}
                  onBlur={() => commit(rows)}
                  cell={cell}
                />
              </span>
              <Button
                variant="ghost"
                size="act"
                aria-label={`Remove ${r.id}`}
                onClick={() => {
                  const next = rows.filter((_, j) => j !== i);
                  setRows(next);
                  commit(next);
                }}
              >
                <X />
              </Button>
            </div>
            {checks.failed[r.id.trim()] && (
              <CheckFailed id={r.id.trim()} why={checks.failed[r.id.trim()]} className="pl-[42px] pt-0" />
            )}
          </div>
        ))}
        {!rows.length && (
          <p className="m-0 border-b border-border px-3.5 py-3 text-[12.5px] text-text-3">
            No models yet. Add the IDs the endpoint takes.
          </p>
        )}
        <AddModel busy={(id) => checks.checking.includes(id)} onAdd={addModel} />
      </div>
      <Help>
        Leave a detail empty and Leeway fills it in when it knows the model, like the context window and prices of
        Claude Opus. Prices need both in and out.
      </Help>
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
const MAKERS = [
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
function popular(all: ModelDetail[], picked: string[]): ModelDetail[] | null {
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

// Where a model's details came from, in words.
const sourceName = (s: string) =>
  ({ api: "the provider's API", "built-in": "Leeway", config: "your settings" })[s] || s;

// A media model's price for each use: "$0.025 per image".
const unitPrice = (m: Pick<ModelDetail, "price">) => (m.price ? `${usd(m.price.usd)} per ${m.price.per}` : "");

// The columns of a provider's model list: model, what it does, context, price, abilities.
const ROW_GRID =
  "grid min-w-0 flex-1 grid-cols-[minmax(0,1fr)_128px_64px_128px_64px] gap-3 max-sm:grid-cols-[minmax(0,1fr)_64px]";

function Fact({ k, v }: { k: string; v: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col">
      <dt className="text-[11.5px] text-text-3">{k}</dt>
      <dd className="m-0 truncate">{v}</dd>
    </div>
  );
}
