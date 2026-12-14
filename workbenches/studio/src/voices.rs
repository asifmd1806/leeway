//! Settings > Studio's speech to text and text to speech: on this computer or through an API, which model, service
//! and voice, the API keys for services Settings > Providers doesn't hold, and the models on this computer.

use leeway_studio::speech::{self, Api, Hearing, Service, Speaking};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

pub const THIS_COMPUTER: &str = "This computer";
pub const API: &str = "API";

/// Leeway's model folder, where models that run on this computer are kept.
pub fn models_dir() -> PathBuf {
    leeway_core::config::home().join("models")
}

/// Start downloading the local model `id` into the model folder.
pub fn download(id: &str) -> Result<(), String> {
    speech::download(&models_dir(), id)
}

/// Stop the download of the local model `id`.
pub fn cancel(id: &str) {
    speech::cancel_download(id);
}

/// Delete the local model `id` from the model folder.
pub fn remove(id: &str) -> Result<(), String> {
    speech::remove(&models_dir(), id)
}

/// The person's picks, as kept in Studio's settings file.
#[derive(Clone, Debug, PartialEq)]
pub struct Voices {
    pub hear_on: String,
    /// A local model's id.
    pub hear_model: String,
    /// A service's name.
    pub hear_service: String,
    pub say_on: String,
    /// Kokoro's voice id.
    pub say_voice: String,
    pub say_service: String,
    /// The service's voice id; empty for its first.
    pub say_api_voice: String,
}

impl Default for Voices {
    fn default() -> Voices {
        Voices {
            hear_on: THIS_COMPUTER.into(),
            hear_model: speech::PARAKEET.into(),
            hear_service: Service::OpenAi.label().into(),
            say_on: THIS_COMPUTER.into(),
            say_voice: speech::kokoro_voices()[0].0.into(),
            say_service: Service::OpenAi.label().into(),
            say_api_voice: String::new(),
        }
    }
}

const KEYS: [&str; 7] = ["hear_on", "hear_model", "hear_service", "say_on", "say_voice", "say_service", "say_api_voice"];

fn kept() -> Map<String, Value> {
    std::fs::read(leeway_workbench::settings_path(crate::NAME)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn hear_models() -> Vec<speech::LocalModel> {
    speech::LOCAL_MODELS.into_iter().filter(|m| m.id != speech::KOKORO).collect()
}

impl Voices {
    /// The picks kept, each one that is no longer an option read as its default.
    pub fn load() -> Voices {
        Voices::from(&kept())
    }

    fn from(k: &Map<String, Value>) -> Voices {
        let d = Voices::default();
        let get = |key: &str, ok: &dyn Fn(&str) -> bool, or: &str| k.get(key).and_then(Value::as_str).filter(|v| ok(v)).unwrap_or(or).to_string();
        let on = |v: &str| v == THIS_COMPUTER || v == API;
        Voices {
            hear_on: get("hear_on", &on, &d.hear_on),
            hear_model: get("hear_model", &|v| hear_models().iter().any(|m| m.id == v), &d.hear_model),
            hear_service: get("hear_service", &|v| Service::HEARING.iter().any(|s| s.label() == v), &d.hear_service),
            say_on: get("say_on", &on, &d.say_on),
            say_voice: get("say_voice", &|v| speech::kokoro_voices().iter().any(|(id, _)| *id == v), &d.say_voice),
            say_service: get("say_service", &|v| Service::SPEAKING.iter().any(|s| s.label() == v), &d.say_service),
            say_api_voice: get("say_api_voice", &|_| true, ""),
        }
    }

    /// Keep `value` as the pick for `key`. A new speaking service starts on its first voice.
    pub fn set(key: &str, value: &str) -> Result<(), String> {
        if !KEYS.contains(&key) {
            return Err(format!("Studio has no setting {key}"));
        }
        let mut k = kept();
        if key == "say_service" && k.get("say_service").and_then(Value::as_str) != Some(value) {
            k.remove("say_api_voice");
        }
        k.insert(key.into(), Value::String(value.into()));
        let after = Voices::from(&k);
        let took = match key {
            "hear_on" => after.hear_on == value,
            "hear_model" => after.hear_model == value,
            "hear_service" => after.hear_service == value,
            "say_on" => after.say_on == value,
            "say_voice" => after.say_voice == value,
            "say_service" => after.say_service == value,
            _ => true,
        };
        if !took {
            return Err(format!("{value:?} isn't one of the choices for {key}"));
        }
        let path = leeway_workbench::settings_path(crate::NAME);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, serde_json::to_string_pretty(&k).map_err(|e| e.to_string())? + "\n").map_err(|e| e.to_string())
    }

    /// How words are heard, with the key the service needs.
    pub fn hearing(&self) -> Result<Hearing, String> {
        if self.hear_on == THIS_COMPUTER {
            return Ok(Hearing::Local { models: models_dir(), model: self.hear_model.clone() });
        }
        Ok(Hearing::Api(api(&self.hear_service)?))
    }

    /// How words are spoken, with the key the service needs.
    pub fn speaking(&self) -> Result<Speaking, String> {
        if self.say_on == THIS_COMPUTER {
            return Ok(Speaking::Local { models: models_dir(), voice: self.say_voice.clone() });
        }
        let api = api(&self.say_service)?;
        let voice = match (api.service, self.say_api_voice.as_str()) {
            (Service::OpenAi, "") => speech::OPENAI_VOICES[0].to_string(),
            (_, v) => v.to_string(),
        };
        Ok(Speaking::Api { api, voice })
    }

    /// What hears, in a few words: `Parakeet 0.6B (English)` or `Deepgram`.
    pub fn hearing_name(&self) -> String {
        if self.hear_on == THIS_COMPUTER {
            speech::local_model(&self.hear_model).map_or_else(|| self.hear_model.clone(), |m| m.name.to_string())
        } else {
            self.hear_service.clone()
        }
    }
}

fn api(service: &str) -> Result<Api, String> {
    let service = Service::from_label(service).ok_or_else(|| format!("there is no service {service:?}"))?;
    let key = leeway_providers::http::api_key(service.key_env()).ok_or_else(|| format!("There's no {} API key yet. Add one in Settings > Studio.", service.label()))?;
    Ok(Api { service, key, base: None })
}

/// ElevenLabs' voices, read once for each key.
fn api_voices(api: &Api) -> Result<Vec<(String, String)>, String> {
    static SEEN: OnceLock<Mutex<HashMap<(String, String), Vec<(String, String)>>>> = OnceLock::new();
    if api.service == Service::OpenAi {
        return speech::api_voices(api);
    }
    let seen = SEEN.get_or_init(|| Mutex::new(HashMap::new()));
    let at = (api.service.label().to_string(), api.key.clone());
    if let Some(v) = seen.lock().ok().and_then(|s| s.get(&at).cloned()) {
        return Ok(v);
    }
    let v = speech::api_voices(api)?;
    if let Ok(mut s) = seen.lock() {
        s.insert(at, v.clone());
    }
    Ok(v)
}

/// The services that need a key row: those picked, but OpenAI when Settings > Providers has it (`openai_added`).
fn key_rows(v: &Voices, openai_added: bool) -> Vec<Service> {
    let mut rows = vec![];
    for (on, service) in [(&v.hear_on, &v.hear_service), (&v.say_on, &v.say_service)] {
        if on != API {
            continue;
        }
        if let Some(s) = Service::from_label(service) {
            if !(s == Service::OpenAi && openai_added) && !rows.contains(&s) {
                rows.push(s);
            }
        }
    }
    rows
}

/// Settings > Studio's speech and voice rows, the API keys they need and the models on this computer, as the pane
/// draws them. `openai_added` says Settings > Providers holds OpenAI, whose key Studio then uses.
pub fn view(openai_added: bool) -> Value {
    let v = Voices::load();
    let dir = models_dir();
    let named = |list: Vec<(String, String)>| list.into_iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>();
    let (api_voices, api_voice, voices_error) = if v.say_on == API {
        // OpenAI's voices are a fixed list, there before its key is.
        let listed = if Service::from_label(&v.say_service) == Some(Service::OpenAi) {
            Ok(speech::OPENAI_VOICES.iter().map(|id| (id.to_string(), capitalised(id))).collect())
        } else {
            api(&v.say_service).and_then(|a| api_voices(&a))
        };
        match listed {
            Ok(list) => {
                let pick = if list.iter().any(|(id, _)| *id == v.say_api_voice) { v.say_api_voice.clone() } else { list.first().map(|(id, _)| id.clone()).unwrap_or_default() };
                (named(list), pick, Value::Null)
            }
            Err(e) => (vec![], String::new(), json!(e)),
        }
    } else {
        (vec![], String::new(), Value::Null)
    };
    let models: Vec<Value> = speech::LOCAL_MODELS
        .iter()
        .map(|m| {
            let d = speech::download_state(m.id).unwrap_or_default();
            json!({
                "id": m.id, "name": m.name, "does": m.does, "bytes": speech::model_bytes(m.id),
                "present": speech::model_present(&dir, m.id),
                "running": d.running, "fraction": d.fraction, "preparing": d.preparing, "error": d.error,
            })
        })
        .collect();
    json!({
        "hear": {
            "on": v.hear_on, "model": v.hear_model, "service": v.hear_service,
            "models": hear_models().iter().map(|m| json!({"id": m.id, "name": m.name})).collect::<Vec<_>>(),
            "services": Service::HEARING.iter().map(|s| s.label()).collect::<Vec<_>>(),
        },
        "say": {
            "on": v.say_on, "voice": v.say_voice, "service": v.say_service,
            "voices": speech::kokoro_voices().iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
            "services": Service::SPEAKING.iter().map(|s| s.label()).collect::<Vec<_>>(),
            "api_voice": api_voice, "api_voices": api_voices, "api_voices_error": voices_error,
        },
        "keys": key_rows(&v, openai_added).iter().map(|s| json!({
            "service": s.label(), "env": s.key_env(), "saved": leeway_providers::http::api_key(s.key_env()).is_some(),
        })).collect::<Vec<_>>(),
        "models": models,
    })
}

/// The variable `service`'s key is kept under.
pub fn key_env(service: &str) -> Result<&'static str, String> {
    Service::from_label(service).map(Service::key_env).ok_or_else(|| format!("there is no service {service:?}"))
}

fn capitalised(word: &str) -> String {
    let mut c = word.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_rows_leave_out_openai_when_providers_has_it() {
        let mut v = Voices::default();
        assert!(key_rows(&v, false).is_empty());
        v.hear_on = API.into();
        v.say_on = API.into();
        assert_eq!(key_rows(&v, false), vec![Service::OpenAi]);
        assert!(key_rows(&v, true).is_empty());
        v.hear_service = "Deepgram".into();
        v.say_service = "ElevenLabs".into();
        assert_eq!(key_rows(&v, true), vec![Service::Deepgram, Service::ElevenLabs]);
    }
}
