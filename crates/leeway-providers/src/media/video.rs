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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Adapter {
    FalO3,
    FalV4,
    GeminiOmni,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    #[serde(deserialize_with = "deserialize_protocol")]
    protocol: Protocol,
    model: String,
    adapter: Adapter,
    source: String,
    /// Explicit null means the numeric limit has not been verified.
    #[serde(deserialize_with = "deserialize_limit")]
    max_references: Option<usize>,
    #[serde(deserialize_with = "deserialize_limit")]
    max_total_images: Option<usize>,
    max_seconds: u32,
    checked_on: String,
}

fn deserialize_protocol<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Protocol, D::Error> {
    let id = String::deserialize(d)?;
    Protocol::from_id(&id).ok_or_else(|| serde::de::Error::custom(format!("unknown protocol {id}")))
}

fn deserialize_limit<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<usize>, D::Error> {
    Option::<usize>::deserialize(d)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Registry {
    schema_version: u32,
    profiles: Vec<Profile>,
}

const BUNDLED: &str = include_str!("video-models.yaml");
const MAX_REGISTRY_BYTES: u64 = 256 * 1024;

impl Registry {
    fn parse(text: &str) -> Result<Self, String> {
        let registry: Self = serde_yaml_ng::from_str(text).map_err(|e| format!("invalid video registry YAML: {e}"))?;
        if registry.schema_version != 2 || registry.profiles.is_empty() {
            return Err("video registry needs schema_version 2 and at least one profile".into());
        }
        let mut seen = std::collections::HashSet::new();
        for p in &registry.profiles {
            let source_prefix = match (p.protocol, p.adapter) {
                (Protocol::Fal, Adapter::FalO3 | Adapter::FalV4) => "https://fal.ai/",
                (Protocol::Gemini, Adapter::GeminiOmni) => "https://ai.google.dev/",
                _ => return Err(format!("{} has an adapter incompatible with {}", p.model, p.protocol.id())),
            };
            if p.model.is_empty()
                || p.model != normalize_model(p.protocol, &p.model)
                || p.model.chars().any(|c| c.is_whitespace() || c.is_control())
                || !seen.insert((p.protocol.id(), p.model.as_str()))
            {
                return Err(format!("invalid or duplicate video model {}", p.model));
            }
            if !p.source.starts_with(source_prefix)
                || p.source.len() == source_prefix.len()
                || p.source.chars().any(char::is_whitespace)
                || p.checked_on.parse::<jiff::civil::Date>().map(|d| d.to_string()).ok().as_deref()
                    != Some(p.checked_on.as_str())
            {
                return Err(format!("{} requires an official source and valid ISO evidence date", p.model));
            }
            if p.max_seconds < 3
                || (p.adapter == Adapter::GeminiOmni && p.max_seconds < 10)
                || p.max_references == Some(0)
                || p.max_total_images.is_some_and(|n| n < 2)
                || p.max_total_images.zip(p.max_references).is_some_and(|(total, refs)| refs > total)
                || (p.adapter == Adapter::FalV4 && (p.max_references.is_none() || p.max_total_images.is_none()))
            {
                return Err(format!("{} has inconsistent video input limits", p.model));
            }
        }
        Ok(registry)
    }

    /// Local user-managed replacement is read once per lookup/request. A broken file is an explicit error,
    /// never an implicit downgrade to legacy or a partly accepted registry.
    pub(super) fn load() -> Result<Self, String> {
        Self::load_from(&leeway_core::config::home().join("video-models.yaml"))
    }

    fn load_from(path: &std::path::Path) -> Result<Self, String> {
        let bundled = Self::parse(BUNDLED)?;
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(bundled),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        use std::io::Read;
        let mut text = String::new();
        file.take(MAX_REGISTRY_BYTES + 1).read_to_string(&mut text).map_err(|e| format!("{}: {e}", path.display()))?;
        if text.len() as u64 > MAX_REGISTRY_BYTES {
            return Err(format!("{}: video registry exceeds 256 KiB", path.display()));
        }
        let registry = Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        // Keep existing adapter identities to preserve legacy single-image request encoding.
        for original in &bundled.profiles {
            if registry.profile(original.protocol, &original.model).map(|p| p.adapter) != Some(original.adapter) {
                return Err(format!("{}: keep the bundled model {} and its adapter", path.display(), original.model));
            }
        }
        Ok(registry)
    }

    fn profile(&self, protocol: Protocol, model: &str) -> Option<&Profile> {
        let model = normalize_model(protocol, model);
        self.profiles.iter().find(|p| p.protocol == protocol && p.model == model)
    }
}

fn normalize_model(protocol: Protocol, model: &str) -> &str {
    let model = model.trim().trim_matches('/');
    if protocol == Protocol::Gemini {
        model.trim_start_matches("models/")
    } else {
        model
    }
}

/// The known fal reference endpoints also accept a legacy single start image. Their duration encoding differs.
pub(super) fn fal_input_shape(registry: &Registry, model: &str) -> (&'static str, bool) {
    match registry.profile(Protocol::Fal, model).map(|p| p.adapter) {
        Some(Adapter::FalV4) => ("start_image_url", false),
        Some(Adapter::FalO3) => ("start_image_url", true),
        _ => ("image_url", true),
    }
}

fn profile_value(p: &Profile) -> Value {
    json!({
        "protocol": p.protocol.id(),
        "model": p.model,
        "source": p.source,
        "checked_on": p.checked_on,
        "schema_version": 2,
        "mapping_status": "implemented",
        "start_frame": "documented",
        "end_frame": "documented",
        "reference_images": "documented",
        "max_reference_images": p.max_references,
        "max_total_images": p.max_total_images,
        "frames_with_reference_images": match p.adapter {
            Adapter::FalO3 | Adapter::FalV4 => "documented",
            Adapter::GeminiOmni => "unknown"
        },
        "end_frame_without_start": match p.adapter {
            Adapter::FalO3 | Adapter::FalV4 => "documented",
            Adapter::GeminiOmni => "unsupported"
        },
        "reference_roles": "semantic_prompt_labels",
        "duration_seconds": {"min": 3, "max": p.max_seconds},
        "interpolation_max_seconds": match p.adapter { Adapter::GeminiOmni => 10, _ => p.max_seconds },
        "native_audio": "documented",
        "video_editing": match p.adapter { Adapter::FalO3 | Adapter::FalV4 => "unknown", Adapter::GeminiOmni => "documented" },
        "video_extension": match p.adapter { Adapter::FalO3 | Adapter::FalV4 => "unknown", Adapter::GeminiOmni => "documented" },
        "audio_reference": match p.adapter { Adapter::FalO3 | Adapter::FalV4 => "unknown", Adapter::GeminiOmni => "unsupported" },
        // These are API input profiles, not claims of visual continuity or performance.
        "camera_control": "unknown",
        "motion_graphics": "unknown",
        "expressions": "unknown",
        "transitions_quality": "unknown",
        "continuity_quality": "unknown",
        "live_adapter_test": "unknown",
        "constraints": match p.adapter {
            Adapter::FalV4 => vec!["The ten-image budget includes start/end anchors and appearance images. Typed requests exclude raw middle keyframes, video references, and elements until their combined budgets are verified."],
            Adapter::FalO3 => vec!["Typed appearance inputs are image-only; the standard endpoint does not document a numeric image-only maximum. The 4K endpoint documents seven appearance images/elements."],
            Adapter::GeminiOmni => vec!["Mixed keyframes and appearance references are unverified and rejected; a final-frame interpolation requires a first frame."],
        },
    })
}

/// The evidence-backed subset, to extend as each exact model's input schema is reviewed.
pub fn video_capabilities() -> Result<Vec<Value>, String> {
    Ok(Registry::load()?.profiles.iter().map(profile_value).collect())
}

/// Unknown does not mean unsupported by the vendor; it means Leeway has not verified the schema.
pub fn video_model_capabilities(protocol: Protocol, model: &str) -> Result<Value, String> {
    Ok(Registry::load()?.profile(protocol, model).map(profile_value).unwrap_or_else(|| {
        json!({
            "protocol": protocol.id(), "model": model,
            "source": null, "checked_on": null, "schema_version": 2, "mapping_status": "unknown",
            "start_frame": "unknown", "end_frame": "unknown",
            "reference_images": "unknown", "max_reference_images": null, "max_total_images": null,
            "frames_with_reference_images": "unknown", "end_frame_without_start": "unknown",
            "reference_roles": "unknown", "duration_seconds": null, "interpolation_max_seconds": null, "constraints": [],
            "native_audio": "unknown", "video_editing": "unknown", "video_extension": "unknown",
            "audio_reference": "unknown", "camera_control": "unknown", "motion_graphics": "unknown",
            "expressions": "unknown", "transitions_quality": "unknown",
            "continuity_quality": "unknown", "live_adapter_test": "unknown",
        })
    }))
}

fn reject_options(ask: &Ask, reserved: &[&str]) -> Result<(), String> {
    if let Some(key) = reserved.iter().find(|key| ask.options.contains_key(**key)) {
        return Err(format!(
            "structured video references conflict with options.{key}; supply it through the typed input"
        ));
    }
    Ok(())
}

/// Compile the entire role-aware input to the existing adapter's options. Never invent an image field
/// for an unknown model, and never silently drop a reference or downgrade a frame to a generic image.
pub(super) fn prepare(
    registry: &Registry,
    u: &Use,
    kind: Kind,
    ask: &Ask,
    refs: &VideoReferences,
) -> Result<Ask, String> {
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
    let p = registry.profile(u.endpoint.protocol, &u.model).ok_or_else(|| {
        format!(
            "typed video reference capabilities are unknown for {} ({}); inspect media_video_capabilities or choose a verified model",
            u.endpoint.name, u.model
        )
    })?;
    if p.max_references.is_some_and(|max| refs.reference_images.len() > max) {
        return Err(format!(
            "{} accepts at most {} unpositioned reference images",
            u.model,
            p.max_references.unwrap_or_default()
        ));
    }
    let total =
        refs.reference_images.len() + usize::from(refs.start_frame.is_some()) + usize::from(refs.end_frame.is_some());
    if let Some(max) = p.max_total_images {
        if total > max {
            return Err(format!(
                "{} accepts at most {max} total images including start/end frames; got {total}",
                u.model
            ));
        }
    }
    if let Some(seconds) = ask.seconds {
        let max =
            if p.adapter == Adapter::GeminiOmni && refs.end_frame.is_some() { 10.0 } else { f64::from(p.max_seconds) };
        if !seconds.is_finite() || seconds.fract() != 0.0 || !(3.0..=max).contains(&seconds) {
            return Err(format!("{} needs a whole-second duration from 3 to {max} for this request", u.model));
        }
    }
    let mut out = ask.clone();
    out.video_refs = None;
    match p.adapter {
        Adapter::FalO3 | Adapter::FalV4 => {
            // Native first/last fields; appearance references carry explicit @ImageN semantic labels.
            reject_options(
                ask,
                &[
                    "prompt",
                    "multi_prompt",
                    "image",
                    "image_url",
                    "start_image_url",
                    "end_image_url",
                    "image_urls",
                    "elements",
                    "duration",
                    "aspect_ratio",
                ],
            )?;
            if p.adapter == Adapter::FalV4 {
                // These additional reference forms would change the shared input budgets.
                reject_options(ask, &["middle_image_urls", "video_urls"])?;
                if let Some(aspect) = &ask.aspect {
                    if !["auto", "16:9", "9:16", "1:1", "4:3", "3:4", "21:9"].contains(&aspect.as_str()) {
                        return Err(format!("{} does not support aspect ratio {aspect}", u.model));
                    }
                }
            }
            if let Some(frame) = &refs.start_frame {
                out.options.insert("start_image_url".into(), json!(make::data_uri(frame)?));
            }
            if let Some(frame) = &refs.end_frame {
                out.options.insert("end_image_url".into(), json!(make::data_uri(frame)?));
            }
            if !refs.reference_images.is_empty() {
                let images =
                    refs.reference_images.iter().map(|r| make::data_uri(&r.path)).collect::<Result<Vec<_>, _>>()?;
                out.options.insert("image_urls".into(), json!(images));
                for (i, r) in refs.reference_images.iter().enumerate() {
                    out.prompt.push_str(&format!(
                        "\n@Image{} is a {} reference for {}. {}",
                        i + 1,
                        r.role.label(),
                        r.label,
                        r.description
                    ));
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
                    prompt
                        .push_str(&format!("\nImage {} is the {position} frame of the generated video.", input.len()));
                }
            }
            for r in &refs.reference_images {
                let (bytes, mime) = make::picture(&r.path)?;
                input.push(json!({"type": "image", "data": make::b64(&bytes), "mime_type": mime}));
                prompt.push_str(&format!(
                    "\nImage {} is a {} reference for {}. {}",
                    input.len(),
                    r.role.label(),
                    r.label,
                    r.description
                ));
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

#[cfg(test)]
mod registry_tests {
    use super::*;

    #[test]
    fn bundled_registry_preserves_exact_profiles_and_unknown_limits() {
        let r = Registry::parse(BUNDLED).unwrap();
        assert_eq!(r.profiles.len(), 4);
        let standard = r.profile(Protocol::Fal, "fal-ai/kling-video/o3/standard/reference-to-video").unwrap();
        assert_eq!(standard.max_references, None);
        assert_eq!(standard.max_total_images, None);
        let v4 = r.profile(Protocol::Fal, "/kling/v4/reference-to-video/").unwrap();
        assert_eq!(v4.max_references, Some(10));
        assert_eq!(v4.max_total_images, Some(10));
        assert_eq!(v4.max_seconds, 30);
        assert_eq!(fal_input_shape(&r, "kling/v4/reference-to-video"), ("start_image_url", false));
        assert!(r.profile(Protocol::Runway, &v4.model).is_none());
        assert!(r.profile(Protocol::Gemini, "models/gemini-omni-1.2-flash").is_some());
    }

    #[test]
    fn invalid_profiles_are_rejected_before_use() {
        let duplicate =
            BUNDLED.replace("kling/v4/reference-to-video\n", "fal-ai/kling-video/o3/4k/reference-to-video\n");
        for invalid in [
            duplicate,
            BUNDLED.replace("schema_version: 2", "schema_version: 3"),
            BUNDLED.replace("adapter: fal_v4", "adapter: unknown"),
            BUNDLED.replace("adapter: fal_v4", "adapter: gemini_omni"),
            BUNDLED.replace("max_total_images: 10", "max_total_images: 5"),
            BUNDLED.replace("max_total_images: 10", "max_total_images: null"),
            BUNDLED.replace("max_references: null", "unexpected_field: null"),
            BUNDLED.replace("2026-12-28", "2026-02-30"),
            BUNDLED.replace("https://fal.ai/", "https://example.invalid/"),
        ] {
            assert!(Registry::parse(&invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn local_registry_reloads_data_and_never_silently_accepts_invalid_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("video-models.yaml");
        assert_eq!(Registry::load_from(&path).unwrap().profiles.len(), 4);
        let edited = BUNDLED.replace("max_seconds: 30", "max_seconds: 28");
        std::fs::write(&path, &edited).unwrap();
        let old = Registry::load_from(&path).unwrap();
        assert_eq!(old.profile(Protocol::Fal, "kling/v4/reference-to-video").unwrap().max_seconds, 28);
        std::fs::write(&path, BUNDLED).unwrap();
        let new = Registry::load_from(&path).unwrap();
        assert_eq!(new.profile(Protocol::Fal, "kling/v4/reference-to-video").unwrap().max_seconds, 30);
        assert_eq!(old.profile(Protocol::Fal, "kling/v4/reference-to-video").unwrap().max_seconds, 28);
        let added = format!("{BUNDLED}\n  - protocol: fal\n    model: fixture/new-model\n    adapter: fal_o3\n    source: https://fal.ai/models/fixture/api\n    checked_on: \"2026-12-28\"\n    max_references: null\n    max_total_images: null\n    max_seconds: 10\n");
        std::fs::write(&path, added).unwrap();
        assert!(Registry::load_from(&path).unwrap().profile(Protocol::Fal, "fixture/new-model").is_some());
        std::fs::write(&path, "malformed: [").unwrap();
        assert!(Registry::load_from(&path).is_err());
        std::fs::write(&path, BUNDLED.replace("adapter: fal_v4", "adapter: fal_o3")).unwrap();
        assert!(Registry::load_from(&path).is_err());
    }
}
