//! Voice mode for Leeway: talking to a bot out loud with a speech-to-speech model.
//!
//! A speech-to-speech model hears the person and answers out loud itself, over a live connection: OpenAI's Realtime
//! models and Google's Gemini Live models. Voice mode uses one of them from a provider the person already added in
//! Settings > Providers (OpenAI or Google Gemini), picked in Settings > Voice or when voice mode first starts.
//!
//! What goes over the connection is in [`proto`]. With the `engine` feature, [`live`] runs a conversation: the
//! microphone, with Leeway's own voice taken out of it ([`echo`]), goes to the model, and the model's voice plays on
//! the speaker ([`audio`]). The caller keeps the record: what was heard and said, and the tools the model calls.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub mod proto;
#[cfg(feature = "engine")]
mod audio;
#[cfg(feature = "engine")]
mod echo;
#[cfg(feature = "engine")]
pub mod live;

// ---- The models ------------------------------------------------------------------------------------------------

/// Whose live API a speech-to-speech model speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// OpenAI's Realtime API.
    OpenAi,
    /// Google's Gemini Live API.
    Gemini,
}

impl Kind {
    /// The kind of live API a provider at `api_base` offers, if it has one: OpenAI's own address, or Google's.
    pub fn of_base(api_base: &str) -> Option<Kind> {
        let host = api_base.split("://").nth(1).unwrap_or(api_base).split(['/', ':']).next().unwrap_or("").to_lowercase();
        match host.as_str() {
            "api.openai.com" => Some(Kind::OpenAi),
            "generativelanguage.googleapis.com" => Some(Kind::Gemini),
            _ => None,
        }
    }

    /// The speech-to-speech models it has, best first.
    pub fn models(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Kind::OpenAi => &[("gpt-realtime-2.1", "GPT Realtime 2.1"), ("gpt-realtime-2.1-mini", "GPT Realtime 2.1 mini")],
            Kind::Gemini => &[
                ("gemini-3.8-live", "Gemini 3.8 Live"),
                ("gemini-3.8-live-extended-thinking", "Gemini 3.8 Live (extended thinking)"),
                ("gemini-3.1-flash-live-preview", "Gemini 3.1 Flash Live"),
            ],
        }
    }

    /// The voices its models speak in; the first is the default.
    pub fn voices(self) -> &'static [&'static str] {
        match self {
            Kind::OpenAi => &["marin", "cedar", "alloy", "ash", "ballad", "coral", "echo", "sage", "shimmer", "verse"],
            Kind::Gemini => &["Kore", "Puck", "Charon", "Fenrir", "Aoede", "Leda", "Orus", "Zephyr"],
        }
    }

    /// The voice to use: `picked` when this kind has it, else the default.
    pub fn voice(self, picked: &str) -> &'static str {
        let all = self.voices();
        all.iter().find(|v| v.eq_ignore_ascii_case(picked.trim())).copied().unwrap_or(all[0])
    }
}

/// Whether `model` is one of a live API's speech-to-speech models, by its name: the known ones, and the families'
/// names (`gpt-realtime…`, `…-live…`, `…native-audio…`) for ones that come later.
pub fn is_speech_model(model: &str) -> bool {
    let m = model.trim().to_lowercase();
    let m = m.rsplit('/').next().unwrap_or(&m);
    m.contains("realtime") || m.contains("native-audio") || (m.starts_with("gemini") && m.contains("-live"))
}

// ---- Settings --------------------------------------------------------------------------------------------------

/// Settings > Voice.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// The speech-to-speech model voice mode uses, as `provider/model`; empty until one is picked.
    pub model: String,
    /// The voice it speaks in; empty for the model's default.
    pub voice: String,
    /// The keys that start talking to the primary bot from anywhere, as an accelerator (`CmdOrCtrl+Shift+L`); empty
    /// for none.
    pub talk_shortcut: String,
    /// How the island looks: one of [`PANEL_STYLES`].
    pub panel_style: String,
    /// Where the island opens on the screen under the pointer: one of [`PANEL_PLACES`].
    pub panel_place: String,
}

/// The keys that start talking to the primary bot, until changed in Settings > Voice.
pub const TALK_SHORTCUT: &str = "CmdOrCtrl+Shift+L";

/// The island's looks: joined to the screen's edge like the notch, a floating rounded panel in the app's theme, or a
/// small dot that grows into a panel when the reply comes.
pub const PANEL_STYLES: [&str; 3] = ["notch", "rounded", "dot"];
/// Where the island opens: at the top in the middle, at the top on the right, or at the bottom in the middle, above
/// the taskbar or dock.
pub const PANEL_PLACES: [&str; 3] = ["top-centre", "top-right", "bottom-centre"];

/// The island's look until one is picked: the notch on a Mac, a rounded panel elsewhere.
pub fn default_panel_style() -> &'static str {
    if cfg!(target_os = "macos") { "notch" } else { "rounded" }
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            model: String::new(),
            voice: String::new(),
            talk_shortcut: TALK_SHORTCUT.into(),
            panel_style: default_panel_style().into(),
            panel_place: PANEL_PLACES[0].into(),
        }
    }
}

impl Prefs {
    /// Picks that aren't known replaced by their defaults.
    pub fn normalized(mut self) -> Prefs {
        self.model = self.model.trim().to_string();
        if !self.model.contains('/') {
            self.model.clear();
        }
        self.voice = self.voice.trim().to_string();
        self.talk_shortcut = self.talk_shortcut.trim().to_string();
        if !PANEL_STYLES.contains(&self.panel_style.as_str()) {
            self.panel_style = default_panel_style().into();
        }
        if !PANEL_PLACES.contains(&self.panel_place.as_str()) {
            self.panel_place = PANEL_PLACES[0].into();
        }
        self
    }
}

/// The folders the voice models that ran on this computer were kept in (voice activity, transcription, end of turn,
/// and the library they ran on), in Leeway's model folder. Voice mode no longer uses them.
pub const OLD_FOLDERS: [&str; 6] = [
    "onnx-community--silero-vad",
    "istupakov--parakeet-tdt-0.6b-v3-onnx",
    "LucaR84--cohere-transcribe-2.0-nano-onnx",
    "pipecat-ai--smart-turn-v3",
    "microsoft--onnxruntime-1.23.2",
    "leeway--coreml-cache",
];

/// Delete the [`OLD_FOLDERS`] from `models`, where any are left. Other models in the folder stay (Studio's voice too).
pub fn remove_old_models(models: &std::path::Path) {
    for folder in OLD_FOLDERS {
        let dir = models.join(folder);
        if dir.is_dir() {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// What voice mode can use here, for the window: whether this build has the microphone, and the voices of `kind`.
pub fn status(kind: Option<Kind>) -> Value {
    json!({
        // The desktop app has the microphone; the command-line program's server doesn't.
        "listen": cfg!(feature = "engine"),
        "voices": kind.map(|k| k.voices()).unwrap_or(&[]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_api_comes_from_the_providers_address() {
        assert_eq!(Kind::of_base("https://api.openai.com/v1"), Some(Kind::OpenAi));
        assert_eq!(Kind::of_base("https://generativelanguage.googleapis.com/v1beta/openai"), Some(Kind::Gemini));
        assert_eq!(Kind::of_base("https://openrouter.ai/api/v1"), None);
        assert_eq!(Kind::of_base("http://localhost:11434/v1"), None);
    }

    #[test]
    fn speech_models_are_known_by_name() {
        for kind in [Kind::OpenAi, Kind::Gemini] {
            assert!(kind.models().iter().all(|(id, _)| is_speech_model(id)));
        }
        assert!(is_speech_model("gemini-2.5-flash-native-audio-preview"));
        assert!(!is_speech_model("gpt-5.5"));
        assert!(!is_speech_model("gemini-3-pro"));
    }

    #[test]
    fn voices_fall_back_to_the_default() {
        assert_eq!(Kind::OpenAi.voice("Cedar"), "cedar");
        assert_eq!(Kind::OpenAi.voice("af_heart"), "marin");
        assert_eq!(Kind::Gemini.voice(""), "Kore");
    }

    #[test]
    fn old_settings_read_as_the_defaults() {
        let old: Prefs = serde_json::from_str(r#"{"enabled":true,"transcription":"parakeet-v3","voice":"af_heart"}"#).unwrap();
        let p = old.normalized();
        assert_eq!((p.model.as_str(), p.panel_place.as_str()), ("", "top-centre"));
        let p = Prefs { panel_style: "square".into(), model: "gpt-realtime".into(), ..Prefs::default() }.normalized();
        assert_eq!((p.panel_style.as_str(), p.model.as_str()), (default_panel_style(), ""));
    }
}
