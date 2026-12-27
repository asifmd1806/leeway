//! Media made through providers' APIs: speech to text, text to speech, pictures, video and sound.
//!
//! Media models belong to providers, like chat models do. A provider that makes media is one Leeway knows (OpenAI,
//! Google Gemini and Groq beside their chat models; ElevenLabs, Deepgram, Cohere, fal, Replicate and Runway, which
//! make media only) or one of the person's own in config.json. Each media model says what it takes in and what it
//! makes (`input` and `output`), so a model is any pairing a provider offers, and its provider's [`Protocol`] says how
//! it is called. A provider's media models come from Leeway's notes ([`notes`]), the provider's own list where its API
//! has one (OpenAI, Gemini), and the models its config.json entry lists with an `output` ([`models`]).
//!
//! Nothing here keeps choices: callers pick a provider and a model, [`endpoint`] reaches the provider with its key,
//! headers and address as its other calls do, and a [`Use`] carries the model.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use leeway_core::catalog::{self, ModelInfo};
use leeway_core::config::Config;
use serde_json::{json, Map, Value};

mod describe;
mod lists;
mod make;
mod providers;
mod request;
mod services;
mod speak;
#[cfg(test)]
mod tests;
mod transcribe;
mod video;

pub use describe::*;
pub use lists::*;
pub use make::*;
pub use providers::*;
pub use services::*;
pub use speak::*;
pub use transcribe::*;
pub use video::*;

#[cfg(test)]
use describe::gemini_upload_url;
use lists::cant;
use make::{b64, wait};
#[cfg(test)]
use make::{ext_in_url, runway_ratio};
use request::{wav, Form};
use services::add_io;
use transcribe::model_or;

/// The rate of the sound that is heard: mono, 16 kHz.
pub const HEARING_RATE: u32 = 16_000;

/// One word heard, on the timeline clock.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub start_us: i64,
    pub end_us: i64,
    pub text: String,
}

/// A kind of media a service makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    SpeechToText,
    TextToSpeech,
    TextToImage,
    ImageToImage,
    TextToVideo,
    ImageToVideo,
    TextToSound,
    VideoToText,
}

impl Kind {
    pub const ALL: [Kind; 8] = [
        Kind::SpeechToText,
        Kind::TextToSpeech,
        Kind::TextToImage,
        Kind::ImageToImage,
        Kind::TextToVideo,
        Kind::ImageToVideo,
        Kind::TextToSound,
        Kind::VideoToText,
    ];

    /// Its id in settings and in the agent's tools.
    pub fn id(self) -> &'static str {
        match self {
            Kind::SpeechToText => "speech_to_text",
            Kind::TextToSpeech => "text_to_speech",
            Kind::TextToImage => "text_to_image",
            Kind::ImageToImage => "image_to_image",
            Kind::TextToVideo => "text_to_video",
            Kind::ImageToVideo => "image_to_video",
            Kind::TextToSound => "text_to_sound",
            Kind::VideoToText => "video_to_text",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::SpeechToText => "Speech to text",
            Kind::TextToSpeech => "Text to speech",
            Kind::TextToImage => "Text to image",
            Kind::ImageToImage => "Image to image",
            Kind::TextToVideo => "Text to video",
            Kind::ImageToVideo => "Image to video",
            Kind::TextToSound => "Text to sound",
            Kind::VideoToText => "Video to text",
        }
    }

    pub fn from_id(id: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.id() == id)
    }

    /// What it makes, as a model's `output` says it.
    pub fn output(self) -> &'static str {
        match self {
            Kind::SpeechToText | Kind::VideoToText => "text",
            Kind::TextToSpeech => "speech",
            Kind::TextToImage | Kind::ImageToImage => "image",
            Kind::TextToVideo | Kind::ImageToVideo => "video",
            Kind::TextToSound => "sound",
        }
    }

    /// What it takes in, as a model's `input` says it.
    pub fn input(self) -> &'static str {
        match self {
            Kind::SpeechToText => "audio",
            Kind::VideoToText => "video",
            Kind::ImageToImage | Kind::ImageToVideo => "image",
            _ => "text",
        }
    }

    /// Whether a model that takes `input` and makes `output` does it.
    pub fn fits(self, input: &[String], output: &str) -> bool {
        output == self.output() && input.iter().any(|i| i == self.input())
    }

    /// Whether it starts from a picture.
    pub fn takes_image(self) -> bool {
        matches!(self, Kind::ImageToImage | Kind::ImageToVideo)
    }

    /// The folder under the project's `media/` that what it makes goes in.
    pub fn folder(self) -> &'static str {
        match self {
            Kind::TextToImage | Kind::ImageToImage => "images",
            Kind::TextToVideo | Kind::ImageToVideo => "video",
            Kind::TextToSound => "sound",
            Kind::TextToSpeech | Kind::SpeechToText => "voice",
            Kind::VideoToText => "text",
        }
    }

    /// The extension of what it makes when the service doesn't say.
    fn ext(self) -> &'static str {
        match self {
            Kind::TextToImage | Kind::ImageToImage => "png",
            Kind::TextToVideo | Kind::ImageToVideo => "mp4",
            _ => "mp3",
        }
    }

    /// Words a model's name has when it makes this kind, to sort a service's whole model list.
    fn hints(self) -> &'static [&'static str] {
        match self {
            Kind::SpeechToText => &["whisper", "transcri", "stt", "scribe", "nova"],
            Kind::TextToSpeech => &["tts", "speech", "voice"],
            Kind::TextToImage | Kind::ImageToImage => &["image", "imagen", "nano-banana", "dall-e", "flux"],
            Kind::TextToVideo | Kind::ImageToVideo => &["video", "veo", "gemini-omni", "sora", "gen4", "kling"],
            Kind::TextToSound => &["sound", "audio", "music"],
            // A chat model's name doesn't say whether it watches video: only Leeway's notes and config.json say.
            Kind::VideoToText => &[],
        }
    }
}

/// How a service is called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    OpenAi,
    Deepgram,
    ElevenLabs,
    Cohere,
    Gemini,
    Fal,
    Replicate,
    Runway,
}

impl Protocol {
    pub const ALL: [Protocol; 8] = [
        Protocol::OpenAi,
        Protocol::Deepgram,
        Protocol::ElevenLabs,
        Protocol::Cohere,
        Protocol::Gemini,
        Protocol::Fal,
        Protocol::Replicate,
        Protocol::Runway,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Protocol::OpenAi => "openai",
            Protocol::Deepgram => "deepgram",
            Protocol::ElevenLabs => "elevenlabs",
            Protocol::Cohere => "cohere",
            Protocol::Gemini => "gemini",
            Protocol::Fal => "fal",
            Protocol::Replicate => "replicate",
            Protocol::Runway => "runway",
        }
    }

    /// Its name, as an endpoint of the person's own picks it.
    pub fn label(self) -> &'static str {
        match self {
            Protocol::OpenAi => "OpenAI API",
            Protocol::Deepgram => "Deepgram API",
            Protocol::ElevenLabs => "ElevenLabs API",
            Protocol::Cohere => "Cohere API",
            Protocol::Gemini => "Gemini API",
            Protocol::Fal => "fal API",
            Protocol::Replicate => "Replicate API",
            Protocol::Runway => "Runway API",
        }
    }

    pub fn from_id(id: &str) -> Option<Protocol> {
        Protocol::ALL.into_iter().find(|p| p.id() == id)
    }

    /// The kinds of media it makes.
    pub fn kinds(self) -> &'static [Kind] {
        use Kind::*;
        match self {
            Protocol::OpenAi => &[SpeechToText, TextToSpeech, TextToImage, ImageToImage, TextToVideo, ImageToVideo],
            Protocol::Deepgram | Protocol::Cohere => &[SpeechToText],
            Protocol::ElevenLabs => &[SpeechToText, TextToSpeech, TextToSound],
            Protocol::Gemini => &[TextToImage, ImageToImage, TextToVideo, ImageToVideo, VideoToText],
            Protocol::Fal | Protocol::Replicate => &[TextToImage, ImageToImage, TextToVideo, ImageToVideo, TextToSound],
            Protocol::Runway => &[TextToImage, TextToVideo, ImageToVideo],
        }
    }

    /// The service's own address.
    pub fn base(self) -> &'static str {
        match self {
            Protocol::OpenAi => "https://api.openai.com/v1",
            Protocol::Deepgram => "https://api.deepgram.com",
            Protocol::ElevenLabs => "https://api.elevenlabs.io",
            Protocol::Cohere => "https://api.cohere.com",
            Protocol::Gemini => "https://generativelanguage.googleapis.com/v1beta",
            Protocol::Fal => "https://queue.fal.run",
            Protocol::Replicate => "https://api.replicate.com/v1",
            Protocol::Runway => "https://api.dev.runwayml.com/v1",
        }
    }

    /// How the provider `name`, which speaks the chat API `kind` (a built-in provider's name, or a media service's),
    /// is called for media: `media_api` when its config.json entry says, else by its API. None for a provider that
    /// makes no media here (Anthropic, Bedrock, Vertex, a ChatGPT plan).
    pub fn of(name: &str, kind: &str, media_api: Option<&str>) -> Option<Protocol> {
        if let Some(api) = media_api {
            return Protocol::from_id(api);
        }
        if name == "gemini" {
            return Some(Protocol::Gemini);
        }
        match kind {
            "openai-responses" | "openai-chat" => Some(Protocol::OpenAi),
            other => Protocol::from_id(other).filter(|p| !matches!(p, Protocol::OpenAi | Protocol::Gemini)),
        }
    }
}

/// A provider to call: its protocol, name, address and key.
#[derive(Clone, Debug)]
pub struct Endpoint {
    pub protocol: Protocol,
    pub name: String,
    /// Its address, such as `https://api.openai.com/v1`.
    pub base: String,
    pub key: String,
    /// Headers of its own (config.json's `headers` and `headers_command`), sent with every request.
    pub extra: Vec<(String, String)>,
}

/// A provider and the model (and, to speak, the voice) to make media with.
#[derive(Clone, Debug)]
pub struct Use {
    pub endpoint: Endpoint,
    pub model: String,
    /// The voice's id, to speak; empty for the service's first.
    pub voice: String,
}

impl Endpoint {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base.trim_end_matches('/'))
    }

    fn headers(&self) -> Vec<(&'static str, String)> {
        let mut h = vec![match self.protocol {
            Protocol::OpenAi | Protocol::Cohere | Protocol::Replicate | Protocol::Runway => {
                ("Authorization", format!("Bearer {}", self.key))
            }
            Protocol::Deepgram => ("Authorization", format!("Token {}", self.key)),
            Protocol::ElevenLabs => ("xi-api-key", self.key.clone()),
            Protocol::Gemini => ("x-goog-api-key", self.key.clone()),
            Protocol::Fal => ("Authorization", format!("Key {}", self.key)),
        }];
        if self.protocol == Protocol::Runway {
            h.push(("X-Runway-Version", "2024-11-06".into()));
        }
        h
    }

    /// A request to `url` (a whole address) with the key, giving up after `overall_s` seconds.
    fn request(&self, method: &str, url: &str, overall_s: u64) -> ureq::Request {
        let mut r = crate::http::agent_for(url, Some(overall_s), None).request(method, url);
        for (h, v) in crate::http::with_extra(self.headers(), &self.extra) {
            r = r.set(h, &v);
        }
        r
    }

    fn get(&self, url: &str) -> Result<Value, String> {
        json_of(self.request("GET", url, 60).call().map_err(|e| self.failed(e))?)
    }

    fn post_json(&self, path: &str, body: &Value, overall_s: u64) -> Result<Value, String> {
        json_of(self.request("POST", &self.url(path), overall_s).send_json(body.clone()).map_err(|e| self.failed(e))?)
    }

    fn post_form(&self, path: &str, form: Form) -> Result<Value, String> {
        let (kind, body) = form.finish();
        json_of(
            self.request("POST", &self.url(path), 1800)
                .set("Content-Type", &kind)
                .send_bytes(&body)
                .map_err(|e| self.failed(e))?,
        )
    }

    /// A failed request, in words: the service's own message when it gave one.
    fn failed(&self, e: ureq::Error) -> String {
        match e {
            ureq::Error::Status(code, reply) => {
                let body = reply.into_string().unwrap_or_default();
                let said = serde_json::from_str::<Value>(&body)
                    .ok()
                    .and_then(|v| {
                        [
                            &v["error"]["message"],
                            &v["detail"]["message"],
                            &v["detail"],
                            &v["err_msg"],
                            &v["message"],
                            &v["error"],
                            &v["failure"],
                        ]
                        .into_iter()
                        .find_map(|m| m.as_str().map(str::to_owned))
                    })
                    .unwrap_or_else(|| body.chars().take(200).collect());
                let hint = if code == 401 || code == 403 { " Check its API key in Settings > Providers." } else { "" };
                format!("{} answered {code}: {}.{hint}", self.name, said.trim().trim_end_matches('.'))
            }
            other => format!("{} couldn't be reached: {other}", self.name),
        }
    }
}

fn json_of(reply: ureq::Response) -> Result<Value, String> {
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut reply.into_reader(), &mut bytes).map_err(|e| e.to_string())?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("the answer isn't JSON: {e}"))
}
