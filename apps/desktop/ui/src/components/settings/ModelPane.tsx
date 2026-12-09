import { useFormContext } from "react-hook-form";
import { Button } from "@/components/ui/button";
import { WEB } from "@/lib/transport";
import { invoke } from "@/lib/transport";
import { useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { keyEnvFor, type Form } from "./form";
import { Field, Help } from "./parts";

const WORDS: Record<string, string> = { saved: "saved in the app", environment: "from the environment", missing: "not set" };

async function signIn() {
  try {
    const url = await invoke<string | null>("chatgpt_login");
    const info = useApp.getState().info;
    if (info) useApp.setState({ info: { ...info, chatgpt: { ...(info.chatgpt || {}), signing_in: true } } });
    if (url && WEB) toast("If no browser tab opened, check the terminal where leeway serve runs.", 8000);
  } catch (e) {
    toast(String(e), 8000);
  }
}

async function signOut() {
  try {
    const a = await invoke<Record<string, unknown>>("chatgpt_logout");
    const info = useApp.getState().info;
    if (info) useApp.setState({ info: { ...info, chatgpt: a } });
    toast("Signed out of ChatGPT.");
  } catch (e) {
    toast(String(e), 8000);
  }
}

export function ModelPane({ onClearKey }: { onClearKey: () => void }) {
  const info = useApp((s) => s.info);
  const { register, watch } = useFormContext<Form>();
  const provider = watch("provider");
  const keyEnv = watch("api_key_env");
  if (!info) return null;
  const p = info.providers.find((x) => x.name === provider);
  const account = p?.auth === "account";
  const env = keyEnvFor(info, provider, keyEnv);
  const st = info.keys?.[env] || "missing";
  const cloud = p?.auth === "cloud" ? ", or your cloud sign-in" : "";
  const a = info.chatgpt || {};
  return (
    <div className="flex flex-col gap-3.5">
      <Help>
        These apply to new sessions, on top of <code className="font-code text-[12px]">{info.home}/config.json</code>. A resumed session keeps the settings it was
        started with. To switch the open session's model, use the picker beside Send.
      </Help>
      <div className="grid grid-cols-2 gap-x-3.5 gap-y-3 max-sm:grid-cols-1">
        <Field label="Provider">
          <select className="field text-text" {...register("provider")}>
            {info.providers.map((x) => (
              <option key={x.name} value={x.name}>
                {x.label && x.label !== x.name ? `${x.label} (${x.name})` : x.name}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Model">
          <input className="field text-text" spellCheck={false} placeholder={p?.default_model ? `default: ${p.default_model}` : "model name"} {...register("model")} />
        </Field>
        {account ? (
          <div className="col-span-2 flex items-center gap-2.5 rounded-md border border-border px-3 py-2.5 max-sm:col-span-1">
            <span className="flex-1 text-[12.5px] text-text-2">
              {a.signing_in
                ? "Waiting for you to finish signing in, in the browser…"
                : a.signed_in
                  ? `Signed in to ChatGPT as ${a.label}. Sessions use your ChatGPT plan.`
                  : "Not signed in. Sessions use your ChatGPT plan once you sign in."}
            </span>
            {a.signed_in ? (
              <Button variant="danger" onClick={() => void signOut()}>
                Sign out
              </Button>
            ) : (
              <Button variant="primary" disabled={!!a.signing_in} onClick={() => void signIn()}>
                Sign in with ChatGPT
              </Button>
            )}
          </div>
        ) : (
          <Field label="API key" wide extra={<span className="font-normal text-text-3">({env}: {WORDS[st] || st}{cloud})</span>}>
            <input className="field text-text" type="password" autoComplete="off" placeholder="Leave empty to keep the current key" {...register("key")} />
          </Field>
        )}
        <Field label="API base URL">
          <input className="field text-text" placeholder="provider default" spellCheck={false} {...register("api_base")} />
        </Field>
        {!account && (
          <Field label="Key variable">
            <input className="field text-text" placeholder="provider default" spellCheck={false} {...register("api_key_env")} />
          </Field>
        )}
        <Field label="Reasoning effort">
          <select className="field text-text" {...register("reasoning_effort")}>
            <option value="">config default</option>
            <option value="low">low</option>
            <option value="medium">medium</option>
            <option value="high">high</option>
          </select>
        </Field>
        <Field label="Stop at cost (USD)">
          <input className="field text-text" type="number" min="0" step="0.5" placeholder="no limit" {...register("max_cost")} />
        </Field>
      </div>
      {!account && (
        <Button variant="link" className="self-start" disabled={st !== "saved"} onClick={onClearKey}>
          Remove saved key
        </Button>
      )}
    </div>
  );
}
