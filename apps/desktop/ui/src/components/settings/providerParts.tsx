// Settings > Providers: what its screens share (sizes and prices as shown, a provider's status, saving a provider,
// the model check, the footer and rows).
import { ArrowLeft, CircleAlert } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/cn";
import { invoke, WEB } from "@/lib/transport";
import type { AppInfo, ModelDetail, ProviderInfo } from "@/lib/types";
import { useApp } from "@/store/app";
import { toast } from "@/store/toast";

export function size(n?: number | null) {
  if (n == null) return "";
  if (n >= 1e6) return `${+(n / 1e6).toFixed(2)}M`;
  if (n >= 1000) return `${Math.round(n / 1000)}k`;
  return String(n);
}

// "128k", "1M", "200000" -> a number of tokens.
export function parseSize(s: string): number | null {
  const m = s
    .trim()
    .toLowerCase()
    .replace(/[,_\s]/g, "")
    .match(/^(\d+(?:\.\d+)?)([km]?)$/);
  if (!m) return null;
  return Math.round(Number(m[1]) * (m[2] === "m" ? 1e6 : m[2] === "k" ? 1000 : 1));
}

export function usd(n?: number) {
  if (n == null) return "";
  return `$${n >= 10 ? n.toFixed(0) : n >= 0.1 ? n.toFixed(2) : n.toFixed(3)}`;
}

export const host = (url?: string | null) => (url || "").replace(/^[a-z]+:\/\//i, "").replace(/\/+$/, "");

// The APIs a custom endpoint can speak, and what Leeway calls on each.
export const KINDS = [
  { value: "openai-chat", label: "OpenAI Chat Completions", short: "Chat Completions", calls: "/chat/completions" },
  { value: "openai-responses", label: "OpenAI Responses", short: "Responses", calls: "/responses" },
  { value: "anthropic", label: "Anthropic Messages", short: "Anthropic Messages", calls: "/messages" },
] as const;
export const kindLabel = (k?: string) =>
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
export function signInText(p: ProviderInfo) {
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
export function shortStatus(p: ProviderInfo, info: AppInfo): { ready: boolean; text: string } {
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
export const pickerOf = (p: ProviderInfo) => p.picker ?? (p.default_model ? [p.default_model] : []);

// The test request a model gets before it joins the picker: which ones are being asked, and why the ones that
// didn't answer failed. `check(id)` resolves true when the model answered.
export function useModelCheck(provider: string) {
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

export interface Edit {
  name: string;
  original?: string;
  entry: Record<string, unknown>;
  key?: string;
  secret_headers?: Record<string, string>;
}

export async function saveProvider(edit: Edit): Promise<AppInfo> {
  const info = await invoke<AppInfo>("save_provider", { ...edit });
  useApp.setState({ info });
  return info;
}

// The settings footer, which the add and edit forms fill with their own buttons.
export function Footer({ children }: { children: ReactNode }) {
  const [el, setEl] = useState<HTMLElement | null>(null);
  useEffect(() => setEl(document.getElementById("settings-footer")), []);
  return el ? createPortal(children, el) : null;
}

export async function chatgptSignIn() {
  try {
    const url = await invoke<string | null>("chatgpt_login");
    const info = useApp.getState().info;
    if (info) useApp.setState({ info: { ...info, chatgpt: { ...(info.chatgpt || {}), signing_in: true } } });
    if (url && WEB) toast("If no browser tab opened, check the terminal where leeway serve runs.", 8000);
  } catch (e) {
    toast(String(e), 8000);
  }
}

export async function chatgptSignOut() {
  try {
    const a = await invoke<Record<string, unknown>>("chatgpt_logout");
    const info = useApp.getState().info;
    if (info) useApp.setState({ info: { ...info, chatgpt: a } });
    toast("Signed out of ChatGPT.");
  } catch (e) {
    toast(String(e), 8000);
  }
}

export const BackLink = ({ children, onClick }: { children: ReactNode; onClick: () => void }) => (
  <Button variant="ghost" className="-ml-2 self-start py-[5px] pl-1.5 pr-[9px] text-text-3" onClick={onClick}>
    <ArrowLeft />
    {children}
  </Button>
);

export const Dot = ({ on }: { on: boolean }) => (
  <span className={cn("size-1.5 shrink-0 rounded-full", on ? "bg-text" : "border border-text-3")} />
);

// ---- the list -------------------------------------------------------------------------------------------------------

export function Row({ label, htmlFor, children }: { label: string; htmlFor?: string; children: ReactNode }) {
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

// Why a model wasn't added to the picker.
export function CheckFailed({ id, why, className }: { id: string; why: string; className?: string }) {
  return (
    <p role="alert" className={cn("m-0 flex items-start gap-1.5 px-3.5 py-2 text-[12.5px] text-text", className)}>
      <CircleAlert className="mt-[2px] size-3.5 shrink-0" />
      <span className="min-w-0 break-words">
        <span className="font-code">{id}</span> isn't available: {why}
      </span>
    </p>
  );
}

export const Summary = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="flex min-w-0 flex-col gap-1">
    <span className="truncate text-[11.5px] text-text-3">{label}</span>
    <div className="min-w-0 truncate text-[13px]">{children}</div>
  </div>
);

export function Line({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[120px_minmax(0,1fr)] items-center gap-3 border-b border-border px-4 py-2.5 text-[13px] last:border-b-0 max-sm:grid-cols-1 max-sm:gap-1">
      <span className="text-text-3">{label}</span>
      <div className="min-w-0">{children}</div>
    </div>
  );
}

export const yes = (b?: boolean) => (b == null ? "unknown" : b ? "yes" : "no");

// Where a model's details came from, in words.
export const sourceName = (s: string) =>
  ({ api: "the provider's API", "built-in": "Leeway", config: "your settings" })[s] || s;

// A media model's price for each use: "$0.025 per image".
export const unitPrice = (m: Pick<ModelDetail, "price">) => (m.price ? `${usd(m.price.usd)} per ${m.price.per}` : "");

// The columns of a provider's model list: model, what it does, context, price, abilities.
export const ROW_GRID =
  "grid min-w-0 flex-1 grid-cols-[minmax(0,1fr)_128px_64px_128px_64px] gap-3 max-sm:grid-cols-[minmax(0,1fr)_64px]";

export function Fact({ k, v }: { k: string; v: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col">
      <dt className="text-[11.5px] text-text-3">{k}</dt>
      <dd className="m-0 truncate">{v}</dd>
    </div>
  );
}
