//! Settings > Studio's speech to text and text to speech: through the API of the provider picked for each (see
//! [`crate::media`]), or on this computer with which model and voice, and the models on this computer.

use leeway_studio::media::Kind;
use leeway_studio::speech::{self, Hearing, Speaking};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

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
    pub say_on: String,
    /// Kokoro's voice id.
    pub say_voice: String,
}

impl Default for Voices {
    fn default() -> Voices {
        Voices { hear_on: API.into(), hear_model: speech::PARAKEET.into(), say_on: API.into(), say_voice: speech::kokoro_voices()[0].0.into() }
    }
}

const KEYS: [&str; 4] = ["hear_on", "hear_model", "say_on", "say_voice"];

fn kept() -> Map<String, Value> {
    leeway_workbench::kept_settings(crate::NAME)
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
            say_on: get("say_on", &on, &d.say_on),
            say_voice: get("say_voice", &|v| speech::kokoro_voices().iter().any(|(id, _)| *id == v), &d.say_voice),
        }
    }

    /// Keep `value` as the pick for `key`.
    pub fn set(key: &str, value: &str) -> Result<(), String> {
        if !KEYS.contains(&key) {
            return Err(format!("Studio has no setting {key}"));
        }
        let mut k = kept();
        k.insert(key.into(), Value::String(value.into()));
        let after = Voices::from(&k);
        let took = match key {
            "hear_on" => after.hear_on == value,
            "hear_model" => after.hear_model == value,
            "say_on" => after.say_on == value,
            _ => after.say_voice == value,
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

    /// How words are heard, with the key the provider needs.
    pub fn hearing(&self) -> Result<Hearing, String> {
        if self.hear_on == THIS_COMPUTER {
            return Ok(Hearing::Local { models: models_dir(), model: self.hear_model.clone() });
        }
        Ok(Hearing::Api(crate::media::use_for(Kind::SpeechToText)?))
    }

    /// How words are spoken, with the key the provider needs.
    pub fn speaking(&self) -> Result<Speaking, String> {
        if self.say_on == THIS_COMPUTER {
            return Ok(Speaking::Local { models: models_dir(), voice: self.say_voice.clone() });
        }
        Ok(Speaking::Api(crate::media::use_for(Kind::TextToSpeech)?))
    }

    /// What hears, in a few words: `Parakeet 0.6B (English)` or `Deepgram (nova-3)`.
    pub fn hearing_name(&self) -> String {
        if self.hear_on == THIS_COMPUTER {
            speech::local_model(&self.hear_model).map_or_else(|| self.hear_model.clone(), |m| m.name.to_string())
        } else {
            crate::media::name_for(Kind::SpeechToText)
        }
    }
}

/// Settings > Studio's speech and voice rows, the media providers and the models on this computer, as the pane draws
/// them. `held` are the variables of keys Settings > Providers holds, which Studio uses as they are.
pub fn view(held: &[String]) -> Value {
    let v = Voices::load();
    let dir = models_dir();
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
            "on": v.hear_on, "model": v.hear_model,
            "models": hear_models().iter().map(|m| json!({"id": m.id, "name": m.name})).collect::<Vec<_>>(),
        },
        "say": {
            "on": v.say_on, "voice": v.say_voice,
            "voices": speech::kokoro_voices().iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
        },
        "media": crate::media::view(held),
        "models": models,
    })
}
