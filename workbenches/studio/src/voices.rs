//! Settings > Studio's speech to text and text to speech, through the API of the provider picked for each (see
//! [`crate::media`]).

use leeway_studio::media::Kind;
use leeway_studio::speech::{Hearing, Speaking};
use serde_json::{json, Value};

/// How speech is heard and spoken: by the providers picked in Settings > Studio.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Voices;

impl Voices {
    pub fn load() -> Voices {
        Voices
    }

    /// How words are heard, with the key the provider needs.
    pub fn hearing(&self) -> Result<Hearing, String> {
        Ok(Hearing::Api(crate::media::use_for(Kind::SpeechToText)?))
    }

    /// How words are spoken, with the key the provider needs.
    pub fn speaking(&self) -> Result<Speaking, String> {
        Ok(Speaking::Api(crate::media::use_for(Kind::TextToSpeech)?))
    }

    /// What hears, in a few words: `Deepgram (nova-3)`.
    pub fn hearing_name(&self) -> String {
        crate::media::name_for(Kind::SpeechToText)
    }
}

/// Settings > Studio's media providers and each kind's pick, as the pane draws them. `held` are the variables of keys
/// Settings > Providers holds, which Studio uses as they are.
pub fn view(held: &[String]) -> Value {
    json!({ "media": crate::media::view(held) })
}
