// Settings > Providers: the form that adds or changes a provider (name, API, base URL, key, headers, models).
import { Lock, LockOpen, Plus, X } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/misc";
import { Tip } from "@/components/ui/tip";
import { invoke } from "@/lib/transport";
import type { AppInfo } from "@/lib/types";
import { toast } from "@/store/toast";
import { providerName } from "./ModelPane";
import { useProviderPage } from "./sections";
import { KINDS, kindLabel, type Edit, saveProvider, BackLink, Dot } from "./providerParts";
import { SettingsFieldRow, SettingsFormFooter } from "./formParts";
import { AccountLine } from "./ProviderPage";

export interface HeaderRow {
  name: string;
  value: string;
  // Kept in Leeway's key store, with config.json naming it as $NAME.
  secret: boolean;
  // A secret already saved: its value is the $NAME that reads it.
  saved: boolean;
}

export const slug = (s: string) =>
  s
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 40);

export function ProviderForm({ name, info }: { name: string | null; info: AppInfo }) {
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
        <SettingsFieldRow label="Name" htmlFor="pf-name">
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
        </SettingsFieldRow>
        <SettingsFieldRow label="Speaks">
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
        </SettingsFieldRow>
        <SettingsFieldRow label="Base URL" htmlFor="pf-base">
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
        </SettingsFieldRow>
        {account ? (
          <AccountLine info={info} />
        ) : (
          <SettingsFieldRow label="API key" htmlFor="pf-key">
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
          </SettingsFieldRow>
        )}
        {!account && (
          <SettingsFieldRow label="Headers">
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
          </SettingsFieldRow>
        )}
        {canList && (
          <SettingsFieldRow label="Models">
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
          </SettingsFieldRow>
        )}
        {ownListUrl && (
          <SettingsFieldRow label="Models URL" htmlFor="pf-models-url">
            <input
              id="pf-models-url"
              className="field w-full font-code text-[12.5px] text-text [font-variant-ligatures:none]"
              placeholder={`${(base.trim() || p?.api_base || "https://llm.example.com/v1").replace(/\/+$/, "")}/models`}
              value={modelsUrl}
              onChange={(e) => setModelsUrl(e.target.value)}
              spellCheck={false}
            />
          </SettingsFieldRow>
        )}
      </div>
      <SettingsFormFooter>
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
      </SettingsFormFooter>
    </div>
  );
}
