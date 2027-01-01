//! Settings > Studio's media models: for each thing Studio makes ([`Slot`]: pictures, video, sound, speech, and text
//! from speech or video), the provider and model it is made with. Providers and their keys and models live in
//! Settings > Providers (see [`leeway_providers::media`]); Studio only picks.
//!
//! A slot covers every input it is made from: the picture model makes pictures from words and, given a picture, from
//! that picture too. When the model picked can't start from what a call gives it, the provider's first model that can
//! is used, else the first provider's that can.
//!
//! Kept in Studio's settings file as `media`: each slot's id to its pick, `provider` (a provider's name), `model` and,
//! to speak, `voice`. A slot with no pick is made with the first provider that has a key and a model for it.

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

/// What Settings > Studio picks a model for: what is made, whatever it is made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    SpeechToText,
    TextToSpeech,
    VideoToText,
    Image,
    Video,
    Sound,
}

impl Slot {
    pub const ALL: [Slot; 6] =
        [Slot::SpeechToText, Slot::TextToSpeech, Slot::VideoToText, Slot::Image, Slot::Video, Slot::Sound];

    /// Its id in settings and in the pane.
    pub fn id(self) -> &'static str {
        match self {
            Slot::SpeechToText => "speech_to_text",
            Slot::TextToSpeech => "text_to_speech",
            Slot::VideoToText => "video_to_text",
            Slot::Image => "image",
            Slot::Video => "video",
            Slot::Sound => "sound",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Slot::SpeechToText => "Speech to text",
            Slot::TextToSpeech => "Text to speech",
            Slot::VideoToText => "Video to text",
            Slot::Image => "Images",
            Slot::Video => "Video",
            Slot::Sound => "Sound",
        }
    }

    /// The kinds of media it covers, the one from words first.
    pub fn kinds(self) -> &'static [Kind] {
        match self {
            Slot::SpeechToText => &[Kind::SpeechToText],
            Slot::TextToSpeech => &[Kind::TextToSpeech],
            Slot::VideoToText => &[Kind::VideoToText],
            Slot::Image => &[Kind::TextToImage, Kind::ImageToImage],
            Slot::Video => &[Kind::TextToVideo, Kind::ImageToVideo],
            Slot::Sound => &[Kind::TextToSound],
        }
    }

    /// The slot that covers `kind`.
    pub fn of(kind: Kind) -> Slot {
        Slot::ALL.into_iter().find(|s| s.kinds().contains(&kind)).unwrap_or(Slot::Image)
    }

    /// The slot `id` names, or the slot of the kind it names (as settings from before slots name them).
    pub fn from_id(id: &str) -> Option<Slot> {
        Slot::ALL.into_iter().find(|s| s.id() == id).or_else(|| Kind::from_id(id).map(Slot::of))
    }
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
    const OLD: [&str; 7] =
        ["hear_service", "say_service", "say_api_voice", "hear_on", "hear_model", "say_on", "say_voice"];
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
            picks.insert(
                kind.id().into(),
                json!({"provider": s.id, "model": s.suggested(kind).first().copied().unwrap_or(""), "voice": voice}),
            );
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
            let (Some(label), Some(protocol), Some(base), Some(key_env)) =
                (p["name"].as_str(), p["protocol"].as_str(), p["base"].as_str(), p["key_env"].as_str())
            else {
                continue;
            };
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
            providers.insert(
                name.clone(),
                json!({"type": kind, "label": label, "api_base": base, "api_key_env": key_env, "media_api": protocol}),
            );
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

fn picks_in(k: &Map<String, Value>) -> HashMap<Slot, Pick> {
    let mut out = HashMap::new();
    let Some(all) = k.get("media").and_then(Value::as_object) else { return out };
    let read = |v: &Value| {
        let s = |f: &str| v[f].as_str().unwrap_or("").to_string();
        v["provider"].as_str().map(|p| Pick { provider: provider_name(p).into(), model: s("model"), voice: s("voice") })
    };
    // Picks from before slots, one for each kind: the one from words stands for its slot.
    for kind in Kind::ALL {
        if let Some(p) = all.get(kind.id()).and_then(read) {
            out.entry(Slot::of(kind)).or_insert(p);
        }
    }
    for slot in Slot::ALL {
        if let Some(p) = all.get(slot.id()).and_then(read) {
            out.insert(slot, p);
        }
    }
    out
}

fn write(k: &mut Map<String, Value>, picks: &HashMap<Slot, Pick>) -> Result<(), String> {
    let mut out = Map::new();
    for slot in Slot::ALL {
        if let Some(p) = picks.get(&slot) {
            out.insert(slot.id().into(), json!({"provider": p.provider, "model": p.model, "voice": p.voice}));
        }
    }
    k.insert("media".into(), Value::Object(out));
    save(k)
}

/// Each slot's pick.
pub fn picks() -> HashMap<Slot, Pick> {
    picks_in(&kept())
}

fn slot_of(id: &str) -> Result<Slot, String> {
    Slot::from_id(id).ok_or_else(|| format!("there is nothing Studio makes called {id:?}"))
}

/// Whether `provider` makes any of `slot`'s kinds.
fn makes(config: &Config, provider: &str, slot: Slot) -> bool {
    let kinds = m::kinds_of(config, provider);
    slot.kinds().iter().any(|k| kinds.contains(k))
}

/// `provider`'s models for any of `slot`'s kinds, each once.
fn slot_models(config: &Config, provider: &str, slot: Slot, ask: bool) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for kind in slot.kinds() {
        for id in m::models_for(config, provider, *kind, ask) {
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

fn label_of(config: &Config, provider: &str) -> String {
    m::providers(config).into_iter().find(|(n, _)| n == provider).map_or_else(|| provider.to_string(), |(_, l)| l)
}

/// Make `slot` (an id such as `image`) with `provider` (none when empty), its model `model` and voice `voice`. A new
/// provider starts on its first model for the slot.
pub fn pick(config: &Config, slot: &str, provider: &str, model: &str, voice: &str) -> Result<(), String> {
    let slot = slot_of(slot)?;
    let mut k = kept();
    let mut picks = picks_in(&k);
    if provider.is_empty() {
        picks.remove(&slot);
    } else {
        if !m::providers(config).iter().any(|(n, _)| n == provider) {
            return Err(format!("there is no provider {provider:?} that makes media"));
        }
        if !makes(config, provider, slot) {
            return Err(format!("{} doesn't make {}", label_of(config, provider), slot.label().to_lowercase()));
        }
        let was = picks.get(&slot).cloned().unwrap_or_default();
        let same = was.provider == provider;
        let model = match model.trim() {
            "" if same => was.model,
            "" => slot_models(config, provider, slot, false).into_iter().next().unwrap_or_default(),
            m => m.to_string(),
        };
        let voice = if !voice.is_empty() || !same { voice.to_string() } else { was.voice };
        picks.insert(slot, Pick { provider: provider.into(), model, voice });
    }
    write(&mut k, &picks)
}

/// What `kind` is made with when nothing that can make it is picked: the first provider that makes it and can be
/// reached (it has a key), on its first model.
fn first_for(config: &Config, kind: Kind) -> Option<Pick> {
    m::providers(config).into_iter().find_map(|(name, _)| {
        let model = m::models_for(config, &name, kind, false).into_iter().next()?;
        m::endpoint(config, &name).ok()?;
        Some(Pick { provider: name, model, voice: String::new() })
    })
}

/// `pick` made fit for `kind`: its model when that does `kind` (or isn't one Leeway knows, as a model typed in can
/// be), else its provider's first model for `kind`. None when its provider makes no `kind`.
fn fitted(config: &Config, pick: Pick, kind: Kind) -> Option<Pick> {
    let theirs = m::models_for(config, &pick.provider, kind, false);
    let known = m::models(config, &pick.provider, false).into_iter().any(|x| x.id == pick.model);
    if !pick.model.trim().is_empty() && (theirs.contains(&pick.model) || !known) {
        return Some(pick);
    }
    let model = theirs.into_iter().next()?;
    Some(Pick { model, ..pick })
}

/// The picks of the session's project (its `media` in projects.json), which win over Studio's.
fn project_picks(config: &Config) -> HashMap<Slot, Pick> {
    project_picks_checked(config).unwrap_or_default()
}

fn project_picks_checked(config: &Config) -> Result<HashMap<Slot, Pick>, String> {
    use leeway_core::config::WorkspaceOwner;
    let media = match config.workspace_owner().map_err(|e| e.to_string())? {
        WorkspaceOwner::Standalone => return Ok(HashMap::new()),
        WorkspaceOwner::Project(id) => {
            let all = leeway_core::project::Projects::load(&leeway_core::project::default_path())
                .map_err(|e| format!("cannot read the project's model selection: {e}"))?;
            all.get(id).ok_or("the selected project no longer exists")?.media.clone()
        }
        WorkspaceOwner::Space(id) => {
            let all = leeway_core::space::Spaces::load(&leeway_core::space::default_path())
                .map_err(|e| format!("cannot read the Space's model selection: {e}"))?;
            let space = all.get(id).ok_or("the selected Space no longer exists")?;
            if !space.workdir.is_local() {
                return Err("the Space is on another computer".into());
            }
            space.media.clone()
        }
    };
    let mut k = Map::new();
    k.insert("media".into(), Value::Object(media));
    Ok(picks_in(&k))
}

/// Structured video must use the explicit call, project, or Studio pick without fitting it to another model.
fn chosen_video(config: &Config) -> Result<Option<Pick>, String> {
    Ok(project_picks_checked(config)?.remove(&Slot::Video).or_else(|| picks().remove(&Slot::Video)))
}

/// Resolve a role-aware video request without silently switching an explicitly chosen model or provider.
/// An explicit provider requires an exact model. Neither override changes stored selections.
pub fn use_video_named(
    config: &Config,
    kind: Kind,
    provider: Option<&str>,
    model: Option<&str>,
) -> Result<(String, Use), String> {
    let pick = match (provider, model) {
        (Some(provider), Some(model)) => Pick { provider: provider.into(), model: model.into(), voice: String::new() },
        (Some(_), None) => return Err("an explicit video provider requires an exact model".into()),
        (None, model) => {
            let mut pick = match chosen_video(config)? {
                Some(p) => p,
                None if model.is_some() => {
                    return Err("name the provider with an explicit model when no video model is picked".into())
                }
                None => first_for(config, kind)
                    .ok_or("No video provider is configured. Add one in Settings > Providers.")?,
            };
            if let Some(model) = model {
                pick.model = model.into();
            }
            pick
        }
    };
    if pick.model.trim().is_empty() {
        return Err("Pick an exact video model on the project or in Settings > Studio.".into());
    }
    let endpoint = m::endpoint(config, &pick.provider)?;
    if !endpoint.protocol.kinds().contains(&kind) {
        return Err(format!("{} does not support this kind of video request", endpoint.name));
    }
    Ok((pick.provider, Use { endpoint, model: pick.model, voice: pick.voice }))
}

/// Capability evidence for a selected model, without provider traffic or exposing credentials.
fn capability(config: &Config, pick: &Pick) -> Value {
    m::protocol_of(config, &pick.provider)
        .map(|protocol| {
            m::video_model_capabilities(protocol, &pick.model)
                .unwrap_or_else(|e| json!({"mapping_status": "registry_error", "registry_error": e}))
        })
        .unwrap_or(Value::Null)
}

pub fn configured_video_capabilities(config: &Config) -> Value {
    let providers: Vec<Value> = m::providers(config)
        .into_iter()
        .filter_map(|(id, label)| {
            let protocol = m::protocol_of(config, &id)?;
            if !protocol.kinds().contains(&Kind::ImageToVideo) {
                return None;
            }
            Some(json!({"provider": id, "label": label, "protocol": protocol.id()}))
        })
        .collect();
    let (selected, selection_error) = match chosen_video(config) {
        Ok(pick) => (
            pick.map(|p| {
                json!({
                    "provider": p.provider, "model": p.model, "capabilities": capability(config, &p)
                })
            }),
            None,
        ),
        Err(e) => (None, Some(e)),
    };
    json!({"selected": selected, "selection_error": selection_error, "configured_video_providers": providers})
}

/// A Studio project's own picks, as its page draws them: for each slot some provider makes, what Studio would use
/// (`default`), the project's pick as `provider/model` (empty: Studio's), and every provider's models for it.
pub fn project_view(config: &Config, media: &Map<String, Value>, listed: &[String]) -> Value {
    let mut k = Map::new();
    k.insert("media".into(), Value::Object(media.clone()));
    let own = picks_in(&k);
    let studio = picks();
    let makers: Vec<(String, String)> = m::providers(config).into_iter().filter(|(n, _)| listed.contains(n)).collect();
    let rows: Vec<Value> = Slot::ALL
        .iter()
        .filter_map(|&slot| {
            let mut options: Vec<Value> = vec![];
            for (name, label) in makers.iter().filter(|(n, _)| makes(config, n, slot)) {
                for model in slot_models(config, name, slot, false) {
                    options.push(json!({"value": format!("{name}/{model}"), "label": format!("{label} · {model}")}));
                }
            }
            if options.is_empty() {
                return None;
            }
            let default = studio
                .get(&slot)
                .cloned()
                .or_else(|| first_for(config, slot.kinds()[0]))
                .map(|p| format!("{} · {}", label_of(config, &p.provider), p.model))
                .unwrap_or_default();
            let value = own.get(&slot).map(|p| format!("{}/{}", p.provider, p.model)).unwrap_or_default();
            if !value.is_empty() && !options.iter().any(|o| o["value"] == value) {
                options.insert(0, json!({"value": value, "label": value}));
            }
            let mut row =
                json!({"id": slot.id(), "label": slot.label(), "value": value, "default": default, "options": options});
            if slot == Slot::Video {
                let effective = own
                    .get(&slot)
                    .cloned()
                    .or_else(|| studio.get(&slot).cloned())
                    .or_else(|| first_for(config, slot.kinds()[0]));
                row["capabilities"] = effective.as_ref().map_or(Value::Null, |p| capability(config, p));
            }
            Some(row)
        })
        .collect();
    json!({"slots": rows})
}

/// Check that `provider` makes `slot` (an id such as `video`), for a project's pick.
pub fn check_pick(config: &Config, slot: &str, provider: &str) -> Result<(), String> {
    let slot = slot_of(slot)?;
    if provider.is_empty() {
        return Ok(());
    }
    if !m::providers(config).iter().any(|(n, _)| n == provider) {
        return Err(format!("there is no provider {provider:?} that makes media"));
    }
    if !makes(config, provider, slot) {
        return Err(format!("{} doesn't make {}", label_of(config, provider), slot.label().to_lowercase()));
    }
    Ok(())
}

/// What `kind` is made with, with the key it needs: the project's pick for its slot, else Studio's, made fit for
/// `kind`, else the first provider that makes it. A call that names a model uses it in place of the pick's.
pub fn use_for(config: &Config, kind: Kind) -> Result<Use, String> {
    use_named(config, kind).map(|(_, u)| u)
}

/// [`use_for`], with the name of the provider it uses.
pub fn use_named(config: &Config, kind: Kind) -> Result<(String, Use), String> {
    let slot = Slot::of(kind);
    let studio = picks_in(&kept()).remove(&slot);
    let own = if config.space.is_some() { project_picks_checked(config)? } else { project_picks(config) }.remove(&slot);
    let place = if own.is_some() { "on the project's page" } else { "in Settings > Studio" };
    // The project's pick speaks in Studio's voice when it is the same provider's.
    let picked = match (own, studio) {
        (Some(mut p), Some(s)) => {
            if p.provider == s.provider {
                p.voice = s.voice;
            }
            Some(p)
        }
        (own, studio) => own.or(studio),
    };
    if let Some(p) = &picked {
        if !m::providers(config).iter().any(|(n, _)| *n == p.provider) {
            return Err(format!("The provider for {} was removed. Pick another {place}.", slot.label().to_lowercase()));
        }
    }
    let pick = match picked.and_then(|p| fitted(config, p, kind)).or_else(|| first_for(config, kind)) {
        Some(p) => p,
        None => {
            return Err(format!(
                "No provider makes {} yet. Add one in Settings > Providers.",
                kind.label().to_lowercase()
            ))
        }
    };
    let model = pick.model;
    let endpoint = m::endpoint(config, &pick.provider)?;
    let mut voice = pick.voice;
    if kind == Kind::TextToSpeech && voice.is_empty() && endpoint.protocol == Protocol::OpenAi {
        voice = m::OPENAI_VOICES[0].into();
    }
    Ok((pick.provider, Use { endpoint, model, voice }))
}

/// What makes `kind`, in a few words: `Deepgram (nova-3)`.
pub fn name_for(config: &Config, kind: Kind) -> String {
    use_for(config, kind).map_or_else(
        |_| kind.label().into(),
        |u| if u.model.is_empty() { u.endpoint.name } else { format!("{} ({})", u.endpoint.name, u.model) },
    )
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

/// Settings > Studio's slots, each with its pick, as the pane draws them. `listed` are the providers the person has
/// in Settings > Providers; the others aren't offered.
pub fn view(config: &Config, listed: &[String]) -> Value {
    let k = kept();
    let picks = picks_in(&k);
    let makers: Vec<(String, String)> = m::providers(config).into_iter().filter(|(n, _)| listed.contains(n)).collect();
    let kinds: Vec<Value> = Slot::ALL
        .iter()
        .map(|&slot| {
            let offered: Vec<&(String, String)> = makers.iter().filter(|(n, _)| makes(config, n, slot)).collect();
            let pick = picks
                .get(&slot)
                .cloned()
                .filter(|p| offered.iter().any(|(n, _)| *n == p.provider))
                .or_else(|| first_for(config, slot.kinds()[0]))
                .unwrap_or_default();
            let provider =
                offered.iter().find(|(n, _)| *n == pick.provider).map(|(n, _)| n.clone()).unwrap_or_default();
            let models = if provider.is_empty() { vec![] } else { slot_models(config, &provider, slot, true) };
            let mut row = json!({
                "id": slot.id(), "label": slot.label(),
                "provider": provider,
                "model": pick.model, "models": models,
                "providers": offered.iter().map(|(n, l)| json!({"id": n, "name": l})).collect::<Vec<_>>(),
            });
            if slot == Slot::Video && !provider.is_empty() {
                row["capabilities"] = capability(config, &pick);
            }
            if slot == Slot::TextToSpeech {
                let listed = (!provider.is_empty()).then(|| m::endpoint(config, &provider).and_then(|e| voices(&e)));
                let (list, error) = match listed {
                    Some(Ok(list)) => (list, Value::Null),
                    Some(Err(e)) => (vec![], json!(e)),
                    None => (vec![], Value::Null),
                };
                let voice = if list.iter().any(|(id, _)| *id == pick.voice) {
                    pick.voice.clone()
                } else {
                    list.first().map(|(id, _)| id.clone()).unwrap_or_default()
                };
                row["voice"] = json!(voice);
                row["voices"] =
                    json!(list.into_iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>());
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
        Config {
            providers: providers.as_object().cloned().unwrap_or_default().into_iter().collect(),
            ..Default::default()
        }
    }

    #[test]
    fn slots_are_picked_from_the_providers_media_models() {
        let (_one, _dir) = home();
        let c = config(json!({
            // Its voices are asked of an address where nothing answers.
            "elevenlabs": {"api_base": "http://127.0.0.1:9"},
            "studio-proxy": {"type": "fal", "label": "Studio Proxy", "api_base": "https://fal.example.com", "api_key_env": "STUDIO_PROXY_KEY", "list_models": false,
                             "models": {"fal-ai/some-new-model": {"input": ["text"], "output": "image"},
                                        "fal-ai/edit-model": {"input": ["image"], "output": "image"}}}
        }));
        leeway_providers::http::set_api_key("STUDIO_PROXY_KEY", Some("k".into()));
        leeway_providers::http::set_api_key("ELEVENLABS_API_KEY", Some("e".into()));
        assert!(pick(&c, "speech_to_text", "studio-proxy", "", "")
            .unwrap_err()
            .contains("Studio Proxy doesn't make speech to text"));
        pick(&c, "image", "studio-proxy", "fal-ai/some-new-model", "").unwrap();
        let u = use_for(&c, Kind::TextToImage).unwrap();
        assert_eq!(
            (u.endpoint.base.as_str(), u.model.as_str(), u.endpoint.protocol),
            ("https://fal.example.com", "fal-ai/some-new-model", Protocol::Fal)
        );
        // From a picture, the provider's model that starts from one is used.
        assert_eq!(use_for(&c, Kind::ImageToImage).unwrap().model, "fal-ai/edit-model");
        // A model typed in that Leeway doesn't know is used as it is.
        pick(&c, "image", "studio-proxy", "fal-ai/brand-new", "").unwrap();
        assert_eq!(use_for(&c, Kind::ImageToImage).unwrap().model, "fal-ai/brand-new");
        // Picking a provider again keeps its model; another starts on its first.
        pick(&c, "image", "studio-proxy", "", "").unwrap();
        assert_eq!(picks()[&Slot::Image].model, "fal-ai/brand-new");
        // A slot with no pick is made by the first provider that can.
        assert_eq!(use_for(&c, Kind::TextToSound).unwrap().endpoint.name, "ElevenLabs");
        assert_eq!(name_for(&c, Kind::SpeechToText), "ElevenLabs (scribe_v2)");
        assert!(use_for(&c, Kind::VideoToText).unwrap_err().contains("No provider makes video to text yet"));
        let v = view(&c, &["elevenlabs".into(), "studio-proxy".into()]);
        let rows = v["kinds"].as_array().unwrap();
        let ids: Vec<&str> = rows.iter().map(|k| k["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["speech_to_text", "text_to_speech", "video_to_text", "image", "video", "sound"]);
        let image = rows.iter().find(|k| k["id"] == "image").unwrap();
        assert_eq!((image["provider"].as_str(), image["label"].as_str()), (Some("studio-proxy"), Some("Images")));
        assert_eq!(image["providers"].as_array().unwrap().len(), 1);
        assert_eq!(image["models"], json!(["fal-ai/some-new-model", "fal-ai/edit-model"]));
        // Unlisted providers aren't offered.
        let v = view(&c, &[]);
        assert!(v["kinds"].as_array().unwrap().iter().all(|k| k["providers"].as_array().unwrap().is_empty()));
        pick(&c, "image", "", "", "").unwrap();
        assert!(!picks().contains_key(&Slot::Image));
        leeway_providers::http::set_api_key("ELEVENLABS_API_KEY", None);
        leeway_providers::http::set_api_key("STUDIO_PROXY_KEY", None);
    }

    #[test]
    fn a_project_picks_its_own_models_over_studios() {
        let (_one, _dir) = home();
        let mut c = config(json!({
            "studio-proxy": {"type": "fal", "label": "Studio Proxy", "api_base": "https://fal.example.com", "api_key_env": "STUDIO_PROXY_KEY", "list_models": false,
                             "models": {"fal-ai/one": {"input": ["text"], "output": "image"}, "fal-ai/two": {"input": ["text"], "output": "image"}}}
        }));
        leeway_providers::http::set_api_key("STUDIO_PROXY_KEY", Some("k".into()));
        pick(&c, "image", "studio-proxy", "fal-ai/one", "").unwrap();
        let path = leeway_core::project::default_path();
        let mut all = leeway_core::project::Projects::default();
        let draft = leeway_core::project::Draft {
            name: "Film".into(),
            workdir: Some(leeway_core::project::Folder::local(std::env::temp_dir())),
            workbench: Some("studio".into()),
            ..Default::default()
        };
        let id = all.create(draft).unwrap().id;
        all.save(&path).unwrap();
        c.project = Some(id.clone());
        // With no pick of its own, the project uses Studio's.
        assert_eq!(use_for(&c, Kind::TextToImage).unwrap().model, "fal-ai/one");
        all.set_media(&id, "image", "studio-proxy", "fal-ai/two").unwrap();
        all.save(&path).unwrap();
        assert_eq!(use_for(&c, Kind::TextToImage).unwrap().model, "fal-ai/two");
        let p = all.get(&id).unwrap().clone();
        let v = project_view(&c, &p.media, &["studio-proxy".into()]);
        let rows = v["slots"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{v}");
        assert_eq!(
            (rows[0]["id"].as_str(), rows[0]["value"].as_str(), rows[0]["default"].as_str()),
            (Some("image"), Some("studio-proxy/fal-ai/two"), Some("Studio Proxy · fal-ai/one"))
        );
        assert_eq!(rows[0]["options"].as_array().unwrap().len(), 2);
        // Back to Studio's pick.
        all.set_media(&id, "image", "", "").unwrap();
        all.save(&path).unwrap();
        assert_eq!(use_for(&c, Kind::TextToImage).unwrap().model, "fal-ai/one");
        assert!(check_pick(&c, "speech_to_text", "studio-proxy").is_err());
        leeway_providers::http::set_api_key("STUDIO_PROXY_KEY", None);
    }

    #[test]
    fn structured_video_uses_exact_project_and_call_overrides_without_switching() {
        let (_one, _dir) = home();
        let model = "kling/v4/reference-to-video";
        let mut c = config(json!({
            "video-proxy": {"type": "fal", "label": "Video Proxy", "api_base": "https://fal.example.com",
                "api_key_env": "VIDEO_PROXY_TEST_KEY", "list_models": false,
                "models": {"ordinary-video": {"input": ["text"], "output": "video"},
                    "kling/v4/reference-to-video": {"input": ["image"], "output": "video"}}},
            "other-video-proxy": {"type": "fal", "label": "Other Video Proxy", "api_base": "https://other.example.com",
                "api_key_env": "OTHER_VIDEO_PROXY_TEST_KEY", "list_models": false,
                "models": {"kling/v4/reference-to-video": {"input": ["image"], "output": "video"}}}
        }));
        leeway_providers::http::set_api_key("VIDEO_PROXY_TEST_KEY", Some("k".into()));
        leeway_providers::http::set_api_key("OTHER_VIDEO_PROXY_TEST_KEY", Some("k".into()));
        pick(&c, "video", "video-proxy", "ordinary-video", "").unwrap();
        // The chosen text-only model is not silently fitted to a different image-to-video model.
        assert_eq!(use_video_named(&c, Kind::ImageToVideo, None, None).unwrap().1.model, "ordinary-video");
        assert_eq!(use_video_named(&c, Kind::ImageToVideo, None, Some(model)).unwrap().1.model, model);
        assert_eq!(
            use_video_named(&c, Kind::ImageToVideo, Some("other-video-proxy"), Some(model)).unwrap().0,
            "other-video-proxy"
        );
        assert!(use_video_named(&c, Kind::ImageToVideo, Some("other-video-proxy"), None).is_err());
        assert_eq!(picks()[&Slot::Video].model, "ordinary-video");
        let path = leeway_core::project::default_path();
        let mut all = leeway_core::project::Projects::default();
        let id = all
            .create(leeway_core::project::Draft {
                name: "Film".into(),
                workdir: Some(leeway_core::project::Folder::local(std::env::temp_dir())),
                workbench: Some("studio".into()),
                ..Default::default()
            })
            .unwrap()
            .id;
        all.set_media(&id, "video", "other-video-proxy", model).unwrap();
        all.save(&path).unwrap();
        c.project = Some(id.clone());
        assert_eq!(use_video_named(&c, Kind::ImageToVideo, None, None).unwrap().0, "other-video-proxy");
        assert_eq!(configured_video_capabilities(&c)["selected"]["capabilities"]["max_total_images"], 10);
        let view = project_view(&c, &all.get(&id).unwrap().media, &["video-proxy".into(), "other-video-proxy".into()]);
        let row = view["slots"].as_array().unwrap().iter().find(|s| s["id"] == "video").unwrap();
        assert_eq!(row["capabilities"]["max_total_images"], 10);
        assert_eq!(picks()[&Slot::Video].model, "ordinary-video");
        c.project = Some("removed-project".into());
        assert!(use_video_named(&c, Kind::ImageToVideo, None, None).unwrap_err().contains("no longer exists"));
        assert!(configured_video_capabilities(&c)["selection_error"].is_string());
        // An explicit provider AND model is still a deliberate choice, not a fallback.
        assert_eq!(use_video_named(&c, Kind::ImageToVideo, Some("video-proxy"), Some(model)).unwrap().0, "video-proxy");
        leeway_providers::http::set_api_key("VIDEO_PROXY_TEST_KEY", None);
        leeway_providers::http::set_api_key("OTHER_VIDEO_PROXY_TEST_KEY", None);
    }

    #[test]
    fn picks_for_each_kind_become_picks_for_each_slot() {
        let (_one, _dir) = home();
        let path = leeway_workbench::settings_path(crate::NAME);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let old = json!({"media": {
            "image_to_image": {"provider": "fal", "model": "fal-ai/flux/dev/image-to-image"},
            "text_to_image": {"provider": "openai", "model": "gpt-image-1"},
            "image_to_video": {"provider": "runway", "model": "gen4_turbo"},
            "text_to_speech": {"provider": "elevenlabs", "model": "eleven_v3", "voice": "v-9"}
        }});
        std::fs::write(&path, old.to_string()).unwrap();
        let p = picks();
        assert_eq!(
            (p[&Slot::Image].provider.as_str(), p[&Slot::Image].model.as_str()),
            ("openai-responses", "gpt-image-1")
        );
        assert_eq!(p[&Slot::Video].provider, "runway");
        assert_eq!(p[&Slot::TextToSpeech].voice, "v-9");
        pick(&Config::default(), "sound", "", "", "").unwrap();
        let kept: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut keys: Vec<&String> = kept["media"].as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(keys, ["image", "text_to_speech", "video"]);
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
        let mut config = serde_json::from_value::<Map<String, Value>>(
            json!({"providers": {"deepgram": {"hidden": true}, "anthropic": {}}}),
        )
        .unwrap();
        assert!(move_providers(&mut config));
        let p = &config["providers"];
        assert_eq!(p["openai-responses"], json!({}));
        assert_eq!(p["deepgram"], json!({}));
        assert_eq!(p["anthropic"], json!({}));
        assert_eq!(
            p["studio-proxy"],
            json!({"type": "fal", "label": "Studio Proxy", "api_base": "https://fal.example.com", "api_key_env": "LEEWAY_MEDIA_STUDIO_PROXY_KEY", "media_api": "fal"})
        );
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
        assert_eq!(p[&Slot::SpeechToText].model, "nova-3");
        assert_eq!(
            (p[&Slot::TextToSpeech].provider.as_str(), p[&Slot::TextToSpeech].voice.as_str()),
            ("elevenlabs", "v-9")
        );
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
