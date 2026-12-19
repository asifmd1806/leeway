//! Settings > Studio's media models: for each kind of media, the provider and model it is made with. Providers and
//! their keys and models live in Settings > Providers (see [`leeway_providers::media`]); Studio only picks.
//!
//! Kept in Studio's settings file as `media`: each kind's id to its pick, `provider` (a provider's name), `model` and,
//! to speak, `voice`. A kind with no pick is made with the first provider that has a key and a model for it.

use leeway_core::config::Config;
use leeway_studio::media::{self as m, Endpoint, Kind, Protocol, Use};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// One kind's pick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pick {
    pub provider: String,
    pub model: String,
    pub voice: String,
}

fn kept() -> Map<String, Value> {
    let mut k = leeway_workbench::kept_settings(crate::NAME);
    if migrate(&mut k) {
        let _ = save(&k);
    }
    k
}

fn save(k: &Map<String, Value>) -> Result<(), String> {
    let path = leeway_workbench::settings_path(crate::NAME);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, serde_json::to_string_pretty(k).map_err(|e| e.to_string())? + "\n").map_err(|e| e.to_string())
}

/// The name a service Studio once knew by its own id has as a provider.
fn provider_name(old: &str) -> &str {
    match old {
        "openai" => "openai-responses",
        other => other,
    }
}

/// Studio's speech settings from before media providers: each of hearing and speaking ran through one named service's
/// API or on this computer. A service becomes a pick; the rest is dropped. Answers whether anything changed.
fn migrate(k: &mut Map<String, Value>) -> bool {
    const OLD: [&str; 7] = ["hear_service", "say_service", "say_api_voice", "hear_on", "hear_model", "say_on", "say_voice"];
    if !OLD.iter().any(|key| k.contains_key(*key)) {
        return false;
    }
    let old = |key: &str| k.get(key).and_then(Value::as_str).map(str::to_owned);
    let (hear, say, voice) = (old("hear_service"), old("say_service"), old("say_api_voice"));
    let by_label = |label: &Option<String>| label.as_deref().and_then(|l| m::KNOWN.iter().find(|s| s.name == l));
    if !k.contains_key("media") {
        let api = |on: &str| k.get(on).and_then(Value::as_str) == Some("API");
        let mut providers: Vec<Value> = vec![];
        let mut picks = Map::new();
        for (on, label, kind) in [("hear_on", &hear, Kind::SpeechToText), ("say_on", &say, Kind::TextToSpeech)] {
            let Some(s) = by_label(label).filter(|_| api(on)) else { continue };
            if !providers.iter().any(|p| p["id"] == s.id) {
                providers.push(json!({"id": s.id}));
            }
            let voice = if kind == Kind::TextToSpeech { voice.clone().unwrap_or_default() } else { String::new() };
            picks.insert(kind.id().into(), json!({"provider": s.id, "model": s.suggested(kind).first().copied().unwrap_or(""), "voice": voice}));
        }
        k.insert("media_providers".into(), Value::Array(providers));
        k.insert("media".into(), Value::Object(picks));
    }
    for key in OLD {
        k.remove(key);
    }
    true
}

/// Move the media providers Studio kept itself (`media_providers` in its settings, from before providers held media
/// models) into `config`'s `providers` (`~/.leeway/config.json`), so Settings > Providers holds them, with the key
/// each already had. A service Leeway knows gets an entry of its own when it has none; an endpoint of the person's own
/// keeps its name, address and key variable, and says which media API it speaks. Picks follow the providers' names.
/// Answers whether `config` changed; Studio's settings are saved when they did.
pub fn move_providers(config: &mut Map<String, Value>) -> bool {
    let mut k = kept();
    let Some(Value::Array(old)) = k.remove("media_providers") else { return false };
    let mut providers = match config.remove("providers") {
        Some(Value::Object(p)) => p,
        _ => Map::new(),
    };
    let mut renamed: HashMap<String, String> = HashMap::new();
    for p in &old {
        let Some(id) = p["id"].as_str() else { continue };
        let name = if m::known(provider_name(id)).is_some() || id == "openai" {
            provider_name(id).to_string()
        } else {
            let (Some(label), Some(protocol), Some(base), Some(key_env)) = (p["name"].as_str(), p["protocol"].as_str(), p["base"].as_str(), p["key_env"].as_str()) else { continue };
            let mut name = id.to_string();
            let mut n = 2;
            let taken = leeway_providers::names(&Config::default());
            while providers.contains_key(&name) || taken.contains(&name) {
                name = format!("{id}-{n}");
                n += 1;
            }
            let kind = match Protocol::from_id(protocol) {
                Some(Protocol::OpenAi | Protocol::Gemini) | None => "openai-chat",
                Some(other) => other.id(),
            };
            providers.insert(name.clone(), json!({"type": kind, "label": label, "api_base": base, "api_key_env": key_env, "media_api": protocol}));
            name
        };
        if !providers.contains_key(&name) {
            providers.insert(name.clone(), json!({}));
        } else if let Some(o) = providers.get_mut(&name).and_then(Value::as_object_mut) {
            // A provider the person had hidden from Settings > Providers shows again, since Studio uses it.
            o.remove("hidden");
        }
        renamed.insert(id.to_string(), name);
    }
    if let Some(Value::Object(picks)) = k.get_mut("media") {
        for pick in picks.values_mut() {
            if let Some(p) = pick["provider"].as_str() {
                let to = renamed.get(p).cloned().unwrap_or_else(|| provider_name(p).to_string());
                pick["provider"] = json!(to);
            }
        }
    }
    config.insert("providers".into(), Value::Object(providers));
    let _ = save(&k);
    true
}

fn picks_in(k: &Map<String, Value>) -> HashMap<Kind, Pick> {
    let mut out = HashMap::new();
    if let Some(all) = k.get("media").and_then(Value::as_object) {
        for (id, v) in all {
            let (Some(kind), Some(provider)) = (Kind::from_id(id), v["provider"].as_str()) else { continue };
            let s = |f: &str| v[f].as_str().unwrap_or("").to_string();
            out.insert(kind, Pick { provider: provider_name(provider).into(), model: s("model"), voice: s("voice") });
        }
    }
    out
}

fn write(k: &mut Map<String, Value>, picks: &HashMap<Kind, Pick>) -> Result<(), String> {
    let mut out = Map::new();
    for kind in Kind::ALL {
        if let Some(p) = picks.get(&kind) {
            out.insert(kind.id().into(), json!({"provider": p.provider, "model": p.model, "voice": p.voice}));
        }
    }
    k.insert("media".into(), Value::Object(out));
    save(k)
}

/// Each kind's pick.
pub fn picks() -> HashMap<Kind, Pick> {
    picks_in(&kept())
}

fn kind_of(id: &str) -> Result<Kind, String> {
    Kind::from_id(id).ok_or_else(|| format!("there is no kind of media {id:?}"))
}

fn label_of(config: &Config, provider: &str) -> String {
    m::providers(config).into_iter().find(|(n, _)| n == provider).map_or_else(|| provider.to_string(), |(_, l)| l)
}

/// Make `kind` with `provider` (none when empty), its model `model` and voice `voice`. A new provider starts on its
/// first model for the kind.
pub fn pick(config: &Config, kind: &str, provider: &str, model: &str, voice: &str) -> Result<(), String> {
    let kind = kind_of(kind)?;
    let mut k = kept();
    let mut picks = picks_in(&k);
    if provider.is_empty() {
        picks.remove(&kind);
    } else {
        if !m::providers(config).iter().any(|(n, _)| n == provider) {
            return Err(format!("there is no provider {provider:?} that makes media"));
        }
        if !m::kinds_of(config, provider).contains(&kind) {
            return Err(format!("{} doesn't do {}", label_of(config, provider), kind.label().to_lowercase()));
        }
        let was = picks.get(&kind).cloned().unwrap_or_default();
        let same = was.provider == provider;
        let model = match model.trim() {
            "" if same => was.model,
            "" => m::models_for(config, provider, kind, false).into_iter().next().unwrap_or_default(),
            m => m.to_string(),
        };
        let voice = if !voice.is_empty() || !same { voice.to_string() } else { was.voice };
        picks.insert(kind, Pick { provider: provider.into(), model, voice });
    }
    write(&mut k, &picks)
}

/// What `kind` is made with when nothing is picked: the first provider that makes it and can be reached (it has a
/// key), on its first model.
fn first_for(config: &Config, kind: Kind) -> Option<Pick> {
    m::providers(config).into_iter().find_map(|(name, _)| {
        let model = m::models_for(config, &name, kind, false).into_iter().next()?;
        m::endpoint(config, &name).ok()?;
        Some(Pick { provider: name, model, voice: String::new() })
    })
}

/// What `kind` is made with, with the key it needs.
pub fn use_for(config: &Config, kind: Kind) -> Result<Use, String> {
    let pick = match picks_in(&kept()).remove(&kind) {
        Some(p) => p,
        None => first_for(config, kind).ok_or_else(|| format!("No provider makes {} yet. Add one in Settings > Providers.", kind.label().to_lowercase()))?,
    };
    if !m::providers(config).iter().any(|(n, _)| *n == pick.provider) {
        return Err(format!("The provider for {} was removed. Pick another in Settings > Studio.", kind.label().to_lowercase()));
    }
    let model = if pick.model.trim().is_empty() { m::models_for(config, &pick.provider, kind, false).into_iter().next().unwrap_or_default() } else { pick.model };
    let endpoint = m::endpoint(config, &pick.provider)?;
    let mut voice = pick.voice;
    if kind == Kind::TextToSpeech && voice.is_empty() && endpoint.protocol == Protocol::OpenAi {
        voice = m::OPENAI_VOICES[0].into();
    }
    Ok(Use { endpoint, model, voice })
}

/// What makes `kind`, in a few words: `Deepgram (nova-3)`.
pub fn name_for(config: &Config, kind: Kind) -> String {
    use_for(config, kind).map_or_else(|_| kind.label().into(), |u| if u.model.is_empty() { u.endpoint.name } else { format!("{} ({})", u.endpoint.name, u.model) })
}

/// The voices a provider speaks in, read once for each address and key.
fn voices(e: &Endpoint) -> Result<Vec<(String, String)>, String> {
    type Seen = OnceLock<Mutex<HashMap<(String, String), Vec<(String, String)>>>>;
    static SEEN: Seen = OnceLock::new();
    if e.protocol == Protocol::OpenAi {
        return m::voices(e);
    }
    let seen = SEEN.get_or_init(|| Mutex::new(HashMap::new()));
    let at = (e.base.clone(), e.key.clone());
    if let Some(v) = seen.lock().ok().and_then(|s| s.get(&at).cloned()) {
        return Ok(v);
    }
    let v = m::voices(e)?;
    if let Ok(mut s) = seen.lock() {
        s.insert(at, v.clone());
    }
    Ok(v)
}

/// Settings > Studio's kinds, each with its pick, as the pane draws them. `listed` are the providers the person has
/// in Settings > Providers; the others aren't offered.
pub fn view(config: &Config, listed: &[String]) -> Value {
    let k = kept();
    let picks = picks_in(&k);
    let makers: Vec<(String, String)> = m::providers(config).into_iter().filter(|(n, _)| listed.contains(n)).collect();
    let kinds: Vec<Value> = Kind::ALL
        .iter()
        .map(|&kind| {
            let offered: Vec<&(String, String)> = makers.iter().filter(|(n, _)| m::kinds_of(config, n).contains(&kind)).collect();
            let pick = picks.get(&kind).cloned().filter(|p| offered.iter().any(|(n, _)| *n == p.provider)).or_else(|| first_for(config, kind)).unwrap_or_default();
            let provider = offered.iter().find(|(n, _)| *n == pick.provider).map(|(n, _)| n.clone()).unwrap_or_default();
            let models = if provider.is_empty() { vec![] } else { m::models_for(config, &provider, kind, true) };
            let mut row = json!({
                "id": kind.id(), "label": kind.label(),
                "provider": provider,
                "model": pick.model, "models": models,
                "providers": offered.iter().map(|(n, l)| json!({"id": n, "name": l})).collect::<Vec<_>>(),
            });
            if kind == Kind::TextToSpeech {
                let listed = (!provider.is_empty()).then(|| m::endpoint(config, &provider).and_then(|e| voices(&e)));
                let (list, error) = match listed {
                    Some(Ok(list)) => (list, Value::Null),
                    Some(Err(e)) => (vec![], json!(e)),
                    None => (vec![], Value::Null),
                };
                let voice = if list.iter().any(|(id, _)| *id == pick.voice) { pick.voice.clone() } else { list.first().map(|(id, _)| id.clone()).unwrap_or_default() };
                row["voice"] = json!(voice);
                row["voices"] = json!(list.into_iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>());
                row["voices_error"] = error;
            }
            row
        })
        .collect();
    json!({"kinds": kinds})
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// One test at a time changes Leeway's home folder.
    pub(crate) fn home() -> (std::sync::MutexGuard<'static, ()>, tempfile::TempDir) {
        static ONE: Mutex<()> = Mutex::new(());
        let guard = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("LEEWAY_HOME", dir.path());
        (guard, dir)
    }

    fn config(providers: Value) -> Config {
        let mut c = Config::default();
        c.providers = providers.as_object().cloned().unwrap_or_default().into_iter().collect();
        c
    }

    #[test]
    fn kinds_are_picked_from_the_providers_media_models() {
        let (_one, _dir) = home();
        let c = config(json!({
            // Its voices are asked of an address where nothing answers.
            "elevenlabs": {"api_base": "http://127.0.0.1:9"},
            "studio-proxy": {"type": "fal", "label": "Studio Proxy", "api_base": "https://fal.example.com", "api_key_env": "STUDIO_PROXY_KEY",
                             "models": {"fal-ai/some-new-model": {"input": ["text"], "output": "image"}}}
        }));
        leeway_providers::http::set_api_key("STUDIO_PROXY_KEY", Some("k".into()));
        leeway_providers::http::set_api_key("ELEVENLABS_API_KEY", Some("e".into()));
        assert!(pick(&c, "speech_to_text", "studio-proxy", "", "").unwrap_err().contains("Studio Proxy doesn't do speech to text"));
        pick(&c, "text_to_image", "studio-proxy", "fal-ai/some-new-model", "").unwrap();
        let u = use_for(&c, Kind::TextToImage).unwrap();
        assert_eq!((u.endpoint.base.as_str(), u.model.as_str(), u.endpoint.protocol), ("https://fal.example.com", "fal-ai/some-new-model", Protocol::Fal));
        // Picking a provider again keeps its model; another starts on its first.
        pick(&c, "text_to_image", "studio-proxy", "", "").unwrap();
        assert_eq!(picks()[&Kind::TextToImage].model, "fal-ai/some-new-model");
        // A kind with no pick is made by the first provider that can.
        assert_eq!(use_for(&c, Kind::TextToSound).unwrap().endpoint.name, "ElevenLabs");
        assert_eq!(name_for(&c, Kind::SpeechToText), "ElevenLabs (scribe_v2)");
        let v = view(&c, &["elevenlabs".into(), "studio-proxy".into()]);
        let image = v["kinds"].as_array().unwrap().iter().find(|k| k["id"] == "text_to_image").unwrap();
        assert_eq!(image["provider"], "studio-proxy");
        assert_eq!(image["providers"].as_array().unwrap().len(), 1);
        assert!(image["models"].as_array().unwrap().iter().any(|m| m == "fal-ai/some-new-model"));
        // Unlisted providers aren't offered.
        let v = view(&c, &[]);
        assert!(v["kinds"].as_array().unwrap().iter().all(|k| k["providers"].as_array().unwrap().is_empty()));
        pick(&c, "text_to_image", "", "", "").unwrap();
        assert!(!picks().contains_key(&Kind::TextToImage));
        leeway_providers::http::set_api_key("ELEVENLABS_API_KEY", None);
        leeway_providers::http::set_api_key("STUDIO_PROXY_KEY", None);
    }

    #[test]
    fn studios_own_providers_move_into_settings_providers() {
        let (_one, _dir) = home();
        let path = leeway_workbench::settings_path(crate::NAME);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let old = json!({
            "render_on": "GPU",
            "media_providers": [
                {"id": "openai"}, {"id": "deepgram"},
                {"id": "studio-proxy", "name": "Studio Proxy", "protocol": "fal", "base": "https://fal.example.com", "key_env": "LEEWAY_MEDIA_STUDIO_PROXY_KEY"},
                {"id": "gateway", "name": "Gateway", "protocol": "openai", "base": "https://gw.example.com/v1", "key_env": "LEEWAY_MEDIA_GATEWAY_KEY"}
            ],
            "media": {"text_to_image": {"provider": "openai", "model": "gpt-image-1"}, "text_to_sound": {"provider": "studio-proxy", "model": "x"}}
        });
        std::fs::write(&path, old.to_string()).unwrap();
        let mut config = serde_json::from_value::<Map<String, Value>>(json!({"providers": {"deepgram": {"hidden": true}, "anthropic": {}}})).unwrap();
        assert!(move_providers(&mut config));
        let p = &config["providers"];
        assert_eq!(p["openai-responses"], json!({}));
        assert_eq!(p["deepgram"], json!({}));
        assert_eq!(p["anthropic"], json!({}));
        assert_eq!(p["studio-proxy"], json!({"type": "fal", "label": "Studio Proxy", "api_base": "https://fal.example.com", "api_key_env": "LEEWAY_MEDIA_STUDIO_PROXY_KEY", "media_api": "fal"}));
        assert_eq!(p["gateway"]["type"], "openai-chat");
        assert_eq!(p["gateway"]["media_api"], "openai");
        let kept: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(kept.get("media_providers").is_none() && kept["render_on"] == "GPU");
        assert_eq!(kept["media"]["text_to_image"]["provider"], "openai-responses");
        assert_eq!(kept["media"]["text_to_sound"]["provider"], "studio-proxy");
        // Once moved, there is nothing more to move.
        assert!(!move_providers(&mut config));
    }

    #[test]
    fn the_old_speech_settings_become_picks() {
        let (_one, _dir) = home();
        let old = json!({"hear_on": "API", "hear_service": "Deepgram", "say_on": "API", "say_service": "ElevenLabs", "say_api_voice": "v-9", "render_on": "GPU"});
        let path = leeway_workbench::settings_path(crate::NAME);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, old.to_string()).unwrap();
        let p = picks();
        assert_eq!(p[&Kind::SpeechToText].model, "nova-3");
        assert_eq!((p[&Kind::TextToSpeech].provider.as_str(), p[&Kind::TextToSpeech].voice.as_str()), ("elevenlabs", "v-9"));
        let mut config = Map::new();
        assert!(move_providers(&mut config));
        assert_eq!(config["providers"], json!({"deepgram": {}, "elevenlabs": {}}));
        let kept: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(kept.get("hear_service").is_none() && kept.get("hear_on").is_none() && kept["render_on"] == "GPU");

        // Speech on this computer is no longer a choice: it leaves no pick behind.
        std::fs::write(&path, json!({"hear_on": "This computer", "hear_model": "parakeet", "say_on": "This computer", "say_voice": "af_heart"}).to_string()).unwrap();
        assert!(picks().is_empty());
        let kept: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(kept.get("hear_on"), None);
    }
}
