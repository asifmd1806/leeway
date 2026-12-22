//! Media model lists, from Leeway's notes and the providers' own lists, and their voices.

use super::*;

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
/// * OpenAI (`GET /models`) gives names only, so the kind is read from the name.
/// * Gemini (`GET /models`): see [`gemini_list`].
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
        Protocol::OpenAi => {
            for m in e.get(&e.url("/models"))?["data"].as_array().into_iter().flatten() {
                if let Some(t) = m["id"].as_str().and_then(|id| tag(e.protocol, id)) {
                    out.push(t);
                }
            }
        }
        Protocol::Gemini => {
            out = gemini_list(&e.get(&e.url("/models?pageSize=1000"))?).into_iter().filter(|m| !m.is_chat()).collect();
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

/// Gemini's own list of models (`GET /models` on the Gemini API), each once, with its name, what it does and its
/// limits. Video comes from Gemini Omni and any model that makes video as a long-running job, from text or a
/// picture; pictures from Imagen and Gemini's image models. Models that only embed text or answer from sources are
/// left out.
pub fn gemini_list(v: &Value) -> Vec<ModelInfo> {
    let mut out: Vec<ModelInfo> = vec![];
    for m in v["models"].as_array().into_iter().flatten() {
        let Some(id) = m["name"].as_str().map(|n| n.trim_start_matches("models/")).filter(|n| !n.is_empty()) else {
            continue;
        };
        let methods: Vec<&str> =
            m["supportedGenerationMethods"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let video = methods.contains(&"predictLongRunning") || id.contains("gemini-omni");
        if !video && !methods.iter().any(|x| matches!(*x, "generateContent" | "predict")) {
            continue;
        }
        if out.iter().any(|x| x.id == id) {
            continue;
        }
        let mut info = if video {
            let mut i = ModelInfo::new(id);
            i.input = Some(vec!["text".into(), "image".into()]);
            i.output = Some("video".into());
            i
        } else {
            tag(Protocol::Gemini, id).unwrap_or_else(|| ModelInfo::new(id))
        };
        info.sources = vec!["api".into()];
        info.name = m["displayName"].as_str().map(str::trim).filter(|n| !n.is_empty() && *n != id).map(str::to_string);
        info.description = m["description"].as_str().map(str::trim).filter(|d| !d.is_empty()).map(str::to_string);
        info.context_window = m["inputTokenLimit"].as_u64().filter(|n| *n > 0);
        info.max_output_tokens = m["outputTokenLimit"].as_u64().filter(|n| *n > 0);
        info.reasoning = m["thinking"].as_bool();
        out.push(info);
    }
    out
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

pub(super) fn cant(u: &Use, kind: Kind) -> String {
    format!("{} ({}) doesn't do {} here", u.endpoint.name, u.endpoint.protocol.label(), kind.label().to_lowercase())
}
