//! The providers that make media, and reaching one.

use super::*;

/// How `provider` is reached for media: its protocol, address, key and headers, as its other calls reach it.
pub fn endpoint(config: &Config, provider: &str) -> Result<Endpoint, String> {
    let (_, f) = crate::all(config)
        .into_iter()
        .find(|(n, _)| n == provider)
        .ok_or_else(|| format!("There is no provider {provider:?}."))?;
    let label = if f.meta.label.is_empty() { provider.to_string() } else { f.meta.label.clone() };
    let entry = catalog::provider_entry(config, provider);
    let protocol = Protocol::of(provider, &f.meta.kind, entry.as_ref().and_then(|e| e.media_api.as_deref()))
        .ok_or_else(|| format!("{label} makes no media here."))?;
    let (c, _) = crate::reach(config, provider).ok_or_else(|| format!("There is no provider {provider:?}."))?;
    let mut base = c.api_base.clone().or_else(|| f.meta.api_base.clone()).unwrap_or_else(|| protocol.base().into());
    if protocol == Protocol::Gemini {
        // Google's chat preset is its OpenAI-compatible address; media goes to the API itself.
        base = base.trim_end_matches('/').trim_end_matches("/openai").to_string();
    }
    let key_env = c.api_key_env.clone().or_else(|| f.meta.key_env.clone()).unwrap_or_default();
    let auth = crate::helper::Auth::new(&c, key_env);
    let key = auth.key().map_err(|e| e.to_string())?.unwrap_or_default();
    if key.trim().is_empty() && f.meta.auth != "optional-key" {
        return Err(format!("There's no {label} API key yet. Add one in Settings > Providers."));
    }
    let extra = auth.headers().map_err(|e| e.to_string())?;
    Ok(Endpoint { protocol, name: label, base: base.trim_end_matches('/').to_string(), key, extra })
}

/// Configured media protocol, without resolving a credential or asking the provider.
pub fn protocol_of(config: &Config, provider: &str) -> Option<Protocol> {
    let (_, f) = crate::all(config).into_iter().find(|(n, _)| n == provider)?;
    let entry = catalog::provider_entry(config, provider);
    Protocol::of(provider, &f.meta.kind, entry.as_ref().and_then(|e| e.media_api.as_deref()))
}

/// The providers that can make media, by name and label, in the order they are registered: those Leeway knows media
/// models of, and any whose config.json entry lists one or names its media API.
pub fn providers(config: &Config) -> Vec<(String, String)> {
    let entries = catalog::provider_entries(config);
    crate::all(config)
        .into_iter()
        .filter(|(name, f)| {
            let entry = entries.iter().find(|e| &e.name == name);
            let api = entry.and_then(|e| e.media_api.as_deref());
            Protocol::of(name, &f.meta.kind, api).is_some()
                && (known(name).is_some()
                    || api.is_some()
                    || entry.is_some_and(|e| e.models.iter().any(|m| !m.is_chat())))
        })
        .map(|(name, f)| {
            let label = if f.meta.label.is_empty() { name.clone() } else { f.meta.label.clone() };
            (name, label)
        })
        .collect()
}

/// `provider`'s media models, from the same list as its chat models (see [`catalog::models`]): what its API lists
/// (with `ask`, when the cached list is more than a day old), Leeway's notes, models.dev, then its config.json
/// entry, which wins. A chat model that also watches video is one of them.
pub fn models(config: &Config, provider: &str, ask: bool) -> Vec<ModelInfo> {
    let Some((_, f)) = crate::all(config).into_iter().find(|(n, _)| n == provider) else { return vec![] };
    let fetch = if ask { catalog::Fetch::IfStale } else { catalog::Fetch::Never };
    catalog::models_of(&f, config, provider, fetch)
        .models
        .into_iter()
        .filter(|m| {
            Kind::ALL.iter().any(|k| k.fits(m.input.as_deref().unwrap_or(&[]), m.output.as_deref().unwrap_or("")))
        })
        .collect()
}

/// The names of `provider`'s media models that do `kind`.
pub fn models_for(config: &Config, provider: &str, kind: Kind, ask: bool) -> Vec<String> {
    models(config, provider, ask)
        .into_iter()
        .filter(|m| kind.fits(m.input.as_deref().unwrap_or(&[]), m.output.as_deref().unwrap_or("")))
        .map(|m| m.id)
        .collect()
}

/// The kinds `provider` makes, from its media models.
pub fn kinds_of(config: &Config, provider: &str) -> Vec<Kind> {
    let models = models(config, provider, false);
    Kind::ALL
        .into_iter()
        .filter(|k| models.iter().any(|m| k.fits(m.input.as_deref().unwrap_or(&[]), m.output.as_deref().unwrap_or(""))))
        .collect()
}
