//! The services Leeway knows, and what its notes say their media models do.

use super::*;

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
            (Kind::TextToImage, &["gemini-nano-banana-2.1", "gemini-2.5-flash-image"]),
            (Kind::ImageToImage, &["gemini-nano-banana-2.1", "gemini-2.5-flash-image"]),
            (Kind::TextToVideo, &["gemini-omni-1.1-flash"]),
            (Kind::ImageToVideo, &["gemini-omni-1.1-flash"]),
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
                &[
                    "fal-ai/kling-video/v2.5-turbo/pro/image-to-video",
                    "fal-ai/kling-video/v3/standard/image-to-video",
                    "fal-ai/kling-video/o3/standard/reference-to-video",
                    "fal-ai/kling-video/o3/4k/reference-to-video",
                    "kling/v4/reference-to-video",
                ],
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
pub(super) fn add_io(out: &mut Vec<ModelInfo>, id: &str, input: &str, output: &str, source: &str) {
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
