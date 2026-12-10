//! `leeway providers`, `leeway models` and `leeway tiers`.

use leeway_core::catalog::{self, Fetch, ModelInfo, Tier, TierModel};
use leeway_core::config::{home, Config};
use leeway_core::plugin::Registry;
use serde_json::{json, Value};

/// Whether a provider is ready to use here: its key is set, or it needs none of its own.
pub fn key_state(meta: &catalog::ProviderMeta) -> &'static str {
    match meta.auth.as_str() {
        "account" => "account sign-in",
        "cloud" => "cloud sign-in",
        _ => match meta.key_env.as_deref() {
            Some(env) if leeway_providers::http::api_key(env).is_some() => "key set",
            Some(_) if meta.auth == "optional-key" => "no key needed",
            Some(_) => "no key",
            None => "",
        },
    }
}

pub fn providers(r: &Registry, cfg: &Config) {
    let list = catalog::providers(r);
    let w = list.iter().map(|p| p.name.len()).max().unwrap_or(8).max(8);
    println!("{:<w$}  {:<28}  {:<30}  default model", "provider", "service", "sign-in");
    for p in &list {
        let mark = if p.name == cfg.provider { "*" } else { " " };
        let key = match (key_state(p), &p.key_env) {
            ("key set" | "no key", Some(env)) => format!("{} ({env})", key_state(p)),
            (s, _) => s.to_string(),
        };
        println!(
            "{:<w$}{mark} {:<28}  {:<30}  {}",
            p.name,
            truncate(&p.label, 28),
            key,
            p.default_model.as_deref().unwrap_or("(pick one: leeway models NAME)")
        );
    }
    println!("\n* the provider new sessions use. `leeway models NAME` lists a provider's models.");
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n - 1).collect::<String>() + "…"
    }
}

fn tokens(n: Option<u64>) -> String {
    match n {
        None => "-".into(),
        Some(n) if n >= 1_000_000 && n % 1_000_000 == 0 => format!("{}M", n / 1_000_000),
        Some(n) if n >= 1_000_000 => format!("{:.2}M", n as f64 / 1e6),
        Some(n) if n >= 1000 => format!("{}k", (n as f64 / 1000.0).round() as u64),
        Some(n) => n.to_string(),
    }
}

fn price(x: f64) -> String {
    let m = x * 1e6;
    if m >= 10.0 {
        format!("{m:.0}")
    } else if m >= 0.1 {
        format!("{m:.2}")
    } else {
        format!("{m:.3}")
    }
}

fn abilities(m: &ModelInfo) -> String {
    let mut a = vec![];
    if m.reasoning == Some(true) {
        a.push("reasons");
    }
    if m.tools == Some(true) {
        a.push("tools");
    }
    if m.vision == Some(true) {
        a.push("images");
    }
    a.join(", ")
}

pub fn models(r: &Registry, cfg: &Config, provider: Option<&str>, model: Option<&str>, refresh: bool, json_out: bool) -> anyhow::Result<i32> {
    let provider = provider.unwrap_or(&cfg.provider);
    let fetch = if refresh { Fetch::Always } else { Fetch::IfStale };
    let _ = leeway_providers::models::refresh_models_dev(refresh);
    let list = catalog::models(r, cfg, provider, fetch)?;
    if let Some(id) = model {
        let Some(m) = list.models.iter().find(|m| m.id == id) else {
            eprintln!("{provider} has no model {id:?} in its list; `leeway models {provider}` shows them");
            return Ok(1);
        };
        if json_out {
            println!("{}", serde_json::to_string_pretty(&catalog::to_display(m))?);
        } else {
            print_model(m);
        }
        return Ok(0);
    }
    if json_out {
        let v = json!({
            "provider": list.provider,
            "fetched_at": list.fetched_at,
            "error": list.error,
            "models": list.models.iter().map(catalog::to_display).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(0);
    }
    let meta = r.provider_meta(provider).unwrap_or_default();
    match (list.fetched_at, meta.lists_models) {
        (Some(at), _) => println!("{} ({provider}): {} models, list fetched {}", meta.label, list.models.len(), ago(at)),
        (None, true) => println!("{} ({provider}): {} models known; the list hasn't been fetched", meta.label, list.models.len()),
        (None, false) => println!("{} ({provider}): {} models known (its API doesn't list models)", meta.label, list.models.len()),
    }
    if let Some(e) = &list.error {
        println!("Couldn't fetch the list: {}", truncate(e.lines().next().unwrap_or(""), 200));
    }
    let w = list.models.iter().map(|m| m.id.chars().count()).max().unwrap_or(5).clamp(5, 48);
    println!("\n{:<w$}  {:>7}  {:>7}  {:>8}  {:>8}  abilities", "model", "context", "output", "in $/M", "out $/M");
    for m in &list.models {
        let (i, o) = m.pricing.as_ref().map(|p| (price(p.input), price(p.output))).unwrap_or(("-".into(), "-".into()));
        println!(
            "{:<w$}  {:>7}  {:>7}  {:>8}  {:>8}  {}",
            truncate(&m.id, w),
            tokens(m.context_window),
            tokens(m.max_output_tokens),
            i,
            o,
            abilities(m)
        );
    }
    println!("\nPrices are list prices in USD per million tokens. `leeway models {provider} MODEL` shows one model.");
    Ok(0)
}

fn ago(at: f64) -> String {
    let s = (leeway_core::util::now() - at).max(0.0) as u64;
    match s {
        0..=89 => "just now".into(),
        90..=5399 => format!("{} minutes ago", (s + 30) / 60),
        5400..=129_599 => format!("{} hours ago", (s + 1800) / 3600),
        _ => format!("{} days ago", (s + 43_200) / 86_400),
    }
}

fn print_model(m: &ModelInfo) {
    println!("{}", m.id);
    if let Some(n) = &m.name {
        println!("  name            {n}");
    }
    println!("  context window  {}", m.context_window.map(leeway_core::meter::group).unwrap_or("unknown".into()));
    println!("  max output      {}", m.max_output_tokens.map(leeway_core::meter::group).unwrap_or("unknown".into()));
    let yn = |b: Option<bool>| match b {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    };
    println!("  reasons         {}", yn(m.reasoning));
    println!("  calls tools     {}", yn(m.tools));
    println!("  reads images    {}", yn(m.vision));
    match &m.pricing {
        Some(p) => {
            let mut line = format!("  price per 1M    in ${}  cached ${}  out ${}", price(p.input), price(p.cached_input), price(p.output));
            if let Some(w) = p.cache_write {
                line.push_str(&format!("  cache write ${}", price(w)));
            }
            println!("{line}");
            if let (Some(l), Some(above)) = (&p.long, p.long_above) {
                println!("  above {} in    in ${}  out ${}", tokens(Some(above)), price(l.input), price(l.output));
            }
        }
        None => println!("  price           unknown (set pricing_per_million under providers in config.json)"),
    }
    if let Some(d) = &m.description {
        println!("  {}", truncate(d, 300));
    }
    if !m.sources.is_empty() {
        println!("  details from    {}", m.sources.join(", "));
    }
}

/// `leeway tiers [TIER [MODEL] [--clear]]`: show the tiers, or set or clear one in ~/.leeway/config.json.
pub fn tiers(r: &Registry, cfg: &Config, tier: Option<&str>, model: Option<&str>, clear: bool) -> anyhow::Result<i32> {
    let names = r.provider_names();
    let Some(t) = tier else {
        println!("Subagents run on the model of the tier the main agent asks for:");
        for t in Tier::ALL {
            let c = catalog::resolve_tier(cfg, t, &names);
            let state = if c.assigned { String::new() } else { "  (not set: the session's own model)".into() };
            println!("  {:<14} {}/{}{state}", t.label(), c.provider, c.model);
        }
        println!("\nSet one with `leeway tiers fast PROVIDER/MODEL`, clear it with `leeway tiers fast --clear`.");
        return Ok(0);
    };
    let t = Tier::parse(t).ok_or_else(|| anyhow::anyhow!("unknown tier {t:?}; use fast, standard or deep"))?;
    let value = match (model, clear) {
        (_, true) => None,
        (Some(m), false) => {
            let (p, id) = catalog::split_model(m, &cfg.provider, &names);
            if !m.contains('/') || !names.contains(&p) {
                anyhow::bail!("give the model as PROVIDER/MODEL, with a provider from `leeway providers`");
            }
            Some(TierModel { model: format!("{p}/{id}"), reasoning_effort: None })
        }
        (None, false) => anyhow::bail!("name a model (PROVIDER/MODEL), or --clear"),
    };
    let path = home().join("config.json");
    let mut layer = Config::read_layer(&path)?;
    let obj = layer.as_object_mut().expect("a config layer is an object");
    let mut tiers: catalog::ModelTiers = obj.get("model_tiers").cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
    tiers.set(t, value.clone());
    if tiers.is_empty() {
        obj.remove("model_tiers");
    } else {
        obj.insert("model_tiers".into(), serde_json::to_value(&tiers)?);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, serde_json::to_string_pretty(&Value::Object(std::mem::take(obj)))? + "\n")?;
    match value {
        Some(v) => println!("{} now uses {} (in {}).", t.label(), v.model, path.display()),
        None => println!("{} cleared; it uses the session's own model.", t.label()),
    }
    Ok(0)
}
