// Settings > Providers: the providers the person has set up, a page for each, and a way to add more.
//
// The list shows only providers the person added: settings of their own, or a key or sign-in saved for that provider. "Add provider" offers a custom endpoint (any address that speaks the OpenAI or Anthropic API) and the services
// Leeway knows; both open one form: name, the API it speaks, base URL, key, extra headers, and whether to discover the
// models or enter them by hand. Everything here is written to `providers.NAME` in config.json at once, keys to Leeway's
// key store. On a provider's page, ticked models are the ones the message box's picker offers, and opening a model
// shows its details. A model joins the picker only once a tiny test request to it answers (`check_model`).
import { useApp } from "@/store/app";
import { useProviderPage } from "./sections";
import { ProviderList, AddProvider } from "./ProviderList";
import { ProviderForm } from "./ProviderForm";
import { ProviderPage } from "./ProviderPage";

export function ProvidersPane() {
  const info = useApp((s) => s.info);
  const { provider, adding, form } = useProviderPage();
  if (!info) return null;
  if (form) return <ProviderForm key={form.name || "new"} name={form.name} info={info} />;
  if (adding) return <AddProvider info={info} />;
  const p = provider ? info.providers.find((x) => x.name === provider) : null;
  return p ? <ProviderPage key={p.name} p={p} info={info} /> : <ProviderList info={info} />;
}
