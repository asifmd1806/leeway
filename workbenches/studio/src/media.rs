//! Settings > Studio's media providers: the services the person added (one Leeway knows, or an endpoint of their own
//! that speaks one of the known APIs), and for each kind of media the provider and model it is made with. A model is
//! only a name: the pane suggests some and lists what a service's API lists, and any other can be typed.
//!
//! Kept in Studio's settings file as `media_providers` (the providers, in the order added) and `media` (each kind's
//! id to its pick: `provider`, `model` and, to speak, `voice`).

use leeway_studio::media::{self as m, Endpoint, Kind, Known, Listed, Protocol, Use};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// A provider the person added.
#[derive(Clone, Debug)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub protocol: Protocol,
    pub base: String,
    pub key_env: String,
    /// The service Leeway knows it as; none for an endpoint of the person's own.
    pub known: Option<&'static Known>,
}

impl Provider {
    fn from_known(k: &'static Known) -> Provider {
        Provider { id: k.id.into(), name: k.name.into(), protocol: k.protocol, base: k.base.unwrap_or(k.protocol.base()).into(), key_env: k.key_env.into(), known: Some(k) }
    }

    /// The kinds it makes.
    pub fn kinds(&self) -> Vec<Kind> {
        self.known.map_or_else(|| self.protocol.kinds().to_vec(), |k| k.kinds())
    }

    fn suggested(&self, kind: Kind) -> Vec<String> {
        self.known.map(|k| k.suggested(kind).iter().map(|s| s.to_string()).collect()).unwrap_or_default()
    }

    fn key(&self) -> Option<String> {
        leeway_providers::http::api_key(&self.key_env)
    }

    /// It, with its key, to call.
    pub fn endpoint(&self) -> Result<Endpoint, String> {
        let key = self.key().ok_or_else(|| format!("There's no {} API key yet. Add one in Settings > Studio.", self.name))?;
        Ok(Endpoint { protocol: self.protocol, name: self.name.clone(), base: self.base.clone(), key })
    }

    fn kept(&self) -> Value {
        if self.known.is_some() {
            json!({"id": self.id})
        } else {
            json!({"id": self.id, "name": self.name, "protocol": self.protocol.id(), "base": self.base, "key_env": self.key_env})
        }
    }

    fn read(v: &Value) -> Option<Provider> {
        let id = v["id"].as_str()?;
        if let Some(k) = m::known(id) {
            return Some(Provider::from_known(k));
        }
        Some(Provider {
            id: id.into(),
            name: v["name"].as_str()?.into(),
            protocol: Protocol::from_id(v["protocol"].as_str()?)?,
            base: v["base"].as_str()?.into(),
            key_env: v["key_env"].as_str()?.into(),
            known: None,
        })
    }
}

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

/// Studio's speech settings from before media providers: each of hearing and speaking ran through one named service's
/// API or on this computer. A service becomes a provider and a pick; the rest is dropped, since speech now always goes
/// through a provider. Answers whether anything changed.
fn migrate(k: &mut Map<String, Value>) -> bool {
    const OLD: [&str; 7] = ["hear_service", "say_service", "say_api_voice", "hear_on", "hear_model", "say_on", "say_voice"];
    if !OLD.iter().any(|key| k.contains_key(*key)) {
        return false;
    }
    let old = |key: &str| k.get(key).and_then(Value::as_str).map(str::to_owned);
    let (hear, say, voice) = (old("hear_service"), old("say_service"), old("say_api_voice"));
    let by_label = |label: &Option<String>| label.as_deref().and_then(|l| m::KNOWN.iter().find(|s| s.name == l));
    if !k.contains_key("media_providers") {
        let api = |on: &str| k.get(on).and_then(Value::as_str) == Some("API");
        let mut providers: Vec<&'static Known> = vec![];
        let mut picks = Map::new();
        for (on, label, kind) in [("hear_on", &hear, Kind::SpeechToText), ("say_on", &say, Kind::TextToSpeech)] {
            let Some(s) = by_label(label).filter(|_| api(on)) else { continue };
            if !providers.iter().any(|p| p.id == s.id) {
                providers.push(s);
            }
            let voice = if kind == Kind::TextToSpeech { voice.clone().unwrap_or_default() } else { String::new() };
            picks.insert(kind.id().into(), json!({"provider": s.id, "model": s.suggested(kind).first().copied().unwrap_or(""), "voice": voice}));
        }
        k.insert("media_providers".into(), Value::Array(providers.into_iter().map(|p| Provider::from_known(p).kept()).collect()));
        k.insert("media".into(), Value::Object(picks));
    }
    for key in OLD {
        k.remove(key);
    }
    true
}

fn providers_in(k: &Map<String, Value>) -> Vec<Provider> {
    k.get("media_providers").and_then(Value::as_array).map(|a| a.iter().filter_map(Provider::read).collect()).unwrap_or_default()
}

fn picks_in(k: &Map<String, Value>) -> HashMap<Kind, Pick> {
    let mut out = HashMap::new();
    if let Some(all) = k.get("media").and_then(Value::as_object) {
        for (id, v) in all {
            let (Some(kind), Some(provider)) = (Kind::from_id(id), v["provider"].as_str()) else { continue };
            let s = |f: &str| v[f].as_str().unwrap_or("").to_string();
            out.insert(kind, Pick { provider: provider.into(), model: s("model"), voice: s("voice") });
        }
    }
    out
}

fn write(k: &mut Map<String, Value>, providers: &[Provider], picks: &HashMap<Kind, Pick>) -> Result<(), String> {
    k.insert("media_providers".into(), Value::Array(providers.iter().map(Provider::kept).collect()));
    let mut out = Map::new();
    for kind in Kind::ALL {
        if let Some(p) = picks.get(&kind) {
            out.insert(kind.id().into(), json!({"provider": p.provider, "model": p.model, "voice": p.voice}));
        }
    }
    k.insert("media".into(), Value::Object(out));
    save(k)
}

/// The providers the person added.
pub fn providers() -> Vec<Provider> {
    providers_in(&kept())
}

/// Each kind's pick.
pub fn picks() -> HashMap<Kind, Pick> {
    picks_in(&kept())
}

fn kind_of(id: &str) -> Result<Kind, String> {
    Kind::from_id(id).ok_or_else(|| format!("there is no kind of media {id:?}"))
}

/// A name as an id: lower case, dashes between words.
fn slug(name: &str) -> String {
    name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_ascii_lowercase).collect::<Vec<_>>().join("-")
}

/// Add the service Leeway knows as `known`, or, when `known` is empty, an endpoint named `name` at `base` that speaks
/// `protocol`'s API. Each kind it makes that has no provider yet is made with it. Answers its id.
pub fn add(known: &str, name: &str, protocol: &str, base: &str) -> Result<String, String> {
    let mut k = kept();
    let mut providers = providers_in(&k);
    let provider = if known.is_empty() {
        let name = name.trim();
        let id = slug(name);
        if id.is_empty() {
            return Err("give the endpoint a name".into());
        }
        let protocol = Protocol::from_id(protocol).ok_or_else(|| format!("there is no API {protocol:?}"))?;
        let base = base.trim().trim_end_matches('/');
        if !(base.starts_with("https://") || base.starts_with("http://")) {
            return Err("the base URL starts with https:// or http://".into());
        }
        let mut unique = id.clone();
        let mut n = 2;
        while providers.iter().any(|p| p.id == unique) || m::known(&unique).is_some() {
            unique = format!("{id}-{n}");
            n += 1;
        }
        let key_env = format!("LEEWAY_MEDIA_{}_KEY", unique.to_ascii_uppercase().replace('-', "_"));
        Provider { id: unique, name: name.into(), protocol, base: base.into(), key_env, known: None }
    } else {
        let s = m::known(known).ok_or_else(|| format!("there is no service {known:?}"))?;
        if providers.iter().any(|p| p.id == s.id) {
            return Err(format!("{} is already added", s.name));
        }
        Provider::from_known(s)
    };
    let mut picks = picks_in(&k);
    for kind in provider.kinds() {
        picks.entry(kind).or_insert_with(|| Pick { provider: provider.id.clone(), model: provider.suggested(kind).into_iter().next().unwrap_or_default(), voice: String::new() });
    }
    let id = provider.id.clone();
    providers.push(provider);
    write(&mut k, &providers, &picks)?;
    Ok(id)
}

/// Take the provider `id` away, and the picks that use it.
pub fn remove(id: &str) -> Result<(), String> {
    let mut k = kept();
    let mut providers = providers_in(&k);
    let before = providers.len();
    providers.retain(|p| p.id != id);
    if providers.len() == before {
        return Err(format!("there is no provider {id:?}"));
    }
    let mut picks = picks_in(&k);
    picks.retain(|_, p| p.provider != id);
    write(&mut k, &providers, &picks)
}

/// Move the endpoint `id` (one of the person's own) to `base`.
pub fn set_base(id: &str, base: &str) -> Result<(), String> {
    let base = base.trim().trim_end_matches('/');
    if !(base.starts_with("https://") || base.starts_with("http://")) {
        return Err("the base URL starts with https:// or http://".into());
    }
    let mut k = kept();
    let mut providers = providers_in(&k);
    let p = providers.iter_mut().find(|p| p.id == id && p.known.is_none()).ok_or_else(|| format!("there is no endpoint {id:?} of your own"))?;
    p.base = base.into();
    let picks = picks_in(&k);
    write(&mut k, &providers, &picks)
}

/// The variable the provider `id`'s key is kept under.
pub fn key_env(id: &str) -> Result<String, String> {
    providers().into_iter().find(|p| p.id == id).map(|p| p.key_env).ok_or_else(|| format!("there is no provider {id:?}"))
}

/// Make `kind` with `provider` (none when empty), its model `model` and voice `voice`. A new provider starts on its
/// first suggested model and voice.
pub fn pick(kind: &str, provider: &str, model: &str, voice: &str) -> Result<(), String> {
    let kind = kind_of(kind)?;
    let mut k = kept();
    let providers = providers_in(&k);
    let mut picks = picks_in(&k);
    if provider.is_empty() {
        picks.remove(&kind);
    } else {
        let p = providers.iter().find(|p| p.id == provider).ok_or_else(|| format!("there is no provider {provider:?}"))?;
        if !p.kinds().contains(&kind) {
            return Err(format!("{} doesn't do {}", p.name, kind.label().to_lowercase()));
        }
        let was = picks.get(&kind).cloned().unwrap_or_default();
        let same = was.provider == provider;
        let model = match model.trim() {
            "" if same => was.model,
            "" => p.suggested(kind).into_iter().next().unwrap_or_default(),
            m => m.to_string(),
        };
        let voice = if !voice.is_empty() || !same { voice.to_string() } else { was.voice };
        picks.insert(kind, Pick { provider: provider.into(), model, voice });
    }
    write(&mut k, &providers, &picks)
}

/// What `kind` is made with, with the key it needs.
pub fn use_for(kind: Kind) -> Result<Use, String> {
    let k = kept();
    let pick = picks_in(&k).remove(&kind).ok_or_else(|| format!("No provider is picked for {} yet. Pick one in Settings > Studio.", kind.label().to_lowercase()))?;
    let p = providers_in(&k).into_iter().find(|p| p.id == pick.provider).ok_or_else(|| format!("The provider for {} was removed. Pick another in Settings > Studio.", kind.label().to_lowercase()))?;
    let model = if pick.model.trim().is_empty() { p.suggested(kind).into_iter().next().unwrap_or_default() } else { pick.model };
    let mut voice = pick.voice;
    if kind == Kind::TextToSpeech && voice.is_empty() && p.protocol == Protocol::OpenAi {
        voice = m::OPENAI_VOICES[0].into();
    }
    Ok(Use { endpoint: p.endpoint()?, model, voice })
}

/// What makes `kind`, in a few words: `Deepgram (nova-3)`.
pub fn name_for(kind: Kind) -> String {
    use_for(kind).map_or_else(|_| kind.label().into(), |u| if u.model.is_empty() { u.endpoint.name } else { format!("{} ({})", u.endpoint.name, u.model) })
}

/// Something read from a service once for each address and key.
type Seen<T> = OnceLock<Mutex<HashMap<(String, String), Vec<T>>>>;

/// What a service's API lists, read once for each address and key; nothing when it can't be read.
fn listed(e: &Endpoint) -> Vec<Listed> {
    static SEEN: Seen<Listed> = OnceLock::new();
    if !e.protocol.lists_models() {
        return vec![];
    }
    let seen = SEEN.get_or_init(|| Mutex::new(HashMap::new()));
    let at = (e.base.clone(), e.key.clone());
    if let Some(v) = seen.lock().ok().and_then(|s| s.get(&at).cloned()) {
        return v;
    }
    let v = m::list_models(e).unwrap_or_default();
    if let Ok(mut s) = seen.lock() {
        s.insert(at, v.clone());
    }
    v
}

/// The voices a provider speaks in, read once for each address and key.
fn voices(e: &Endpoint) -> Result<Vec<(String, String)>, String> {
    static SEEN: Seen<(String, String)> = OnceLock::new();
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

/// Settings > Studio's providers and each kind's pick, as the pane draws them. `held` are the variables of keys
/// Settings > Providers holds (OpenAI's when it is added there), which Studio uses as they are.
pub fn view(held: &[String]) -> Value {
    let k = kept();
    let providers = providers_in(&k);
    let picks = picks_in(&k);
    let kinds: Vec<Value> = Kind::ALL
        .iter()
        .map(|&kind| {
            let pick = picks.get(&kind).cloned().unwrap_or_default();
            let p = providers.iter().find(|p| p.id == pick.provider);
            let mut models = p.map(|p| p.suggested(kind)).unwrap_or_default();
            if let Some(e) = p.and_then(|p| p.endpoint().ok()) {
                models.extend(m::fit(&listed(&e), kind).into_iter().filter(|x| !models.contains(x)).collect::<Vec<_>>());
            }
            let mut row = json!({
                "id": kind.id(), "label": kind.label(),
                "provider": if p.is_some() { pick.provider.as_str() } else { "" },
                "model": pick.model, "models": models,
                "providers": providers.iter().filter(|p| p.kinds().contains(&kind)).map(|p| json!({"id": p.id, "name": p.name})).collect::<Vec<_>>(),
            });
            if kind == Kind::TextToSpeech {
                let listed = p.map(|p| p.endpoint().and_then(|e| voices(&e)));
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
    json!({
        "kinds": kinds,
        "providers": providers.iter().map(|p| json!({
            "id": p.id, "name": p.name, "api": p.protocol.label(), "base": p.base, "custom": p.known.is_none(),
            "key": if held.contains(&p.key_env) { "providers" } else if p.key().is_some() { "saved" } else { "none" },
        })).collect::<Vec<_>>(),
        "add": m::KNOWN.iter().filter(|s| !providers.iter().any(|p| p.id == s.id)).map(|s| json!({"id": s.id, "name": s.name})).collect::<Vec<_>>(),
        "apis": Protocol::ALL.iter().map(|p| json!({"id": p.id(), "label": p.label()})).collect::<Vec<_>>(),
    })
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

    #[test]
    fn providers_are_added_picked_and_removed() {
        let (_one, _dir) = home();
        assert!(use_for(Kind::TextToImage).unwrap_err().starts_with("No provider is picked for text to image yet"));
        add("openai", "", "", "").unwrap();
        // OpenAI makes these kinds, so it is picked for them, on its first model.
        let p = picks();
        assert_eq!(p[&Kind::SpeechToText], Pick { provider: "openai".into(), model: "whisper-1".into(), voice: String::new() });
        assert_eq!(p[&Kind::TextToImage].model, "gpt-image-1");
        assert!(!p.contains_key(&Kind::TextToSound));
        assert!(add("openai", "", "", "").unwrap_err().contains("already added"));

        let id = add("", "Studio Proxy", "fal", "https://fal.example.com/").unwrap();
        assert_eq!(id, "studio-proxy");
        assert_eq!(key_env(&id).unwrap(), "LEEWAY_MEDIA_STUDIO_PROXY_KEY");
        assert_eq!(picks()[&Kind::TextToSound].provider, "studio-proxy");
        assert_eq!(picks()[&Kind::TextToImage].provider, "openai");
        assert!(add("", "x", "fal", "ftp://x").is_err());
        set_base(&id, "https://fal2.example.com").unwrap();
        assert!(set_base("openai", "https://x").is_err());

        pick("text_to_image", &id, "fal-ai/some-new-model", "").unwrap();
        leeway_providers::http::set_api_key("LEEWAY_MEDIA_STUDIO_PROXY_KEY", Some("k".into()));
        let u = use_for(Kind::TextToImage).unwrap();
        assert_eq!((u.endpoint.base.as_str(), u.model.as_str(), u.endpoint.protocol), ("https://fal2.example.com", "fal-ai/some-new-model", Protocol::Fal));
        assert!(pick("speech_to_text", &id, "", "").unwrap_err().contains("doesn't do speech to text"));
        // Picking a provider again keeps its model; another starts on its first.
        pick("text_to_image", &id, "", "").unwrap();
        assert_eq!(picks()[&Kind::TextToImage].model, "fal-ai/some-new-model");
        pick("text_to_image", "openai", "", "").unwrap();
        assert_eq!(picks()[&Kind::TextToImage].model, "gpt-image-1");

        leeway_providers::http::set_api_key("OPENAI_API_KEY", None);
        if std::env::var("OPENAI_API_KEY").is_err() {
            assert_eq!(use_for(Kind::TextToSpeech).unwrap_err(), "There's no OpenAI API key yet. Add one in Settings > Studio.");
        }
        let v = view(&["OPENAI_API_KEY".into()]);
        assert_eq!(v["providers"][0]["key"], "providers");
        assert_eq!(v["providers"][1]["key"], "saved");
        assert!(v["add"].as_array().unwrap().iter().all(|a| a["id"] != "openai"));
        let sound = v["kinds"].as_array().unwrap().iter().find(|k| k["id"] == "text_to_sound").unwrap();
        assert_eq!(sound["providers"].as_array().unwrap().len(), 1);

        remove("openai").unwrap();
        assert!(!picks().contains_key(&Kind::TextToImage));
        pick("text_to_sound", "", "", "").unwrap();
        assert!(picks().is_empty());
    }

    #[test]
    fn the_old_speech_settings_become_providers() {
        let (_one, _dir) = home();
        let old = json!({"hear_on": "API", "hear_service": "Deepgram", "say_on": "API", "say_service": "ElevenLabs", "say_api_voice": "v-9", "render_on": "GPU"});
        let path = leeway_workbench::settings_path(crate::NAME);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, old.to_string()).unwrap();
        let ids: Vec<String> = providers().into_iter().map(|p| p.id).collect();
        assert_eq!(ids, ["deepgram", "elevenlabs"]);
        let p = picks();
        assert_eq!(p[&Kind::SpeechToText].model, "nova-3");
        assert_eq!((p[&Kind::TextToSpeech].provider.as_str(), p[&Kind::TextToSpeech].voice.as_str()), ("elevenlabs", "v-9"));
        let kept: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(kept.get("hear_service").is_none() && kept.get("hear_on").is_none() && kept["render_on"] == "GPU");

        // Speech on this computer is no longer a choice: it leaves no pick behind.
        std::fs::write(&path, json!({"hear_on": "This computer", "hear_model": "parakeet", "say_on": "This computer", "say_voice": "af_heart"}).to_string()).unwrap();
        assert!(providers().is_empty() && picks().is_empty());
        let kept: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(kept.get("hear_on"), None);
    }
}
