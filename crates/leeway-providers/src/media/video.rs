//! Versioned model-specific video input capabilities and conservative request translation.
//!
//! A documented capability is not a measured quality claim. A structured request is compiled only
//! when we know its model's schema; the legacy single-image and raw options APIs remain available.

use super::{make, Ask, Kind, Protocol, Use};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;

/// Why a picture was supplied, independently of its order and filename.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceRole {
    Character,
    Environment,
    Object,
    Style,
}

impl ReferenceRole {
    fn label(self) -> &'static str {
        match self {
            Self::Character => "character",
            Self::Environment => "environment",
            Self::Object => "object",
            Self::Style => "style",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceImage {
    pub path: PathBuf,
    pub role: ReferenceRole,
    pub label: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct VideoReferences {
    pub start_frame: Option<PathBuf>,
    pub end_frame: Option<PathBuf>,
    pub reference_images: Vec<ReferenceImage>,
}

impl VideoReferences {
    pub fn is_empty(&self) -> bool {
        self.start_frame.is_none() && self.end_frame.is_none() && self.reference_images.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Adapter {
    FalO3,
    GeminiOmni,
}

struct Profile {
    protocol: Protocol,
    model: &'static str,
    adapter: Adapter,
    source: &'static str,
    /// A verified numeric limit on unpositioned reference images, not on all images.
    max_references: Option<usize>,
}

// Keep a model and its exact endpoint together. Do not match all future versions by prefix.
const PROFILES: &[Profile] = &[
    Profile {
        protocol: Protocol::Fal,
        model: "fal-ai/kling-video/o3/standard/reference-to-video",
        adapter: Adapter::FalO3,
        source: "https://fal.ai/models/fal-ai/kling-video/o3/standard/reference-to-video/api",
        // The documented four-image limit is for requests containing reference video, not these image-only requests.
        max_references: None,
    },
    Profile {
        protocol: Protocol::Fal,
        model: "fal-ai/kling-video/o3/4k/reference-to-video",
        adapter: Adapter::FalO3,
        source: "https://fal.ai/models/fal-ai/kling-video/o3/4k/reference-to-video/api",
        max_references: Some(7),
    },
    Profile {
        protocol: Protocol::Gemini,
        model: "gemini-omni-1.2-flash",
        adapter: Adapter::GeminiOmni,
        source: "https://ai.google.dev/gemini-api/docs/omni",
        max_references: Some(6),
    },
];

fn profile(protocol: Protocol, model: &str) -> Option<&'static Profile> {
    let model = model.trim().trim_matches('/');
    let model = if protocol == Protocol::Gemini { model.trim_start_matches("models/") } else { model };
    PROFILES.iter().find(|p| p.protocol == protocol && p.model == model)
}

fn profile_value(p: &Profile) -> Value {
    json!({
        "protocol": p.protocol.id(),
        "model": p.model,
        "source": p.source,
        "checked_on": "2026-12-27",
        "start_frame": "documented",
        "end_frame": "documented",
        "reference_images": "documented",
        "max_reference_images": p.max_references,
        "frames_with_reference_images": match p.adapter {
            Adapter::FalO3 => "documented",
            Adapter::GeminiOmni => "unknown"
        },
        "end_frame_without_start": match p.adapter {
            Adapter::FalO3 => "documented",
            Adapter::GeminiOmni => "unknown"
        },
        "reference_roles": "semantic_prompt_labels",
        "duration_seconds": {"min": 3, "max": 15},
        "interpolation_max_seconds": match p.adapter { Adapter::FalO3 => 15, Adapter::GeminiOmni => 10 },
        "native_audio": "documented",
        "video_editing": match p.adapter { Adapter::FalO3 => "unknown", Adapter::GeminiOmni => "documented" },
        "video_extension": match p.adapter { Adapter::FalO3 => "unknown", Adapter::GeminiOmni => "documented" },
        "audio_reference": match p.adapter { Adapter::FalO3 => "unknown", Adapter::GeminiOmni => "unsupported" },
        // These are API input profiles, not claims of visual continuity or performance.
        "camera_control": "unknown",
        "motion_graphics": "unknown",
        "expressions": "unknown",
        "transitions_quality": "unknown",
        "continuity_quality": "unknown",
        "live_adapter_test": "unknown",
    })
}

/// The evidence-backed subset, to extend as each exact model's input schema is reviewed.
pub fn video_capabilities() -> Vec<Value> {
    PROFILES.iter().map(profile_value).collect()
}

/// Unknown does not mean unsupported by the vendor; it means Leeway has not verified the schema.
pub fn video_model_capabilities(protocol: Protocol, model: &str) -> Value {
    profile(protocol, model).map(profile_value).unwrap_or_else(|| {
        json!({
            "protocol": protocol.id(), "model": model,
            "source": null, "checked_on": null,
            "start_frame": "unknown", "end_frame": "unknown",
            "reference_images": "unknown", "max_reference_images": null,
            "frames_with_reference_images": "unknown",
            "native_audio": "unknown", "video_editing": "unknown", "video_extension": "unknown",
            "audio_reference": "unknown", "camera_control": "unknown", "motion_graphics": "unknown",
            "expressions": "unknown", "transitions_quality": "unknown",
            "continuity_quality": "unknown", "live_adapter_test": "unknown",
        })
    })
}

fn reject_options(ask: &Ask, reserved: &[&str]) -> Result<(), String> {
    if let Some(key) = reserved.iter().find(|key| ask.options.contains_key(**key)) {
        return Err(format!("structured video references conflict with options.{key}; supply it through the typed input"));
    }
    Ok(())
}

/// Compile the entire role-aware input to the existing adapter's options. Never invent an image field
/// for an unknown model, and never silently drop a reference or downgrade a frame to a generic image.
pub(super) fn prepare(u: &Use, kind: Kind, ask: &Ask, refs: &VideoReferences) -> Result<Ask, String> {
    if !matches!(kind, Kind::TextToVideo | Kind::ImageToVideo) {
        return Err("structured video references are only for video generation".into());
    }
    if refs.is_empty() {
        return Err("give at least one start frame, end frame or reference image".into());
    }
    if ask.image.is_some() || ask.image_field.is_some() {
        return Err("do not combine structured references with legacy image or image_field".into());
    }
    if ask.prompt.trim().is_empty() {
        return Err("give a prompt describing the scene and its intended references".into());
    }
    if refs.reference_images.iter().any(|r| r.label.trim().is_empty()) {
        return Err("every reference image needs a label identifying its intended subject or purpose".into());
    }
    let p = profile(u.endpoint.protocol, &u.model).ok_or_else(|| {
        format!(
            "typed video reference capabilities are unknown for {} ({}); inspect media_video_capabilities or choose a verified model",
            u.endpoint.name, u.model
        )
    })?;
    if p.max_references.is_some_and(|max| refs.reference_images.len() > max) {
        return Err(format!("{} accepts at most {} unpositioned reference images", u.model, p.max_references.unwrap_or_default()));
    }
    if let Some(seconds) = ask.seconds {
        let max = if p.adapter == Adapter::GeminiOmni && refs.end_frame.is_some() { 10.0 } else { 15.0 };
        if !seconds.is_finite() || seconds.fract() != 0.0 || !(3.0..=max).contains(&seconds) {
            return Err(format!("{} needs a whole-second duration from 3 to {max} for this request", u.model));
        }
    }
    let mut out = ask.clone();
    out.video_refs = None;
    match p.adapter {
        Adapter::FalO3 => {
            // Native first/last fields; appearance references carry explicit @ImageN semantic labels.
            reject_options(ask, &["prompt", "multi_prompt", "image", "image_url", "start_image_url", "end_image_url",
                "image_urls", "elements", "duration", "aspect_ratio"])?;
            if let Some(frame) = &refs.start_frame {
                out.options.insert("start_image_url".into(), json!(make::data_uri(frame)?));
            }
            if let Some(frame) = &refs.end_frame {
                out.options.insert("end_image_url".into(), json!(make::data_uri(frame)?));
            }
            if !refs.reference_images.is_empty() {
                let images = refs.reference_images.iter().map(|r| make::data_uri(&r.path)).collect::<Result<Vec<_>, _>>()?;
                out.options.insert("image_urls".into(), json!(images));
                for (i, r) in refs.reference_images.iter().enumerate() {
                    out.prompt.push_str(&format!("\n@Image{} is a {} reference for {}. {}", i + 1, r.role.label(), r.label, r.description));
                }
            }
        }
        Adapter::GeminiOmni => {
            // Documentation describes image-only references and two-image interpolation separately.
            // Do not assume that a mixed keyframe/reference sequence is interpreted as intended.
            if !refs.reference_images.is_empty() && (refs.start_frame.is_some() || refs.end_frame.is_some()) {
                return Err("Gemini Omni's combined keyframes and appearance-reference mode is unverified; choose a model that documents both".into());
            }
            if refs.end_frame.is_some() && refs.start_frame.is_none() {
                return Err("Gemini Omni's final-frame interpolation needs a first frame too".into());
            }
            reject_options(ask, &["model", "input", "prompt", "generation_config", "response_format"])?;
            let mut input = Vec::new();
            let mut prompt = ask.prompt.clone();
            for (frame, position) in [(&refs.start_frame, "first"), (&refs.end_frame, "last")] {
                if let Some(frame) = frame {
                    let (bytes, mime) = make::picture(frame)?;
                    input.push(json!({"type": "image", "data": make::b64(&bytes), "mime_type": mime}));
                    prompt.push_str(&format!("\nImage {} is the {position} frame of the generated video.", input.len()));
                }
            }
            for r in &refs.reference_images {
                let (bytes, mime) = make::picture(&r.path)?;
                input.push(json!({"type": "image", "data": make::b64(&bytes), "mime_type": mime}));
                prompt.push_str(&format!("\nImage {} is a {} reference for {}. {}", input.len(), r.role.label(), r.label, r.description));
            }
            input.push(json!({"type": "text", "text": prompt}));
            out.options.insert("input".into(), json!(input));
            let mut format = json!({"type": "video"});
            if let Some(aspect) = &ask.aspect {
                format["aspect_ratio"] = json!(aspect);
            }
            if let Some(seconds) = ask.seconds {
                format["duration"] = json!(format!("{seconds:.0}s"));
            }
            out.options.insert("response_format".into(), format);
        }
    }
    Ok(out)
}
