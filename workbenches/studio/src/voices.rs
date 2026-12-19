//! Studio's speech to text and text to speech, through the provider and model picked for each in Settings > Studio
//! (see [`crate::media`]).

use leeway_core::config::Config;
use leeway_studio::media::Kind;
use leeway_studio::speech::{Hearing, Speaking};
use serde_json::{json, Value};

/// How speech is heard and spoken: by the providers picked in Settings > Studio, reached with `config`'s providers.
#[derive(Clone, Copy, Debug)]
pub struct Voices<'a> {
    config: &'a Config,
}

impl<'a> Voices<'a> {
    pub fn load(config: &'a Config) -> Voices<'a> {
        Voices { config }
    }

    /// How words are heard, with the key the provider needs.
    pub fn hearing(&self) -> Result<Hearing, String> {
        Ok(Hearing::Api(crate::media::use_for(self.config, Kind::SpeechToText)?))
    }

    /// How words are spoken, with the key the provider needs.
    pub fn speaking(&self) -> Result<Speaking, String> {
        Ok(Speaking::Api(crate::media::use_for(self.config, Kind::TextToSpeech)?))
    }

    /// What hears, in a few words: `Deepgram (nova-3)`.
    pub fn hearing_name(&self) -> String {
        crate::media::name_for(self.config, Kind::SpeechToText)
    }
}

/// Settings > Studio's kinds of media and each one's pick, as the pane draws them. `listed` are the providers the
/// person has in Settings > Providers.
pub fn view(config: &Config, listed: &[String]) -> Value {
    json!({ "media": crate::media::view(config, listed) })
}
