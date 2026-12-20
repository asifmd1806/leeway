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
            Kind::TextToImage | Kind::ImageToImage => &["image", "imagen", "dall-e", "flux"],
            Kind::TextToVideo | Kind::ImageToVideo => &["video", "veo", "sora", "gen4", "kling"],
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

/// A service Leeway knows: how it is called, where, the variable its key is kept under, and the media models it
/// offers for each kind it makes (any other model name can be typed). `id` is its provider's name.
#[derive(Clone, Copy, Debug)]
pub struct Known {
    pub id: &'static str,
    pub name: &'static str,
    pub protocol: Protocol,
    /// Its address, when not its protocol's own.
    pub base: Option<&'static str>,
    pub key_env: &'static str,
    pub models: &'static [(Kind, &'static [&'static str])],
}

impl Known {
    pub fn kinds(&self) -> Vec<Kind> {
        self.models.iter().map(|(k, _)| *k).collect()
    }

    pub fn suggested(&self, kind: Kind) -> &'static [&'static str] {
        self.models.iter().find(|(k, _)| *k == kind).map_or(&[], |(_, m)| *m)
    }
}

/// The services Leeway knows media models of, by their providers' names.
pub const KNOWN: &[Known] = &[
    Known {
        id: "openai-responses",
        name: "OpenAI",
        protocol: Protocol::OpenAi,
        base: None,
        key_env: "OPENAI_API_KEY",
        models: &[
            (Kind::SpeechToText, &["whisper-1", "gpt-4o-transcribe", "gpt-4o-mini-transcribe"]),
            (Kind::TextToSpeech, &["gpt-4o-mini-tts", "tts-1", "tts-1-hd"]),
            (Kind::TextToImage, &["gpt-image-1", "gpt-image-1-mini"]),
            (Kind::ImageToImage, &["gpt-image-1", "gpt-image-1-mini"]),
            (Kind::TextToVideo, &["sora-2", "sora-2-pro"]),
            (Kind::ImageToVideo, &["sora-2", "sora-2-pro"]),
        ],
    },
    Known {
        id: "gemini",
        name: "Google Gemini",
        protocol: Protocol::Gemini,
        base: None,
        key_env: "GEMINI_API_KEY",
        models: &[
            (Kind::TextToImage, &["gemini-2.5-flash-image", "imagen-4.0-generate-001"]),
            (Kind::ImageToImage, &["gemini-2.5-flash-image"]),
            (Kind::TextToVideo, &["veo-3.0-generate-001", "veo-3.0-fast-generate-001"]),
            (Kind::ImageToVideo, &["veo-3.0-generate-001", "veo-3.0-fast-generate-001"]),
            (Kind::VideoToText, &["gemini-2.5-flash", "gemini-2.5-pro"]),
        ],
    },
    Known {
        id: "elevenlabs",
        name: "ElevenLabs",
        protocol: Protocol::ElevenLabs,
        base: None,
        key_env: "ELEVENLABS_API_KEY",
        models: &[
            (Kind::SpeechToText, &["scribe_v2", "scribe_v1"]),
            (Kind::TextToSpeech, &["eleven_multilingual_v2", "eleven_v3", "eleven_flash_v2_5"]),
            (Kind::TextToSound, &["eleven_text_to_sound_v2"]),
        ],
    },
    Known {
        id: "deepgram",
        name: "Deepgram",
        protocol: Protocol::Deepgram,
        base: None,
        key_env: "DEEPGRAM_API_KEY",
        models: &[(Kind::SpeechToText, &["nova-3", "nova-2"])],
    },
    Known {
        id: "cohere",
        name: "Cohere",
        protocol: Protocol::Cohere,
        base: None,
        key_env: "COHERE_API_KEY",
        models: &[(Kind::SpeechToText, &["cohere-transcribe-2.0"])],
    },
    Known {
        id: "groq",
        name: "Groq",
        protocol: Protocol::OpenAi,
        base: Some("https://api.groq.com/openai/v1"),
        key_env: "GROQ_API_KEY",
        models: &[(Kind::SpeechToText, &["whisper-large-v3-turbo", "whisper-large-v3"])],
    },
    Known {
        id: "fal",
        name: "fal",
        protocol: Protocol::Fal,
        base: None,
        key_env: "FAL_KEY",
        models: &[
            (Kind::TextToImage, &["fal-ai/flux/schnell", "fal-ai/flux/dev"]),
            (Kind::ImageToImage, &["fal-ai/flux/dev/image-to-image"]),
            (
                Kind::TextToVideo,
                &["fal-ai/kling-video/v2.5-turbo/pro/text-to-video", "fal-ai/kling-video/v3/standard/text-to-video"],
            ),
            (
                Kind::ImageToVideo,
                &["fal-ai/kling-video/v2.5-turbo/pro/image-to-video", "fal-ai/kling-video/v3/standard/image-to-video"],
            ),
            (Kind::TextToSound, &["fal-ai/stable-audio-25/text-to-audio"]),
        ],
    },
    Known {
        id: "replicate",
        name: "Replicate",
        protocol: Protocol::Replicate,
        base: None,
        key_env: "REPLICATE_API_TOKEN",
        models: &[
            (Kind::TextToImage, &["black-forest-labs/flux-schnell", "black-forest-labs/flux-dev"]),
            (Kind::ImageToImage, &["black-forest-labs/flux-kontext-pro"]),
            (Kind::TextToVideo, &["google/veo-3.1", "kwaivgi/kling-v2.5-turbo-pro"]),
            (Kind::ImageToVideo, &["google/veo-3.1", "kwaivgi/kling-v2.5-turbo-pro"]),
            (Kind::TextToSound, &["stability-ai/stable-audio-2.5"]),
        ],
    },
    Known {
        id: "runway",
        name: "Runway",
        protocol: Protocol::Runway,
        base: None,
        key_env: "RUNWAYML_API_SECRET",
        models: &[
            (Kind::TextToImage, &["gen4_image", "gen4_image_turbo"]),
            (Kind::TextToVideo, &["kling_4", "gemini_omni_flash_1.1"]),
            (Kind::ImageToVideo, &["gen4_turbo", "gen4.5"]),
        ],
    },
];

/// The known service `id`.
pub fn known(id: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|k| k.id == id)
}

/// The services that make media only, which register as providers of their own (see `crate::BuiltinProviders`).
pub fn services() -> impl Iterator<Item = &'static Known> {
    KNOWN.iter().filter(|k| !matches!(k.protocol, Protocol::OpenAi | Protocol::Gemini))
}

/// Leeway's notes on `provider`'s media models: each one with what it takes in and makes. A model that does more
/// than one kind (text to image and image to image) is one model that takes both.
pub fn notes(provider: &str) -> Vec<ModelInfo> {
    let mut out: Vec<ModelInfo> = vec![];
    let Some(k) = known(provider) else { return out };
    for (kind, ids) in k.models {
        for id in *ids {
            add_io(&mut out, id, kind.input(), kind.output(), "built-in");
            if *kind == Kind::VideoToText {
                // Such a model is told what to look for: it is a chat model that watches video too.
                add_io(&mut out, id, "text", kind.output(), "built-in");
            }
        }
    }
    out
}

/// Add `id`, which takes `input` and makes `output`, to `out`: a model already there takes `input` as well.
fn add_io(out: &mut Vec<ModelInfo>, id: &str, input: &str, output: &str, source: &str) {
    match out.iter_mut().find(|m| m.id == id && m.output.as_deref() == Some(output)) {
        Some(m) => {
            let i = m.input.get_or_insert_with(Vec::new);
            if !i.iter().any(|x| x == input) {
                i.push(input.into());
            }
        }
        None => {
            let mut m = ModelInfo::new(id);
            m.input = Some(vec![input.into()]);
            m.output = Some(output.into());
            m.sources.push(source.into());
            out.push(m);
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

// ---- Providers ----

/// How `provider` is reached for media: its protocol, address, key and headers, as its other calls reach it.
pub fn endpoint(config: &Config, provider: &str) -> Result<Endpoint, String> {
    let (_, f) = crate::all(config)
        .into_iter()
        .find(|(n, _)| n == provider)
        .ok_or_else(|| format!("There is no provider {provider:?}."))?;
    let label = if f.meta.label.is_empty() { provider.to_string() } else { f.meta.label.clone() };
    let entry = catalog::provider_entry(config, provider);
    let protocol = Protocol::of(provider, &f.meta.kind, entry.as_ref().and_then(|e| e.media_api.as_deref()))
        .ok_or_else(|| format!("{label} makes no media here."))?;
    let (c, _) = crate::reach(config, provider).ok_or_else(|| format!("There is no provider {provider:?}."))?;
    let mut base = c.api_base.clone().or_else(|| f.meta.api_base.clone()).unwrap_or_else(|| protocol.base().into());
    if protocol == Protocol::Gemini {
        // Google's chat preset is its OpenAI-compatible address; media goes to the API itself.
        base = base.trim_end_matches('/').trim_end_matches("/openai").to_string();
    }
    let key_env = c.api_key_env.clone().or_else(|| f.meta.key_env.clone()).unwrap_or_default();
    let auth = crate::helper::Auth::new(&c, key_env);
    let key = auth.key().map_err(|e| e.to_string())?.unwrap_or_default();
    if key.trim().is_empty() && f.meta.auth != "optional-key" {
        return Err(format!("There's no {label} API key yet. Add one in Settings > Providers."));
    }
    let extra = auth.headers().map_err(|e| e.to_string())?;
    Ok(Endpoint { protocol, name: label, base: base.trim_end_matches('/').to_string(), key, extra })
}

/// The providers that can make media, by name and label, in the order they are registered: those Leeway knows media
/// models of, and any whose config.json entry lists one or names its media API.
pub fn providers(config: &Config) -> Vec<(String, String)> {
    let entries = catalog::provider_entries(config);
    crate::all(config)
        .into_iter()
        .filter(|(name, f)| {
            let entry = entries.iter().find(|e| &e.name == name);
            let api = entry.and_then(|e| e.media_api.as_deref());
            Protocol::of(name, &f.meta.kind, api).is_some()
                && (known(name).is_some()
                    || api.is_some()
                    || entry.is_some_and(|e| e.models.iter().any(|m| !m.is_chat())))
        })
        .map(|(name, f)| {
            let label = if f.meta.label.is_empty() { name.clone() } else { f.meta.label.clone() };
            (name, label)
        })
        .collect()
}

/// `provider`'s media models, from the same list as its chat models (see [`catalog::models`]): what its API lists
/// (with `ask`, when the cached list is more than a day old), Leeway's notes, models.dev, then its config.json
/// entry, which wins. A chat model that also watches video is one of them.
pub fn models(config: &Config, provider: &str, ask: bool) -> Vec<ModelInfo> {
    let Some((_, f)) = crate::all(config).into_iter().find(|(n, _)| n == provider) else { return vec![] };
    let fetch = if ask { catalog::Fetch::IfStale } else { catalog::Fetch::Never };
    catalog::models_of(&f, config, provider, fetch)
        .models
        .into_iter()
        .filter(|m| {
            Kind::ALL.iter().any(|k| k.fits(m.input.as_deref().unwrap_or(&[]), m.output.as_deref().unwrap_or("")))
        })
        .collect()
}

/// The names of `provider`'s media models that do `kind`.
pub fn models_for(config: &Config, provider: &str, kind: Kind, ask: bool) -> Vec<String> {
    models(config, provider, ask)
        .into_iter()
        .filter(|m| kind.fits(m.input.as_deref().unwrap_or(&[]), m.output.as_deref().unwrap_or("")))
        .map(|m| m.id)
        .collect()
}

/// The kinds `provider` makes, from its media models.
pub fn kinds_of(config: &Config, provider: &str) -> Vec<Kind> {
    let models = models(config, provider, false);
    Kind::ALL
        .into_iter()
        .filter(|k| models.iter().any(|m| k.fits(m.input.as_deref().unwrap_or(&[]), m.output.as_deref().unwrap_or(""))))
        .collect()
}

// ---- Model lists ----

/// What a model named `id` on a `protocol` service does, going by its name (OpenAI's and Gemini's lists say
/// nothing else): None for a name that says no kind of media.
pub fn tag(protocol: Protocol, id: &str) -> Option<ModelInfo> {
    let name = id.to_ascii_lowercase();
    let mut out = vec![];
    for kind in protocol.kinds() {
        if kind.hints().iter().any(|h| name.contains(h)) {
            add_io(&mut out, id, kind.input(), kind.output(), "api");
        }
    }
    out.into_iter().next()
}

/// The models a media service lists, each with what it takes in and makes and, where the list says, its price:
/// the list for the provider `config.provider` names. Used as that provider's list of models.
pub fn list(config: &Config) -> Result<Vec<ModelInfo>, String> {
    list_models(&endpoint(config, &config.provider)?)
}

/// fal's and Replicate's groups of models, and the kind of each.
const FAL_GROUPS: &[(&str, Kind)] = &[
    ("text-to-image", Kind::TextToImage),
    ("image-to-image", Kind::ImageToImage),
    ("text-to-video", Kind::TextToVideo),
    ("image-to-video", Kind::ImageToVideo),
    ("text-to-audio", Kind::TextToSound),
];
const REPLICATE_GROUPS: &[(&str, Kind)] = &[
    ("text-to-image", Kind::TextToImage),
    ("image-editing", Kind::ImageToImage),
    ("text-to-video", Kind::TextToVideo),
    ("image-to-video", Kind::ImageToVideo),
    ("ai-music-generation", Kind::TextToSound),
];

/// The models `e` lists, with what each does:
///
/// * OpenAI (`GET /models`) and Gemini (`GET /models`) give names only, so the kind is read from the name.
/// * ElevenLabs (`GET /v1/models`) lists its speech models.
/// * Deepgram (`GET /v1/models`) lists its speech to text models apart.
/// * Cohere (`GET /v1/models`) lists every model; its Transcribe models turn speech into text.
/// * fal (`GET /v1/models?category=..` on its platform API) lists models by kind, and `GET /v1/models/pricing`
///   gives their prices.
/// * Replicate (`GET /collections/SLUG`) groups models by kind.
/// * Runway has no list: `GET /organization` names the models the account may use, and Leeway's notes say what
///   each does.
pub fn list_models(e: &Endpoint) -> Result<Vec<ModelInfo>, String> {
    fn add(out: &mut Vec<ModelInfo>, id: &str, kind: Kind, name: Option<&str>) {
        add_io(out, id, kind.input(), kind.output(), "api");
        if let Some(m) = out.iter_mut().find(|m| m.id == id && m.output.as_deref() == Some(kind.output())) {
            if m.name.is_none() {
                m.name = name.map(str::trim).filter(|n| !n.is_empty() && *n != id).map(str::to_string);
            }
        }
    }
    let mut out: Vec<ModelInfo> = vec![];
    match e.protocol {
        Protocol::OpenAi | Protocol::Gemini => {
            let v = e.get(&e.url(if e.protocol == Protocol::Gemini { "/models?pageSize=1000" } else { "/models" }))?;
            let ids = v["data"].as_array().or(v["models"].as_array()).cloned().unwrap_or_default();
            for m in ids {
                let id =
                    m["id"].as_str().or(m["name"].as_str()).unwrap_or("").trim_start_matches("models/").to_string();
                let long = m["supportedGenerationMethods"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|x| x == "predictLongRunning"));
                if long {
                    add(&mut out, &id, Kind::TextToVideo, m["displayName"].as_str());
                    add(&mut out, &id, Kind::ImageToVideo, None);
                } else if let Some(t) = tag(e.protocol, &id) {
                    out.push(t);
                }
            }
        }
        Protocol::ElevenLabs => {
            for m in e.get(&e.url("/v1/models"))?.as_array().cloned().unwrap_or_default() {
                if m["can_do_text_to_speech"].as_bool() == Some(true) {
                    if let Some(id) = m["model_id"].as_str() {
                        add(&mut out, id, Kind::TextToSpeech, m["name"].as_str());
                    }
                }
            }
        }
        Protocol::Deepgram => {
            for m in e.get(&e.url("/v1/models"))?["stt"].as_array().cloned().unwrap_or_default() {
                if let Some(id) = m["canonical_name"].as_str().or(m["name"].as_str()) {
                    add(&mut out, id, Kind::SpeechToText, None);
                }
            }
        }
        Protocol::Cohere => {
            for m in e.get(&e.url("/v1/models?page_size=1000"))?["models"].as_array().cloned().unwrap_or_default() {
                if let Some(id) = m["name"].as_str().filter(|n| n.contains("transcribe")) {
                    add(&mut out, id, Kind::SpeechToText, None);
                }
            }
        }
        Protocol::Fal => {
            // The models are listed on fal's platform API, not at the address that runs them.
            let base =
                if e.base == Protocol::Fal.base() { "https://api.fal.ai/v1".to_string() } else { e.base.clone() };
            for (group, kind) in FAL_GROUPS {
                let mut cursor = String::new();
                for _ in 0..10 {
                    let mut url = format!("{base}/models?category={group}&status=active&limit=100");
                    if !cursor.is_empty() {
                        url.push_str(&format!("&cursor={cursor}"));
                    }
                    let v = e.get(&url)?;
                    for m in v["models"].as_array().into_iter().flatten() {
                        if let Some(id) = m["endpoint_id"].as_str() {
                            add(&mut out, id, *kind, m["metadata"]["display_name"].as_str());
                        }
                    }
                    match v["next_cursor"].as_str() {
                        Some(c) if v["has_more"].as_bool() != Some(false) && !c.is_empty() => cursor = c.to_string(),
                        _ => break,
                    }
                }
            }
            // Prices, fifty models at a time; a list without them is still a list.
            let ids: Vec<String> = out.iter().map(|m| m.id.clone()).collect();
            for chunk in ids.chunks(50) {
                let query: Vec<String> = chunk.iter().map(|id| format!("endpoint_id={id}")).collect();
                let Ok(v) = e.get(&format!("{base}/models/pricing?{}", query.join("&"))) else { break };
                for p in v["prices"].as_array().into_iter().flatten() {
                    let (Some(id), Some(usd)) = (p["endpoint_id"].as_str(), p["unit_price"].as_f64()) else { continue };
                    if p["currency"].as_str().is_some_and(|c| !c.eq_ignore_ascii_case("usd")) {
                        continue;
                    }
                    if let Some(m) = out.iter_mut().find(|m| m.id == id) {
                        m.price =
                            Some(catalog::UnitPrice { usd, per: p["unit"].as_str().unwrap_or("run").to_string() });
                    }
                }
            }
        }
        Protocol::Replicate => {
            for (group, kind) in REPLICATE_GROUPS {
                let v = e.get(&e.url(&format!("/collections/{group}")))?;
                for m in v["models"].as_array().into_iter().flatten() {
                    if let (Some(owner), Some(name)) = (m["owner"].as_str(), m["name"].as_str()) {
                        add(&mut out, &format!("{owner}/{name}"), *kind, None);
                    }
                }
            }
        }
        Protocol::Runway => {
            let v = e.get(&e.url("/organization"))?;
            let notes = notes("runway");
            for id in v["tier"]["models"].as_object().into_iter().flatten().map(|(k, _)| k) {
                match notes.iter().find(|n| &n.id == id) {
                    Some(n) => out.push(ModelInfo { sources: vec!["api".into()], ..n.clone() }),
                    None => {
                        if let Some(t) = tag(Protocol::Runway, id) {
                            out.push(t);
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

/// OpenAI's voices.
pub const OPENAI_VOICES: [&str; 13] =
    ["alloy", "ash", "ballad", "cedar", "coral", "echo", "fable", "marin", "nova", "onyx", "sage", "shimmer", "verse"];

/// The voices `endpoint` speaks in: id and name. OpenAI's are a fixed list, ElevenLabs' are read from it, and the
/// others answer none.
pub fn voices(endpoint: &Endpoint) -> Result<Vec<(String, String)>, String> {
    match endpoint.protocol {
        Protocol::OpenAi => Ok(OPENAI_VOICES.iter().map(|v| (v.to_string(), capitalised(v))).collect()),
        Protocol::ElevenLabs => {
            let answer = endpoint.get(&endpoint.url("/v2/voices?page_size=100"))?;
            Ok(answer["voices"]
                .as_array()
                .map(|all| {
                    all.iter()
                        .filter_map(|v| {
                            Some((v["voice_id"].as_str()?.to_owned(), v["name"].as_str().unwrap_or("").to_owned()))
                        })
                        .collect()
                })
                .unwrap_or_default())
        }
        _ => Ok(Vec::new()),
    }
}

fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn cant(u: &Use, kind: Kind) -> String {
    format!("{} ({}) doesn't do {} here", u.endpoint.name, u.endpoint.protocol.label(), kind.label().to_lowercase())
}

// ---- Speech to text ----

/// The words in `samples` (mono, at [`HEARING_RATE`]), which start at `from_us` on the timeline, in `language` (a
/// code such as `fr`) or the language the service tells. A service that answers no word times gives the whole text as
/// one line over the stretch.
pub fn transcribe(u: &Use, samples: &[f32], from_us: i64, language: Option<&str>) -> Result<Vec<Word>, String> {
    if samples.is_empty() {
        return Ok(Vec::new());
    }
    match u.endpoint.protocol {
        Protocol::OpenAi => transcribe_openai(u, samples, from_us, language),
        Protocol::Deepgram => transcribe_deepgram(u, samples, from_us, language),
        Protocol::ElevenLabs => transcribe_elevenlabs(u, samples, from_us, language),
        Protocol::Cohere => transcribe_cohere(u, samples, from_us, language),
        _ => Err(cant(u, Kind::SpeechToText)),
    }
}

fn model_or<'a>(u: &'a Use, default: &'a str) -> &'a str {
    if u.model.trim().is_empty() {
        default
    } else {
        u.model.trim()
    }
}

/// The length of `samples` at [`HEARING_RATE`], in microseconds.
fn span_us(samples: &[f32]) -> i64 {
    samples.len() as i64 * 1_000_000 / i64::from(HEARING_RATE)
}

/// `text` as one line from `at` for `length` microseconds; nothing when it is empty.
fn one_line(text: &str, at: i64, length: i64) -> Vec<Word> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        vec![]
    } else {
        vec![Word { start_us: at, end_us: at + length, text }]
    }
}

/// The most OpenAI hears in one request: ten minutes, under its 25 MB limit as 16 kHz WAV.
const OPENAI_PIECE: usize = HEARING_RATE as usize * 600;

fn transcribe_openai(u: &Use, samples: &[f32], from_us: i64, language: Option<&str>) -> Result<Vec<Word>, String> {
    let model = model_or(u, "whisper-1");
    // Only Whisper answers each word's time; the newer models answer the text.
    let timed = model.contains("whisper");
    let mut words = Vec::new();
    for (i, piece) in samples.chunks(OPENAI_PIECE).enumerate() {
        let at = from_us + span_us(&samples[..i * OPENAI_PIECE]);
        let mut form = Form::new();
        form.file("file", "sound.wav", "audio/wav", &wav(piece, HEARING_RATE));
        form.text("model", model);
        if timed {
            form.text("response_format", "verbose_json");
            form.text("timestamp_granularities[]", "word");
        } else {
            form.text("response_format", "json");
        }
        if let Some(l) = language {
            form.text("language", l);
        }
        let answer = u.endpoint.post_form("/audio/transcriptions", form)?;
        if answer["words"].as_array().is_some_and(|w| !w.is_empty()) {
            words.extend(seconds_words(&answer["words"], at, "word"));
        } else {
            words.extend(one_line(answer["text"].as_str().unwrap_or(""), at, span_us(piece)));
        }
    }
    Ok(words)
}

fn transcribe_deepgram(u: &Use, samples: &[f32], from_us: i64, language: Option<&str>) -> Result<Vec<Word>, String> {
    let lang = match language {
        Some(l) => format!("&language={l}"),
        None => "&detect_language=true".into(),
    };
    let url = u.endpoint.url(&format!("/v1/listen?model={}&smart_format=true{lang}", model_or(u, "nova-3")));
    let answer = json_of(
        u.endpoint
            .request("POST", &url, 1800)
            .set("Content-Type", "audio/wav")
            .send_bytes(&wav(samples, HEARING_RATE))
            .map_err(|e| u.endpoint.failed(e))?,
    )?;
    let words = &answer["results"]["channels"][0]["alternatives"][0]["words"];
    Ok(words
        .as_array()
        .map(|all| {
            all.iter()
                .filter_map(|w| {
                    let text = w["punctuated_word"].as_str().or_else(|| w["word"].as_str())?.trim().to_owned();
                    (!text.is_empty()).then(|| Word {
                        start_us: from_us + us(&w["start"]),
                        end_us: from_us + us(&w["end"]),
                        text,
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

fn transcribe_elevenlabs(u: &Use, samples: &[f32], from_us: i64, language: Option<&str>) -> Result<Vec<Word>, String> {
    let mut form = Form::new();
    form.file("file", "sound.wav", "audio/wav", &wav(samples, HEARING_RATE));
    form.text("model_id", model_or(u, "scribe_v2"));
    form.text("timestamps_granularity", "word");
    form.text("tag_audio_events", "false");
    if let Some(l) = language {
        form.text("language_code", l);
    }
    let answer = u.endpoint.post_form("/v1/speech-to-text", form)?;
    let words: Vec<Value> = answer["words"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|w| w["type"].as_str().is_none_or(|t| t == "word"))
        .collect();
    Ok(seconds_words(&Value::Array(words), from_us, "text"))
}

fn transcribe_cohere(u: &Use, samples: &[f32], from_us: i64, language: Option<&str>) -> Result<Vec<Word>, String> {
    let mut form = Form::new();
    form.file("file", "sound.wav", "audio/wav", &wav(samples, HEARING_RATE));
    form.text("model", model_or(u, "cohere-transcribe-2.0"));
    // Cohere needs the language; English when it isn't given.
    form.text("language", language.unwrap_or("en"));
    let answer = u.endpoint.post_form("/v2/audio/transcriptions", form)?;
    Ok(one_line(answer["text"].as_str().unwrap_or(""), from_us, span_us(samples)))
}

/// Seconds as microseconds.
fn us(v: &Value) -> i64 {
    (v.as_f64().unwrap_or(0.0) * 1e6).round() as i64
}

/// Words given as `{<field>, start, end}` in seconds, moved to start at `at`.
fn seconds_words(words: &Value, at: i64, field: &str) -> Vec<Word> {
    words
        .as_array()
        .map(|all| {
            all.iter()
                .filter_map(|w| {
                    let text = w[field].as_str()?.trim().to_owned();
                    (!text.is_empty()).then(|| Word {
                        start_us: at + us(&w["start"]),
                        end_us: at + us(&w["end"]),
                        text,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

// ---- Text to speech ----

/// The rate of the sound the APIs speak in: mono 16-bit PCM at 24 kHz.
pub const VOICE_RATE: u32 = 24_000;

/// The most text one request says (OpenAI takes 4096 characters).
const SAY_PIECE: usize = 4000;

/// `text` said at `speed` (1 the voice's own): mono samples at [`VOICE_RATE`].
pub fn speak(u: &Use, text: &str, speed: f32) -> Result<Vec<f32>, String> {
    let mut samples = Vec::new();
    for piece in pieces(text, SAY_PIECE) {
        let (path, body) = match u.endpoint.protocol {
            Protocol::OpenAi => (
                "/audio/speech".to_owned(),
                json!({"model": model_or(u, "gpt-4o-mini-tts"), "voice": if u.voice.is_empty() { "alloy" } else { &u.voice }, "input": piece, "response_format": "pcm", "speed": speed.clamp(0.25, 4.0)}),
            ),
            Protocol::ElevenLabs => {
                if u.voice.is_empty() {
                    return Err("pick an ElevenLabs voice in Settings > Studio".into());
                }
                (
                    format!("/v1/text-to-speech/{}?output_format=pcm_24000", u.voice),
                    json!({"text": piece, "model_id": model_or(u, "eleven_multilingual_v2"), "voice_settings": {"speed": speed.clamp(0.7, 1.2)}}),
                )
            }
            _ => return Err(cant(u, Kind::TextToSpeech)),
        };
        let reply = u
            .endpoint
            .request("POST", &u.endpoint.url(&path), 600)
            .send_json(body)
            .map_err(|e| u.endpoint.failed(e))?;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut reply.into_reader(), &mut bytes).map_err(|e| e.to_string())?;
        samples.extend(bytes.chunks_exact(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0));
    }
    Ok(samples)
}

/// `text` in pieces of at most `most` bytes, split after a sentence where it can, else after a word.
pub(crate) fn pieces(text: &str, most: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text.trim();
    while rest.len() > most {
        let mut cut = most;
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        let head = &rest[..cut];
        let at = head
            .rfind(['.', '!', '?', '\n'])
            .map(|i| i + 1)
            .filter(|&i| i > most / 4)
            .or_else(|| head.rfind(' ').filter(|&i| i > 0))
            .unwrap_or(cut);
        out.push(rest[..at].trim().to_owned());
        rest = rest[at..].trim_start();
    }
    if !rest.is_empty() {
        out.push(rest.to_owned());
    }
    out
}

// ---- Video to text ----

/// The largest video sent inside the request; a larger one is uploaded first (Gemini takes 20 MB a request).
#[cfg(not(test))]
const INLINE_VIDEO: u64 = 18 * 1024 * 1024;
#[cfg(test)]
const INLINE_VIDEO: u64 = 64;

/// What is asked when the call asks nothing in particular.
const DESCRIBE: &str = "Describe what happens in this video, in order. Give the time (m:ss) where each scene or shot starts, what it shows, \
                        any text on screen, and what is said.";

/// What `video` shows and says, as `prompt` asks (a description, shot by shot, when it is empty). The model watches
/// it: a short video goes in the request, a longer one is uploaded to the provider first and waited on until it can
/// be read. `cancel` stops the wait.
pub fn describe(u: &Use, video: &Path, prompt: &str, cancel: &AtomicBool) -> Result<String, String> {
    let e = &u.endpoint;
    if e.protocol != Protocol::Gemini {
        return Err(cant(u, Kind::VideoToText));
    }
    let model = u.model.trim().trim_start_matches("models/");
    if model.is_empty() {
        return Err(format!("no model is set for video to text with {}; pick one in Settings > Studio", e.name));
    }
    let mime = video_type(video)?;
    let size = std::fs::metadata(video).map_err(|err| format!("reading {}: {err}", video.display()))?.len();
    let part = if size <= INLINE_VIDEO {
        let bytes = std::fs::read(video).map_err(|err| format!("reading {}: {err}", video.display()))?;
        json!({"inline_data": {"mime_type": mime, "data": b64(&bytes)}})
    } else {
        let uri = gemini_upload(e, video, mime, cancel)?;
        json!({"file_data": {"mime_type": mime, "file_uri": uri}})
    };
    let ask = if prompt.trim().is_empty() { DESCRIBE } else { prompt.trim() };
    let answer = e.post_json(
        &format!("/models/{model}:generateContent"),
        &json!({"contents": [{"parts": [part, {"text": ask}]}]}),
        1800,
    )?;
    let text: Vec<&str> = answer["candidates"][0]["content"]["parts"]
        .as_array()
        .map(|p| p.iter().filter_map(|x| x["text"].as_str()).collect())
        .unwrap_or_default();
    let text = text.join("").trim().to_string();
    if text.is_empty() {
        let why = answer["promptFeedback"]["blockReason"]
            .as_str()
            .or(answer["candidates"][0]["finishReason"].as_str())
            .unwrap_or("it answered nothing");
        return Err(format!("{} said nothing about the video: {why}", e.name));
    }
    Ok(text)
}

/// The type of the video at `path`, as the API takes it.
fn video_type(path: &Path) -> Result<&'static str, String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    Ok(match ext.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mpeg" | "mpg" => "video/mpeg",
        "avi" => "video/x-msvideo",
        "wmv" => "video/x-ms-wmv",
        "flv" => "video/x-flv",
        "3gp" => "video/3gpp",
        other => {
            return Err(format!("{} isn't a video the model takes (.{other}); use an MP4, MOV or WebM", path.display()))
        }
    })
}

/// Where Gemini's Files API takes uploads, for its API at `base`.
fn gemini_upload_url(base: &str) -> String {
    let base = base.trim_end_matches('/');
    match base.rfind("/v1") {
        Some(at) => format!("{}/upload{}/files", &base[..at], &base[at..]),
        None => format!("{base}/upload/files"),
    }
}

/// Upload `path` to Gemini's Files API and wait until it can be read; answers its address.
fn gemini_upload(e: &Endpoint, path: &Path, mime: &str, cancel: &AtomicBool) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|err| format!("reading {}: {err}", path.display()))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "video".into());
    let start = e
        .request("POST", &gemini_upload_url(&e.base), 300)
        .set("X-Goog-Upload-Protocol", "resumable")
        .set("X-Goog-Upload-Command", "start")
        .set("X-Goog-Upload-Header-Content-Length", &bytes.len().to_string())
        .set("X-Goog-Upload-Header-Content-Type", mime)
        .send_json(json!({"file": {"display_name": name}}))
        .map_err(|err| e.failed(err))?;
    let to = start
        .header("x-goog-upload-url")
        .map(str::to_owned)
        .ok_or_else(|| format!("{} gave no address to upload the video to", e.name))?;
    let sent = e
        .request("POST", &to, 3600)
        .set("X-Goog-Upload-Offset", "0")
        .set("X-Goog-Upload-Command", "upload, finalize")
        .send_bytes(&bytes)
        .map_err(|err| e.failed(err))?;
    let file = json_of(sent)?["file"].clone();
    let (id, uri) = (file["name"].as_str().unwrap_or("").to_owned(), file["uri"].as_str().unwrap_or("").to_owned());
    if id.is_empty() || uri.is_empty() {
        return Err(format!("{} didn't say where the uploaded video is", e.name));
    }
    wait(&e.name, cancel, || {
        let now = e.get(&e.url(&format!("/{id}")))?;
        match now["state"].as_str().unwrap_or("ACTIVE") {
            "ACTIVE" => Ok(Some(())),
            "FAILED" => Err(format!(
                "{} couldn't read the video: {}",
                e.name,
                now["error"]["message"].as_str().unwrap_or("no reason given")
            )),
            _ => Ok(None),
        }
    })?;
    Ok(uri)
}

// ---- Pictures, video and sound ----

/// What to make.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    pub prompt: String,
    /// The picture it starts from (image to image, image to video).
    pub image: Option<std::path::PathBuf>,
    /// How long, for video and sound.
    pub seconds: Option<f64>,
    /// Its shape: `16:9`, `9:16`, `1:1` or the service's own size such as `1024x1536`.
    pub aspect: Option<String>,
    /// The field the picture goes in, for fal and Replicate, whose models name it differently.
    pub image_field: Option<String>,
    /// More of the model's own inputs, sent as they are and over the ones above.
    pub options: Map<String, Value>,
}

/// One file made: its bytes and extension.
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub bytes: Vec<u8>,
    pub ext: String,
}

/// A job a service is still making, as the service answered it: its id, where to ask how it is going, where its
/// result is once done (when that isn't the answer to `look`) and where to stop it (when the service can). Kept
/// with a session's media jobs, so a job is followed again after a restart.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Handle {
    pub id: String,
    pub look: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub result: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stop: String,
}

/// What a service answered when asked to make something: the files, or a job to follow.
#[derive(Clone, Debug, PartialEq)]
pub enum Started {
    Done(Vec<Made>),
    Job(Handle),
}

/// Ask for `kind` as `ask` says. Pictures, speech and sound mostly come back at once; video comes back as a job to
/// follow with [`check`].
pub fn start(u: &Use, kind: Kind, ask: &Ask) -> Result<Started, String> {
    if matches!(kind, Kind::SpeechToText | Kind::TextToSpeech | Kind::VideoToText) {
        return Err(format!("{} isn't made here", kind.label().to_lowercase()));
    }
    if kind.takes_image() && ask.image.is_none() {
        return Err(format!("{} needs a picture to start from", kind.label().to_lowercase()));
    }
    if ask.prompt.trim().is_empty() && !kind.takes_image() {
        return Err("give a prompt".into());
    }
    if !u.endpoint.protocol.kinds().contains(&kind) {
        return Err(cant(u, kind));
    }
    if u.model.trim().is_empty() {
        return Err(format!(
            "no model is set for {} with {}; pick one in Settings > Studio",
            kind.label().to_lowercase(),
            u.endpoint.name
        ));
    }
    let started = match u.endpoint.protocol {
        Protocol::OpenAi => openai_make(u, kind, ask)?,
        Protocol::ElevenLabs => Started::Done(elevenlabs_sound(u, ask)?),
        Protocol::Gemini => gemini_make(u, kind, ask)?,
        Protocol::Fal => fal_make(u, ask, kind)?,
        Protocol::Replicate => replicate_make(u, kind, ask)?,
        Protocol::Runway => runway_make(u, kind, ask)?,
        Protocol::Deepgram | Protocol::Cohere => return Err(cant(u, kind)),
    };
    match started {
        Started::Done(made) => Ok(Started::Done(saved(u, made)?)),
        job => Ok(job),
    }
}

/// How the job `h` is going: its files once it is done, None while it is still being made.
pub fn check(u: &Use, kind: Kind, h: &Handle) -> Result<Option<Vec<Made>>, String> {
    let e = &u.endpoint;
    let made = match e.protocol {
        Protocol::OpenAi => {
            let now = e.get(&h.look)?;
            match now["status"].as_str().unwrap_or("") {
                "completed" => vec![fetch(u, kind, &e.url(&format!("/videos/{}/content", h.id)), true)?],
                "failed" | "cancelled" => {
                    return Err(format!(
                        "{} couldn't make it: {}",
                        e.name,
                        now["error"]["message"].as_str().unwrap_or("no reason given")
                    ))
                }
                _ => return Ok(None),
            }
        }
        Protocol::Gemini => {
            let now = e.get(&h.look)?;
            if !now["done"].as_bool().unwrap_or(false) {
                return Ok(None);
            }
            if let Some(m) = now["error"]["message"].as_str() {
                return Err(format!("{} couldn't make it: {m}", e.name));
            }
            let mut urls = Vec::new();
            urls_in(&now["response"]["generateVideoResponse"]["generatedSamples"], &mut urls);
            if urls.is_empty() {
                let why = now["response"]["generateVideoResponse"]["raiFilteredReasons"][0]
                    .as_str()
                    .unwrap_or("it answered no video");
                return Err(format!("{} made no video: {why}", e.name));
            }
            urls.iter().map(|url| fetch(u, kind, url, true)).collect::<Result<_, _>>()?
        }
        Protocol::Fal => {
            let now = e.get(&h.look)?;
            if now["status"].as_str() != Some("COMPLETED") {
                return Ok(None);
            }
            if let Some(m) = now["error"].as_str() {
                return Err(format!("{} couldn't make it: {m}", e.name));
            }
            let mut urls = Vec::new();
            urls_in(&e.get(&h.result)?, &mut urls);
            urls.iter().map(|url| fetch(u, kind, url, false)).collect::<Result<_, _>>()?
        }
        Protocol::Replicate => match replicate_outcome(u, kind, &e.get(&h.look)?)? {
            Some(made) => made,
            None => return Ok(None),
        },
        Protocol::Runway => {
            let now = e.get(&h.look)?;
            match now["status"].as_str().unwrap_or("") {
                "SUCCEEDED" => {
                    let mut urls = Vec::new();
                    urls_in(&now["output"], &mut urls);
                    urls.iter().map(|url| fetch(u, kind, url, false)).collect::<Result<_, _>>()?
                }
                "FAILED" | "CANCELLED" => {
                    return Err(format!(
                        "{} couldn't make it: {}",
                        e.name,
                        now["failure"].as_str().unwrap_or("no reason given")
                    ))
                }
                _ => return Ok(None),
            }
        }
        _ => return Err(format!("{} has no jobs to follow", e.name)),
    };
    saved(u, made).map(Some)
}

/// Stop the job `h`, where the service can. Err says why it can't.
pub fn stop(u: &Use, h: &Handle) -> Result<(), String> {
    let e = &u.endpoint;
    if h.stop.is_empty() {
        return Err(format!("{} can't stop a job once it has started; it will finish and be charged", e.name));
    }
    let method = match e.protocol {
        Protocol::Fal => "PUT",
        Protocol::Runway => "DELETE",
        _ => "POST",
    };
    e.request(method, &h.stop, 60).call().map(|_| ()).map_err(|x| e.failed(x))
}

/// Make `kind` as `ask` says, waiting for a job to finish. Video can take minutes; `cancel` stops the wait.
pub fn generate(u: &Use, kind: Kind, ask: &Ask, cancel: &AtomicBool) -> Result<Vec<Made>, String> {
    match start(u, kind, ask)? {
        Started::Done(made) => Ok(made),
        Started::Job(h) => wait(&u.endpoint.name, cancel, || check(u, kind, &h)),
    }
}

/// `made`, unless the service answered nothing to save.
fn saved(u: &Use, made: Vec<Made>) -> Result<Vec<Made>, String> {
    if made.is_empty() {
        return Err(format!("{} answered nothing to save", u.endpoint.name));
    }
    Ok(made)
}

/// The picture at `path`: its bytes and kind.
fn picture(path: &Path) -> Result<(Vec<u8>, &'static str), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "png" => "image/png",
        other => {
            return Err(format!(
                "{} isn't a picture a service takes (.{other}); use a PNG, JPEG or WebP",
                path.display()
            ))
        }
    };
    Ok((bytes, mime))
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn data_uri(path: &Path) -> Result<String, String> {
    let (bytes, mime) = picture(path)?;
    Ok(format!("data:{mime};base64,{}", b64(&bytes)))
}

/// The extension for a content type.
fn ext_of(content_type: &str) -> Option<&'static str> {
    let t = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    Some(match t.as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/quicktime" => "mov",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/ogg" => "ogg",
        "audio/flac" => "flac",
        "audio/mp4" | "audio/aac" => "m4a",
        _ => return None,
    })
}

/// The extension an address ends in, when it is one Studio reads.
fn ext_in_url(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next()?;
    let ext = path.rsplit('/').next()?.rsplit_once('.')?.1.to_ascii_lowercase();
    ["png", "jpg", "jpeg", "webp", "gif", "mp4", "webm", "mov", "mp3", "wav", "ogg", "flac", "m4a"]
        .contains(&ext.as_str())
        .then_some(ext)
}

fn decoded(kind: Kind, b64data: &str, mime: Option<&str>) -> Result<Made, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64data.trim())
        .map_err(|e| format!("the answer's file didn't decode: {e}"))?;
    Ok(Made { bytes, ext: mime.and_then(ext_of).unwrap_or(kind.ext()).to_owned() })
}

/// The file at `url`: a `data:` address, or a download (with the key when `keyed`).
fn fetch(u: &Use, kind: Kind, url: &str, keyed: bool) -> Result<Made, String> {
    if let Some(rest) = url.strip_prefix("data:") {
        let (head, data) = rest.split_once(',').ok_or("a data address without data")?;
        return decoded(kind, data, Some(head.trim_end_matches(";base64")));
    }
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(format!("{} answered an address Studio can't fetch", u.endpoint.name));
    }
    let request = if keyed {
        u.endpoint.request("GET", url, 1800)
    } else {
        crate::http::agent_for(url, Some(1800), None).get(url)
    };
    let reply = request.call().map_err(|e| u.endpoint.failed(e))?;
    let ext = ext_of(reply.content_type())
        .map(str::to_owned)
        .or_else(|| ext_in_url(url))
        .unwrap_or_else(|| kind.ext().to_owned());
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut reply.into_reader(), &mut bytes)
        .map_err(|e| format!("downloading from {}: {e}", u.endpoint.name))?;
    Ok(Made { bytes, ext })
}

/// Every address in `v` that is a file: strings that start `http` or `data:`, in fields named like `url`, or the
/// strings of a list.
fn urls_in(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) if s.starts_with("http") || s.starts_with("data:") => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| urls_in(x, out)),
        Value::Object(o) => {
            for (k, x) in o {
                match x {
                    Value::String(s)
                        if (k == "url" || k == "uri") && (s.starts_with("http") || s.starts_with("data:")) =>
                    {
                        out.push(s.clone())
                    }
                    Value::Object(_) | Value::Array(_) => urls_in(x, out),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// `ask`'s options over `base`.
fn with_options(mut base: Map<String, Value>, ask: &Ask) -> Value {
    for (k, v) in &ask.options {
        base.insert(k.clone(), v.clone());
    }
    Value::Object(base)
}

/// How long to wait between looks at a job, and the longest to wait for one.
#[cfg(not(test))]
const PAUSES: (u64, u64, u64) = (2_000, 8_000, 30 * 60_000);
#[cfg(test)]
const PAUSES: (u64, u64, u64) = (5, 20, 5_000);

/// Look with `check` until it answers something, the person stops it, or half an hour passes.
fn wait<T>(name: &str, cancel: &AtomicBool, mut check: impl FnMut() -> Result<Option<T>, String>) -> Result<T, String> {
    let (first, most, longest) = PAUSES;
    let start = Instant::now();
    let mut pause = first;
    loop {
        if let Some(done) = check()? {
            return Ok(done);
        }
        if start.elapsed() > Duration::from_millis(longest) {
            return Err(format!(
                "{name} hadn't finished after {} minutes; it may still finish on the service's site",
                longest / 60_000
            ));
        }
        let until = Instant::now() + Duration::from_millis(pause);
        while Instant::now() < until {
            if cancel.load(Ordering::SeqCst) {
                return Err("stopped".into());
            }
            std::thread::sleep(Duration::from_millis(pause.min(100)));
        }
        pause = (pause * 3 / 2).min(most);
    }
}

/// `aspect` as a size OpenAI's pictures take.
fn openai_image_size(aspect: &str) -> String {
    match aspect {
        "16:9" | "3:2" | "4:3" | "landscape" => "1536x1024".into(),
        "9:16" | "2:3" | "3:4" | "portrait" => "1024x1536".into(),
        "1:1" | "square" => "1024x1024".into(),
        other => other.into(),
    }
}

/// `aspect` as a size OpenAI's video takes.
fn openai_video_size(aspect: &str) -> String {
    match aspect {
        "16:9" | "landscape" => "1280x720".into(),
        "9:16" | "portrait" => "720x1280".into(),
        other => other.into(),
    }
}

fn openai_make(u: &Use, kind: Kind, ask: &Ask) -> Result<Started, String> {
    let e = &u.endpoint;
    let answer = match kind {
        Kind::TextToImage => {
            let mut body = Map::new();
            body.insert("model".into(), json!(u.model));
            body.insert("prompt".into(), json!(ask.prompt));
            body.insert("n".into(), json!(1));
            if let Some(a) = &ask.aspect {
                body.insert("size".into(), json!(openai_image_size(a)));
            }
            e.post_json("/images/generations", &with_options(body, ask), 600)?
        }
        Kind::ImageToImage => {
            let path = ask.image.as_deref().ok_or("no picture")?;
            let (bytes, mime) = picture(path)?;
            let mut form = Form::new();
            form.text("model", &u.model);
            form.text("prompt", &ask.prompt);
            form.file(
                "image",
                &path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "image.png".into()),
                mime,
                &bytes,
            );
            if let Some(a) = &ask.aspect {
                form.text("size", &openai_image_size(a));
            }
            for (k, v) in &ask.options {
                form.text(k, &v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string()));
            }
            e.post_form("/images/edits", form)?
        }
        Kind::TextToVideo | Kind::ImageToVideo => return openai_video(u, ask),
        _ => return Err(cant(u, kind)),
    };
    let mut made = Vec::new();
    for item in answer["data"].as_array().cloned().unwrap_or_default() {
        if let Some(data) = item["b64_json"].as_str() {
            made.push(decoded(kind, data, Some("image/png"))?);
        } else if let Some(url) = item["url"].as_str() {
            made.push(fetch(u, kind, url, false)?);
        }
    }
    Ok(Started::Done(made))
}

fn openai_video(u: &Use, ask: &Ask) -> Result<Started, String> {
    let e = &u.endpoint;
    let mut body = Map::new();
    body.insert("model".into(), json!(u.model));
    body.insert("prompt".into(), json!(ask.prompt));
    if let Some(s) = ask.seconds {
        body.insert("seconds".into(), json!(format!("{}", s.round() as i64)));
    }
    if let Some(a) = &ask.aspect {
        body.insert("size".into(), json!(openai_video_size(a)));
    }
    if let Some(p) = &ask.image {
        body.insert("input_reference".into(), json!({"image_url": data_uri(p)?}));
    }
    let job = e.post_json("/videos", &with_options(body, ask), 300)?;
    let id = job["id"].as_str().ok_or_else(|| format!("{} answered no job id", e.name))?.to_owned();
    Ok(Started::Job(Handle { look: e.url(&format!("/videos/{id}")), id, ..Handle::default() }))
}

fn elevenlabs_sound(u: &Use, ask: &Ask) -> Result<Vec<Made>, String> {
    let mut body = Map::new();
    body.insert("text".into(), json!(ask.prompt));
    body.insert("model_id".into(), json!(u.model));
    if let Some(s) = ask.seconds {
        body.insert("duration_seconds".into(), json!(s.clamp(0.5, 30.0)));
    }
    let reply = u
        .endpoint
        .request("POST", &u.endpoint.url("/v1/sound-generation"), 600)
        .send_json(with_options(body, ask))
        .map_err(|e| u.endpoint.failed(e))?;
    let ext = ext_of(reply.content_type()).unwrap_or("mp3").to_owned();
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut reply.into_reader(), &mut bytes).map_err(|e| e.to_string())?;
    Ok(vec![Made { bytes, ext }])
}

fn gemini_make(u: &Use, kind: Kind, ask: &Ask) -> Result<Started, String> {
    let e = &u.endpoint;
    let model = u.model.trim().trim_start_matches("models/");
    match kind {
        Kind::TextToImage if model.starts_with("imagen") => {
            let mut parameters = json!({"sampleCount": 1});
            if let Some(a) = &ask.aspect {
                parameters["aspectRatio"] = json!(a);
            }
            let mut instance = Map::new();
            instance.insert("prompt".into(), json!(ask.prompt));
            let answer = e.post_json(&format!("/models/{model}:predict"), &json!({"instances": [instance], "parameters": with_options(parameters.as_object().cloned().unwrap_or_default(), ask)}), 600)?;
            answer["predictions"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter_map(|p| Some(decoded(kind, p["bytesBase64Encoded"].as_str()?, p["mimeType"].as_str())))
                .collect::<Result<Vec<_>, _>>()
                .map(Started::Done)
        }
        Kind::TextToImage | Kind::ImageToImage => {
            let mut parts = vec![json!({"text": ask.prompt})];
            if let Some(p) = &ask.image {
                let (bytes, mime) = picture(p)?;
                parts.push(json!({"inline_data": {"mime_type": mime, "data": b64(&bytes)}}));
            }
            let mut config = Map::new();
            config.insert("responseModalities".into(), json!(["TEXT", "IMAGE"]));
            if let Some(a) = &ask.aspect {
                config.insert("imageConfig".into(), json!({"aspectRatio": a}));
            }
            let answer = e.post_json(
                &format!("/models/{model}:generateContent"),
                &json!({"contents": [{"parts": parts}], "generationConfig": with_options(config, ask)}),
                600,
            )?;
            let parts = answer["candidates"][0]["content"]["parts"].as_array().cloned().unwrap_or_default();
            let made: Vec<Made> = parts
                .iter()
                .filter_map(|p| {
                    let d = p.get("inlineData").or_else(|| p.get("inline_data"))?;
                    Some(decoded(
                        kind,
                        d["data"].as_str()?,
                        d.get("mimeType").or_else(|| d.get("mime_type")).and_then(Value::as_str),
                    ))
                })
                .collect::<Result<_, _>>()?;
            if made.is_empty() {
                let said: String = parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join(" ");
                return Err(format!(
                    "{} made no picture{}",
                    e.name,
                    if said.trim().is_empty() { String::new() } else { format!(": {}", said.trim()) }
                ));
            }
            Ok(Started::Done(made))
        }
        Kind::TextToVideo | Kind::ImageToVideo => {
            let mut instance = Map::new();
            instance.insert("prompt".into(), json!(ask.prompt));
            if let Some(p) = &ask.image {
                let (bytes, mime) = picture(p)?;
                instance.insert("image".into(), json!({"inlineData": {"mimeType": mime, "data": b64(&bytes)}}));
            }
            let mut parameters = Map::new();
            if let Some(a) = &ask.aspect {
                parameters.insert("aspectRatio".into(), json!(a));
            }
            if let Some(s) = ask.seconds {
                parameters.insert("durationSeconds".into(), json!(s.round() as i64));
            }
            let job = e.post_json(
                &format!("/models/{model}:predictLongRunning"),
                &json!({"instances": [instance], "parameters": with_options(parameters, ask)}),
                300,
            )?;
            let name = job["name"].as_str().ok_or_else(|| format!("{} answered no job", e.name))?.to_owned();
            Ok(Started::Job(Handle { look: e.url(&format!("/{name}")), id: name, ..Handle::default() }))
        }
        _ => Err(cant(u, kind)),
    }
}

/// The inputs fal's and Replicate's models mostly take: prompt, picture, length and shape.
fn common_inputs(ask: &Ask, image_field: &str, seconds_as_text: bool) -> Result<Map<String, Value>, String> {
    let mut input = Map::new();
    if !ask.prompt.trim().is_empty() {
        input.insert("prompt".into(), json!(ask.prompt));
    }
    if let Some(p) = &ask.image {
        input.insert(ask.image_field.clone().unwrap_or_else(|| image_field.to_owned()), json!(data_uri(p)?));
    }
    if let Some(s) = ask.seconds {
        let whole = s.round() as i64;
        input.insert("duration".into(), if seconds_as_text { json!(whole.to_string()) } else { json!(whole) });
    }
    if let Some(a) = &ask.aspect {
        input.insert("aspect_ratio".into(), json!(a));
    }
    Ok(input)
}

fn fal_make(u: &Use, ask: &Ask, kind: Kind) -> Result<Started, String> {
    let e = &u.endpoint;
    let model = u.model.trim().trim_matches('/');
    // fal's video models mostly take their length as text, such as "5".
    let input =
        with_options(common_inputs(ask, "image_url", matches!(kind, Kind::TextToVideo | Kind::ImageToVideo))?, ask);
    let job = e.post_json(&format!("/{model}"), &input, 300)?;
    let field = |k: &str| job[k].as_str().map(str::to_owned).ok_or_else(|| format!("{} answered no job", e.name));
    Ok(Started::Job(Handle {
        id: job["request_id"].as_str().unwrap_or("").to_owned(),
        look: field("status_url")?,
        result: field("response_url")?,
        stop: job["cancel_url"].as_str().unwrap_or("").to_owned(),
    }))
}

fn replicate_make(u: &Use, kind: Kind, ask: &Ask) -> Result<Started, String> {
    let e = &u.endpoint;
    let model = u.model.trim();
    let input = with_options(common_inputs(ask, "image", false)?, ask);
    // owner/name runs the model's newest version; owner/name:version runs that one.
    let (url, body) = match model.split_once(':') {
        Some((_, version)) => (e.url("/predictions"), json!({"version": version, "input": input})),
        None => (e.url(&format!("/models/{model}/predictions")), json!({"input": input})),
    };
    // Replicate holds the answer up to a minute, so a quick model's files come back at once.
    let first =
        json_of(e.request("POST", &url, 300).set("Prefer", "wait=60").send_json(body).map_err(|x| e.failed(x))?)?;
    if let Some(made) = replicate_outcome(u, kind, &first)? {
        return Ok(Started::Done(made));
    }
    let look = first["urls"]["get"].as_str().ok_or_else(|| format!("{} answered no job to follow", e.name))?.to_owned();
    Ok(Started::Job(Handle {
        id: first["id"].as_str().unwrap_or("").to_owned(),
        look,
        result: String::new(),
        stop: first["urls"]["cancel"].as_str().unwrap_or("").to_owned(),
    }))
}

/// A Replicate prediction's files once it succeeded, None while it runs.
fn replicate_outcome(u: &Use, kind: Kind, now: &Value) -> Result<Option<Vec<Made>>, String> {
    match now["status"].as_str().unwrap_or("") {
        "succeeded" => {
            let mut urls = Vec::new();
            urls_in(&now["output"], &mut urls);
            urls.iter().map(|url| fetch(u, kind, url, false)).collect::<Result<Vec<_>, _>>().map(Some)
        }
        "failed" | "canceled" => {
            Err(format!("{} couldn't make it: {}", u.endpoint.name, now["error"].as_str().unwrap_or("no reason given")))
        }
        _ => Ok(None),
    }
}

/// `aspect` as a ratio Runway takes, such as `1280:720`.
fn runway_ratio(aspect: Option<&str>, image: bool) -> String {
    let (wide, tall, square) =
        if image { ("1920:1080", "1080:1920", "1024:1024") } else { ("1280:720", "720:1280", "960:960") };
    match aspect {
        None | Some("16:9") | Some("landscape") => wide.into(),
        Some("9:16") | Some("portrait") => tall.into(),
        Some("1:1") | Some("square") => square.into(),
        Some(other) => other.replace('x', ":"),
    }
}

fn runway_make(u: &Use, kind: Kind, ask: &Ask) -> Result<Started, String> {
    let e = &u.endpoint;
    let mut body = Map::new();
    body.insert("model".into(), json!(u.model));
    body.insert("promptText".into(), json!(ask.prompt));
    body.insert("ratio".into(), json!(runway_ratio(ask.aspect.as_deref(), kind == Kind::TextToImage)));
    if let Some(s) = ask.seconds.filter(|_| kind != Kind::TextToImage) {
        body.insert("duration".into(), json!(s.round() as i64));
    }
    let path = match kind {
        Kind::TextToImage => "/text_to_image",
        Kind::TextToVideo => "/text_to_video",
        Kind::ImageToVideo => {
            body.insert("promptImage".into(), json!(data_uri(ask.image.as_deref().ok_or("no picture")?)?));
            "/image_to_video"
        }
        _ => return Err(cant(u, kind)),
    };
    let job = e.post_json(path, &with_options(body, ask), 300)?;
    let id = job["id"].as_str().ok_or_else(|| format!("{} answered no job id", e.name))?.to_owned();
    let look = e.url(&format!("/tasks/{id}"));
    Ok(Started::Job(Handle { id, stop: look.clone(), look, result: String::new() }))
}

// ---- Requests ----

/// A `multipart/form-data` body.
pub(crate) struct Form {
    boundary: String,
    body: Vec<u8>,
}

impl Form {
    pub(crate) fn new() -> Form {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        Form { boundary: format!("leeway-{n:x}"), body: Vec::new() }
    }

    pub(crate) fn text(&mut self, name: &str, value: &str) {
        self.body.extend_from_slice(
            format!("--{}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n", self.boundary)
                .as_bytes(),
        );
    }

    pub(crate) fn file(&mut self, name: &str, file: &str, kind: &str, bytes: &[u8]) {
        self.body.extend_from_slice(
            format!("--{}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{file}\"\r\nContent-Type: {kind}\r\n\r\n", self.boundary).as_bytes(),
        );
        self.body.extend_from_slice(bytes);
        self.body.extend_from_slice(b"\r\n");
    }

    pub(crate) fn finish(mut self) -> (String, Vec<u8>) {
        self.body.extend_from_slice(format!("--{}--\r\n", self.boundary).as_bytes());
        (format!("multipart/form-data; boundary={}", self.boundary), self.body)
    }
}

/// Mono `samples` at `rate` as a 16-bit WAV file.
fn wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data = u32::try_from(samples.len() * 2).unwrap_or(u32::MAX - 36);
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::Receiver;

    #[test]
    fn every_known_service_suggests_a_model_for_each_kind_it_makes() {
        for k in KNOWN {
            for kind in k.kinds() {
                assert!(!k.suggested(kind).is_empty(), "{} suggests no model for {}", k.name, kind.label());
            }
        }
    }

    /// A server that answers each request with the next of `replies` (status, content type, body, where `{base}`
    /// becomes its own address) and hands back what it was sent: the request line, its headers and its body.
    fn serve(replies: Vec<(u16, &'static str, Vec<u8>)>) -> (String, Receiver<(String, Vec<u8>)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        let own = base.clone();
        std::thread::spawn(move || {
            for (status, kind, body) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line.to_ascii_lowercase().starts_with("content-length:") {
                        length = line[15..].trim().parse().unwrap();
                    }
                    if line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                let mut sent = vec![0; length];
                reader.read_exact(&mut sent).unwrap();
                tx.send((head, sent)).unwrap();
                let body = if kind.contains("json") {
                    String::from_utf8(body).unwrap().replace("{base}", &own).into_bytes()
                } else {
                    body
                };
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        (base, rx)
    }

    fn ok(v: Value) -> (u16, &'static str, Vec<u8>) {
        (200, "application/json", v.to_string().into_bytes())
    }

    fn using(protocol: Protocol, base: &str, model: &str) -> Use {
        Use {
            endpoint: Endpoint { protocol, name: "Svc".into(), base: base.into(), key: "k-123".into(), extra: vec![] },
            model: model.into(),
            voice: String::new(),
        }
    }

    fn second() -> Vec<f32> {
        (0..HEARING_RATE).map(|i| (i as f32 * 0.05).sin() * 0.2).collect()
    }

    fn png(dir: &Path) -> std::path::PathBuf {
        let p = dir.join("still.png");
        std::fs::write(&p, b"\x89PNG\r\n\x1a\nfake").unwrap();
        p
    }

    fn no() -> AtomicBool {
        AtomicBool::new(false)
    }

    #[test]
    fn openai_hears_words_and_newer_models_answer_text() {
        let reply = json!({"text": "Hello there", "words": [{"word": "Hello", "start": 0.1, "end": 0.4}, {"word": "there", "start": 0.5, "end": 0.9}]});
        let (base, sent) = serve(vec![ok(reply), ok(json!({"text": "Hello  there"}))]);
        let words =
            transcribe(&using(Protocol::OpenAi, &format!("{base}/v1"), "whisper-1"), &second(), 2_000_000, Some("en"))
                .unwrap();
        assert_eq!(
            words,
            vec![
                Word { start_us: 2_100_000, end_us: 2_400_000, text: "Hello".into() },
                Word { start_us: 2_500_000, end_us: 2_900_000, text: "there".into() }
            ]
        );
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /v1/audio/transcriptions") && head.contains("Bearer k-123"), "{head}");
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("whisper-1") && body.contains("timestamp_granularities[]") && body.contains("RIFF"));

        let words =
            transcribe(&using(Protocol::OpenAi, &format!("{base}/v1"), "gpt-4o-transcribe"), &second(), 0, None)
                .unwrap();
        assert_eq!(words, vec![Word { start_us: 0, end_us: 1_000_000, text: "Hello there".into() }]);
        let (_, body) = sent.recv().unwrap();
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("gpt-4o-transcribe") && !body.contains("timestamp_granularities"));
    }

    #[test]
    fn deepgram_elevenlabs_and_cohere_hear() {
        let deepgram = json!({"results": {"channels": [{"alternatives": [{"words": [{"word": "hi", "punctuated_word": "Hi.", "start": 1.0, "end": 1.25}]}]}]}});
        let eleven = json!({"words": [{"text": "Yes", "start": 0.0, "end": 0.3, "type": "word"}, {"text": " ", "start": 0.3, "end": 0.4, "type": "spacing"}, {"text": "(laughs)", "start": 0.4, "end": 0.9, "type": "audio_event"}]});
        let (base, sent) = serve(vec![ok(deepgram), ok(eleven), ok(json!({"text": "Bonjour à tous"}))]);
        let words = transcribe(&using(Protocol::Deepgram, &base, "nova-2"), &second(), 0, None).unwrap();
        assert_eq!(words, vec![Word { start_us: 1_000_000, end_us: 1_250_000, text: "Hi.".into() }]);
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /v1/listen?model=nova-2&smart_format=true&detect_language=true"), "{head}");
        assert!(head.contains("Token k-123") && head.to_ascii_lowercase().contains("content-type: audio/wav"));
        assert_eq!(&body[..4], b"RIFF");

        let words = transcribe(&using(Protocol::ElevenLabs, &base, ""), &second(), 500_000, Some("en")).unwrap();
        assert_eq!(words, vec![Word { start_us: 500_000, end_us: 800_000, text: "Yes".into() }]);
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /v1/speech-to-text") && head.contains("xi-api-key: k-123"), "{head}");
        assert!(String::from_utf8_lossy(&body).contains("scribe_v2"));

        let words =
            transcribe(&using(Protocol::Cohere, &base, "cohere-transcribe-2.0"), &second(), 3_000_000, Some("fr"))
                .unwrap();
        assert_eq!(words, vec![Word { start_us: 3_000_000, end_us: 4_000_000, text: "Bonjour à tous".into() }]);
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /v2/audio/transcriptions") && head.contains("Bearer k-123"), "{head}");
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("cohere-transcribe-2.0") && body.contains("name=\"language\"\r\n\r\nfr"));
    }

    #[test]
    fn openai_and_elevenlabs_speak() {
        let pcm = vec![0u8; 24_000];
        let (base, sent) =
            serve(vec![(200, "application/octet-stream", pcm.clone()), (200, "application/octet-stream", pcm)]);
        let mut u = using(Protocol::OpenAi, &format!("{base}/v1"), "tts-1");
        u.voice = "nova".into();
        assert_eq!(speak(&u, "Hello.", 1.0).unwrap().len(), 12_000);
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /v1/audio/speech"), "{head}");
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            (body["voice"].as_str(), body["model"].as_str(), body["response_format"].as_str()),
            (Some("nova"), Some("tts-1"), Some("pcm"))
        );

        let mut u = using(Protocol::ElevenLabs, &base, "eleven_v3");
        u.voice = "v-1".into();
        speak(&u, "Hi.", 1.0).unwrap();
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /v1/text-to-speech/v-1?output_format=pcm_24000"), "{head}");
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["model_id"], "eleven_v3");
        assert_eq!(
            speak(&using(Protocol::Fal, &base, "x"), "Hi", 1.0).unwrap_err(),
            "Svc (fal API) doesn't do text to speech here"
        );
    }

    #[test]
    fn a_service_error_reads_as_its_message() {
        let (base, _sent) =
            serve(vec![(401, "application/json", br#"{"error":{"message":"Incorrect API key provided"}}"#.to_vec())]);
        let e = speak(&using(Protocol::OpenAi, &base, ""), "Hi.", 1.0).unwrap_err();
        assert_eq!(e, "Svc answered 401: Incorrect API key provided. Check its API key in Settings > Providers.");
    }

    #[test]
    fn openai_makes_and_edits_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let (base, sent) = serve(vec![
            ok(json!({"data": [{"b64_json": b64(b"picture")}]})),
            ok(json!({"data": [{"url": "{base}/files/out.webp"}]})),
            (200, "image/webp", b"edited".to_vec()),
        ]);
        let u = using(Protocol::OpenAi, &base, "gpt-image-1");
        let ask = Ask { prompt: "A red kite".into(), aspect: Some("16:9".into()), ..Ask::default() };
        assert_eq!(
            generate(&u, Kind::TextToImage, &ask, &no()).unwrap(),
            vec![Made { bytes: b"picture".to_vec(), ext: "png".into() }]
        );
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /images/generations"), "{head}");
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!((body["model"].as_str(), body["size"].as_str()), (Some("gpt-image-1"), Some("1536x1024")));

        let ask = Ask { prompt: "Make it blue".into(), image: Some(png(dir.path())), ..Ask::default() };
        assert_eq!(
            generate(&u, Kind::ImageToImage, &ask, &no()).unwrap(),
            vec![Made { bytes: b"edited".to_vec(), ext: "webp".into() }]
        );
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /images/edits"), "{head}");
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("name=\"image\"; filename=\"still.png\"") && body.contains("Make it blue"));
        let (head, _) = sent.recv().unwrap();
        assert!(head.starts_with("GET /files/out.webp") && !head.contains("k-123"), "{head}");
    }

    #[test]
    fn openai_video_waits_for_the_job() {
        let dir = tempfile::tempdir().unwrap();
        let (base, sent) = serve(vec![
            ok(json!({"id": "vid_1", "status": "queued"})),
            ok(json!({"id": "vid_1", "status": "in_progress"})),
            ok(json!({"id": "vid_1", "status": "completed"})),
            (200, "video/mp4", b"movie".to_vec()),
        ]);
        let u = using(Protocol::OpenAi, &base, "some-video-model");
        let ask = Ask {
            prompt: "Waves".into(),
            image: Some(png(dir.path())),
            seconds: Some(8.0),
            aspect: Some("16:9".into()),
            ..Ask::default()
        };
        assert_eq!(
            generate(&u, Kind::ImageToVideo, &ask, &no()).unwrap(),
            vec![Made { bytes: b"movie".to_vec(), ext: "mp4".into() }]
        );
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /videos"), "{head}");
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!((body["seconds"].as_str(), body["size"].as_str()), (Some("8"), Some("1280x720")));
        assert!(body["input_reference"]["image_url"].as_str().unwrap().starts_with("data:image/png;base64,"));
        assert!(sent.recv().unwrap().0.starts_with("GET /videos/vid_1 "));
        sent.recv().unwrap();
        let (head, _) = sent.recv().unwrap();
        assert!(head.starts_with("GET /videos/vid_1/content") && head.contains("Bearer k-123"), "{head}");
    }

    #[test]
    fn gemini_makes_pictures_and_video() {
        let dir = tempfile::tempdir().unwrap();
        let (base, sent) = serve(vec![
            ok(
                json!({"candidates": [{"content": {"parts": [{"text": "Here"}, {"inlineData": {"mimeType": "image/jpeg", "data": b64(b"jpeg")}}]}}]}),
            ),
            ok(json!({"predictions": [{"bytesBase64Encoded": b64(b"png"), "mimeType": "image/png"}]})),
            ok(json!({"name": "models/veo/operations/op1"})),
            ok(json!({"name": "models/veo/operations/op1", "done": false})),
            ok(
                json!({"done": true, "response": {"generateVideoResponse": {"generatedSamples": [{"video": {"uri": "{base}/files/v1:download?alt=media"}}]}}}),
            ),
            (200, "video/mp4", b"veo".to_vec()),
        ]);
        let u = using(Protocol::Gemini, &base, "gemini-2.5-flash-image");
        let ask = Ask { prompt: "A cat".into(), image: Some(png(dir.path())), ..Ask::default() };
        assert_eq!(
            generate(&u, Kind::ImageToImage, &ask, &no()).unwrap(),
            vec![Made { bytes: b"jpeg".to_vec(), ext: "jpg".into() }]
        );
        let (head, body) = sent.recv().unwrap();
        assert!(
            head.starts_with("POST /models/gemini-2.5-flash-image:generateContent")
                && head.contains("x-goog-api-key: k-123"),
            "{head}"
        );
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["contents"][0]["parts"][1]["inline_data"]["mime_type"], "image/png");

        let u = using(Protocol::Gemini, &base, "imagen-4.0-generate-001");
        let ask = Ask { prompt: "A dog".into(), aspect: Some("1:1".into()), ..Ask::default() };
        assert_eq!(generate(&u, Kind::TextToImage, &ask, &no()).unwrap()[0].ext, "png");
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /models/imagen-4.0-generate-001:predict"), "{head}");
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["parameters"]["aspectRatio"], "1:1");

        let u = using(Protocol::Gemini, &base, "veo-3.0-generate-001");
        let ask = Ask { prompt: "Rain".into(), seconds: Some(8.0), ..Ask::default() };
        assert_eq!(
            generate(&u, Kind::TextToVideo, &ask, &no()).unwrap(),
            vec![Made { bytes: b"veo".to_vec(), ext: "mp4".into() }]
        );
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /models/veo-3.0-generate-001:predictLongRunning"), "{head}");
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["parameters"]["durationSeconds"], 8);
        assert!(sent.recv().unwrap().0.starts_with("GET /models/veo/operations/op1 "));
        sent.recv().unwrap();
        let (head, _) = sent.recv().unwrap();
        assert!(head.starts_with("GET /files/v1:download") && head.contains("x-goog-api-key: k-123"), "{head}");
    }

    #[test]
    fn fal_queues_and_fetches_the_result() {
        let dir = tempfile::tempdir().unwrap();
        let (base, sent) = serve(vec![
            ok(
                json!({"request_id": "r1", "status_url": "{base}/fal-ai/kling/requests/r1/status", "response_url": "{base}/fal-ai/kling/requests/r1"}),
            ),
            ok(json!({"status": "IN_PROGRESS"})),
            ok(json!({"status": "COMPLETED"})),
            ok(json!({"video": {"url": "{base}/media/out.mp4", "content_type": "video/mp4"}})),
            (200, "application/octet-stream", b"clip".to_vec()),
        ]);
        let mut options = Map::new();
        options.insert("negative_prompt".into(), json!("blur"));
        let ask = Ask {
            prompt: "A boat".into(),
            image: Some(png(dir.path())),
            seconds: Some(5.0),
            options,
            ..Ask::default()
        };
        let made =
            generate(&using(Protocol::Fal, &base, "fal-ai/kling/image-to-video"), Kind::ImageToVideo, &ask, &no())
                .unwrap();
        assert_eq!(made, vec![Made { bytes: b"clip".to_vec(), ext: "mp4".into() }]);
        let (head, body) = sent.recv().unwrap();
        assert!(
            head.starts_with("POST /fal-ai/kling/image-to-video") && head.contains("Authorization: Key k-123"),
            "{head}"
        );
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!((body["duration"].as_str(), body["negative_prompt"].as_str()), (Some("5"), Some("blur")));
        assert!(body["image_url"].as_str().unwrap().starts_with("data:image/png"));
        assert!(sent.recv().unwrap().0.starts_with("GET /fal-ai/kling/requests/r1/status"));
    }

    #[test]
    fn replicate_follows_the_prediction() {
        let (base, sent) = serve(vec![
            (
                201,
                "application/json",
                json!({"id": "p1", "status": "processing", "urls": {"get": "{base}/v1/predictions/p1"}})
                    .to_string()
                    .into_bytes(),
            ),
            ok(json!({"id": "p1", "status": "succeeded", "output": ["{base}/out/a.webp", "{base}/out/b.webp"]})),
            (200, "image/webp", b"a".to_vec()),
            (200, "image/webp", b"b".to_vec()),
        ]);
        let ask = Ask { prompt: "Two pears".into(), aspect: Some("1:1".into()), ..Ask::default() };
        let made = generate(
            &using(Protocol::Replicate, &format!("{base}/v1"), "black-forest-labs/flux-schnell"),
            Kind::TextToImage,
            &ask,
            &no(),
        )
        .unwrap();
        assert_eq!(made.len(), 2);
        let (head, body) = sent.recv().unwrap();
        assert!(
            head.starts_with("POST /v1/models/black-forest-labs/flux-schnell/predictions")
                && head.contains("Prefer: wait=60"),
            "{head}"
        );
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["input"]["aspect_ratio"], "1:1");
    }

    #[test]
    fn runway_runs_a_task_and_a_failure_reads_as_its_reason() {
        let dir = tempfile::tempdir().unwrap();
        let (base, sent) = serve(vec![
            ok(json!({"id": "t1"})),
            ok(json!({"status": "SUCCEEDED", "output": ["{base}/o/clip.mp4"]})),
            (200, "video/mp4", b"run".to_vec()),
            ok(json!({"id": "t2"})),
            ok(json!({"status": "FAILED", "failure": "The prompt was not allowed"})),
        ]);
        let u = using(Protocol::Runway, &base, "gen4_turbo");
        let ask = Ask {
            prompt: "Pan left".into(),
            image: Some(png(dir.path())),
            seconds: Some(5.0),
            aspect: Some("9:16".into()),
            ..Ask::default()
        };
        assert_eq!(generate(&u, Kind::ImageToVideo, &ask, &no()).unwrap()[0].bytes, b"run");
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /image_to_video") && head.contains("X-Runway-Version: 2024-11-06"), "{head}");
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!((body["ratio"].as_str(), body["duration"].as_i64()), (Some("720:1280"), Some(5)));
        let e = generate(&u, Kind::TextToVideo, &Ask { prompt: "x".into(), ..Ask::default() }, &no()).unwrap_err();
        assert_eq!(e, "Svc couldn't make it: The prompt was not allowed");
    }

    #[test]
    fn elevenlabs_makes_sound() {
        let (base, sent) = serve(vec![(200, "audio/mpeg", b"ID3".to_vec())]);
        let ask = Ask { prompt: "Door creaks".into(), seconds: Some(3.0), ..Ask::default() };
        assert_eq!(
            generate(&using(Protocol::ElevenLabs, &base, "eleven_text_to_sound_v2"), Kind::TextToSound, &ask, &no())
                .unwrap()[0]
                .ext,
            "mp3"
        );
        let (head, body) = sent.recv().unwrap();
        assert!(head.starts_with("POST /v1/sound-generation"), "{head}");
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["duration_seconds"], 3.0);
    }

    #[test]
    fn what_cant_be_made_says_why_and_a_wait_can_be_stopped() {
        let u = using(Protocol::Deepgram, "http://127.0.0.1:9", "nova-3");
        assert_eq!(
            generate(&u, Kind::TextToImage, &Ask { prompt: "x".into(), ..Ask::default() }, &no()).unwrap_err(),
            "Svc (Deepgram API) doesn't do text to image here"
        );
        let u = using(Protocol::Fal, "http://127.0.0.1:9", "");
        assert!(generate(&u, Kind::TextToImage, &Ask { prompt: "x".into(), ..Ask::default() }, &no())
            .unwrap_err()
            .starts_with("no model is set"));
        assert!(generate(&u, Kind::ImageToVideo, &Ask::default(), &no()).unwrap_err().contains("needs a picture"));
        let stop = AtomicBool::new(true);
        assert_eq!(wait::<()>("Svc", &stop, || Ok(None)).unwrap_err(), "stopped");
    }

    #[test]
    fn each_service_lists_its_models_with_what_they_do() {
        let does = |list: &[ModelInfo], id: &str| {
            let m = list.iter().find(|m| m.id == id).unwrap_or_else(|| panic!("{id} isn't listed"));
            (m.input.clone().unwrap_or_default().join("+"), m.output.clone().unwrap_or_default())
        };
        let (base, sent) = serve(vec![
            ok(
                json!({"data": [{"id": "gpt-5"}, {"id": "whisper-1"}, {"id": "gpt-image-1"}, {"id": "text-embedding-3"}]}),
            ),
            ok(json!({"models": [
                {"name": "models/veo-3.0-generate-001", "displayName": "Veo 3", "supportedGenerationMethods": ["predictLongRunning"]},
                {"name": "models/gemini-2.5-flash-image", "supportedGenerationMethods": ["generateContent"]},
                {"name": "models/gemini-2.5-pro", "supportedGenerationMethods": ["generateContent"]}]})),
            ok(
                json!([{"model_id": "eleven_v3", "name": "Eleven v3", "can_do_text_to_speech": true}, {"model_id": "eleven_sts", "can_do_text_to_speech": false}]),
            ),
            ok(
                json!({"stt": [{"name": "nova-3", "canonical_name": "nova-3"}], "tts": [{"name": "aura-2", "canonical_name": "aura-2-thalia-en"}]}),
            ),
            ok(json!({"models": [{"name": "command-a"}, {"name": "cohere-transcribe-03-2026"}]})),
            ok(json!({"organization": {}, "tier": {"models": {"gen4_turbo": {}, "gen4_image": {}, "upscale_v1": {}}}})),
        ]);
        let e = |p| Endpoint { protocol: p, name: "Svc".into(), base: base.clone(), key: "k".into(), extra: vec![] };
        let openai = list_models(&e(Protocol::OpenAi)).unwrap();
        assert_eq!(openai.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["whisper-1", "gpt-image-1"]);
        assert_eq!(does(&openai, "whisper-1"), ("audio".into(), "text".into()));
        assert_eq!(does(&openai, "gpt-image-1"), ("text+image".into(), "image".into()));
        let gemini = list_models(&e(Protocol::Gemini)).unwrap();
        assert_eq!(does(&gemini, "veo-3.0-generate-001"), ("text+image".into(), "video".into()));
        assert_eq!(gemini.iter().find(|m| m.id == "veo-3.0-generate-001").unwrap().name.as_deref(), Some("Veo 3"));
        assert!(!gemini.iter().any(|m| m.id == "gemini-2.5-pro"));
        let eleven = list_models(&e(Protocol::ElevenLabs)).unwrap();
        assert_eq!((eleven.len(), does(&eleven, "eleven_v3")), (1, ("text".into(), "speech".into())));
        assert_eq!(does(&list_models(&e(Protocol::Deepgram)).unwrap(), "nova-3"), ("audio".into(), "text".into()));
        let cohere = list_models(&e(Protocol::Cohere)).unwrap();
        assert_eq!(cohere.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["cohere-transcribe-03-2026"]);
        let runway = list_models(&e(Protocol::Runway)).unwrap();
        assert_eq!(does(&runway, "gen4_turbo"), ("image".into(), "video".into()));
        assert_eq!(does(&runway, "gen4_image"), ("text".into(), "image".into()));
        assert!(!runway.iter().any(|m| m.id == "upscale_v1"));
        let heads: Vec<String> = sent.try_iter().map(|(h, _)| h.lines().next().unwrap_or("").to_string()).collect();
        assert!(heads[2].starts_with("GET /v1/models ") && heads[5].starts_with("GET /organization "), "{heads:?}");
    }

    #[test]
    fn fal_and_replicate_list_models_by_kind_and_fal_gives_prices() {
        let empty = || ok(json!({"models": [], "has_more": false}));
        let (base, sent) = serve(vec![
            ok(
                json!({"models": [{"endpoint_id": "fal-ai/flux/dev", "metadata": {"display_name": "FLUX.1 [dev]", "category": "text-to-image"}}], "next_cursor": "c2", "has_more": true}),
            ),
            ok(json!({"models": [{"endpoint_id": "fal-ai/flux/schnell"}], "next_cursor": null, "has_more": false})),
            empty(),
            ok(json!({"models": [{"endpoint_id": "fal-ai/kling/text-to-video"}], "has_more": false})),
            empty(),
            empty(),
            ok(
                json!({"prices": [{"endpoint_id": "fal-ai/flux/dev", "unit_price": 0.025, "unit": "image", "currency": "USD"}]}),
            ),
        ]);
        let fal = list_models(&Endpoint {
            protocol: Protocol::Fal,
            name: "fal".into(),
            base: base.clone(),
            key: "k".into(),
            extra: vec![],
        })
        .unwrap();
        let dev = fal.iter().find(|m| m.id == "fal-ai/flux/dev").unwrap();
        assert_eq!((dev.name.as_deref(), dev.output.as_deref()), (Some("FLUX.1 [dev]"), Some("image")));
        assert_eq!(dev.price, Some(catalog::UnitPrice { usd: 0.025, per: "image".into() }));
        assert_eq!(fal.iter().find(|m| m.id == "fal-ai/kling/text-to-video").unwrap().output.as_deref(), Some("video"));
        let heads: Vec<String> = sent.try_iter().map(|(h, _)| h.lines().next().unwrap_or("").to_string()).collect();
        assert!(heads[0].starts_with("GET /models?category=text-to-image&status=active&limit=100 "), "{heads:?}");
        assert!(heads[1].contains("&cursor=c2"), "{heads:?}");
        assert!(heads[6].starts_with("GET /models/pricing?endpoint_id=fal-ai/flux/dev&"), "{heads:?}");

        let group = |owner: &str, name: &str| ok(json!({"slug": "x", "models": [{"owner": owner, "name": name}]}));
        let (base, _rep) = serve(vec![
            group("black-forest-labs", "flux-dev"),
            group("bfl", "kontext"),
            group("google", "veo-3"),
            group("kwaivgi", "kling"),
            group("meta", "musicgen"),
        ]);
        let rep = list_models(&Endpoint {
            protocol: Protocol::Replicate,
            name: "r".into(),
            base,
            key: "k".into(),
            extra: vec![],
        })
        .unwrap();
        let out: Vec<(&str, &str)> = rep.iter().map(|m| (m.id.as_str(), m.output.as_deref().unwrap_or(""))).collect();
        assert_eq!(
            out,
            [
                ("black-forest-labs/flux-dev", "image"),
                ("bfl/kontext", "image"),
                ("google/veo-3", "video"),
                ("kwaivgi/kling", "video"),
                ("meta/musicgen", "sound")
            ]
        );
    }

    #[test]
    fn every_known_service_makes_only_what_its_protocol_does() {
        for k in KNOWN {
            assert!(k.kinds().iter().all(|kind| k.protocol.kinds().contains(kind)), "{}", k.id);
            assert!(k.key_env.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'));
        }
        assert_eq!(ext_in_url("https://x/a/b.MP4?sig=1"), Some("mp4".into()));
        assert_eq!(runway_ratio(Some("1280x768"), false), "1280:768");
    }

    #[test]
    fn gemini_watches_a_video_and_says_what_happens() {
        let (base, sent) = serve(vec![ok(
            json!({"candidates": [{"content": {"parts": [{"text": "0:00 A kite rises."}, {"text": " 0:04 It lands."}]}}]}),
        )]);
        let dir = tempfile::tempdir().unwrap();
        let clip = dir.path().join("clip.mp4");
        std::fs::write(&clip, b"tiny").unwrap();
        let u = using(Protocol::Gemini, &base, "gemini-2.5-flash");
        assert_eq!(describe(&u, &clip, "", &no()).unwrap(), "0:00 A kite rises. 0:04 It lands.");
        let (head, body) = sent.recv().unwrap();
        assert!(
            head.starts_with("POST /models/gemini-2.5-flash:generateContent") && head.contains("x-goog-api-key: k-123"),
            "{head}"
        );
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["contents"][0]["parts"][0]["inline_data"]["mime_type"], "video/mp4");
        assert!(body["contents"][0]["parts"][1]["text"].as_str().unwrap().starts_with("Describe what happens"));
        assert!(describe(&using(Protocol::OpenAi, &base, "x"), &clip, "", &no())
            .unwrap_err()
            .contains("doesn't do video to text"));
        assert!(describe(&u, &dir.path().join("a.txt"), "", &no()).unwrap_err().contains("isn't a video"));
        assert_eq!(
            gemini_upload_url("https://generativelanguage.googleapis.com/v1beta"),
            "https://generativelanguage.googleapis.com/upload/v1beta/files"
        );
        assert_eq!(
            gemini_upload_url("https://gw.example.com/google/v1beta/"),
            "https://gw.example.com/google/upload/v1beta/files"
        );
    }

    #[test]
    fn long_text_is_said_in_pieces() {
        let text = "One two three. ".repeat(400);
        let p = pieces(&text, 4000);
        assert!(p.len() >= 2 && p.iter().all(|s| s.len() <= 4000 && s.ends_with('.')));
        assert_eq!(p.join(" ").split_whitespace().count(), text.split_whitespace().count());
    }
}
