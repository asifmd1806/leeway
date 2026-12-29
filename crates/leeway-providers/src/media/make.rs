//! Pictures, video and sound: starting a job, checking on it, and saving what it made.

use super::*;

/// What to make.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    pub prompt: String,
    /// The picture it starts from (image to image, image to video).
    pub image: Option<std::path::PathBuf>,
    /// Optional role-aware video inputs. Legacy single-image calls keep their original behavior.
    pub video_refs: Option<VideoReferences>,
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
    if kind.takes_image() && ask.image.is_none() && ask.video_refs.is_none() {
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
    // Resolve structured references before any provider request; reject unsupported input instead of dropping it.
    let registry = if ask.video_refs.is_some()
        || (u.endpoint.protocol == Protocol::Fal && matches!(kind, Kind::TextToVideo | Kind::ImageToVideo))
    {
        Some(video::Registry::load()?)
    } else {
        None
    };
    let prepared = if let Some(refs) = &ask.video_refs {
        Some(video::prepare(registry.as_ref().ok_or("missing video registry snapshot")?, u, kind, ask, refs)?)
    } else {
        None
    };
    let ask = prepared.as_ref().unwrap_or(ask);
    let started = match u.endpoint.protocol {
        Protocol::OpenAi => openai_make(u, kind, ask)?,
        Protocol::ElevenLabs => Started::Done(elevenlabs_sound(u, ask)?),
        Protocol::Gemini => gemini_make(u, kind, ask)?,
        Protocol::Fal => {
            let shape = registry.as_ref().map(|r| video::fal_input_shape(r, &u.model)).unwrap_or(("image_url", true));
            fal_make(u, ask, kind, shape)?
        }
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
pub(super) fn picture(path: &Path) -> Result<(Vec<u8>, &'static str), String> {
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

pub(super) fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub(super) fn data_uri(path: &Path) -> Result<String, String> {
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
pub(super) fn ext_in_url(url: &str) -> Option<String> {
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
pub(super) fn wait<T>(
    name: &str,
    cancel: &AtomicBool,
    mut check: impl FnMut() -> Result<Option<T>, String>,
) -> Result<T, String> {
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
        Kind::TextToVideo | Kind::ImageToVideo if !model.starts_with("veo") => gemini_omni(u, kind, model, ask),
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
            let job = e
                .post_json(
                    &format!("/models/{model}:predictLongRunning"),
                    &json!({"instances": [instance], "parameters": with_options(parameters, ask)}),
                    300,
                )
                .map_err(|x| {
                    if x.contains(" answered 404") {
                        format!("{x} Google has shut Veo down in the Gemini API; pick Gemini Omni Flash for video in Settings > Studio.")
                    } else {
                        x
                    }
                })?;
            let name = job["name"].as_str().ok_or_else(|| format!("{} answered no job", e.name))?.to_owned();
            Ok(Started::Job(Handle { look: e.url(&format!("/{name}")), id: name, ..Handle::default() }))
        }
        _ => Err(cant(u, kind)),
    }
}

/// Video from Gemini Omni (`POST /interactions`), which answers with the video itself once it is made.
fn gemini_omni(u: &Use, kind: Kind, model: &str, ask: &Ask) -> Result<Started, String> {
    let e = &u.endpoint;
    let mut body = Map::new();
    body.insert("model".into(), json!(model));
    match &ask.image {
        Some(p) => {
            let (bytes, mime) = picture(p)?;
            body.insert(
                "input".into(),
                json!([{"type": "image", "data": b64(&bytes), "mime_type": mime}, {"type": "text", "text": ask.prompt}]),
            );
            body.insert("generation_config".into(), json!({"video_config": {"task": "image_to_video"}}));
        }
        None => {
            body.insert("input".into(), json!(ask.prompt));
        }
    }
    let mut format = json!({"type": "video"});
    if let Some(a) = &ask.aspect {
        format["aspect_ratio"] = json!(a);
    }
    body.insert("response_format".into(), format);
    for flag in ["store", "background", "stream"] {
        body.insert(flag.into(), json!(false));
    }
    let answer = e.post_json("/interactions", &with_options(body, ask), 1800)?;
    let mut made = vec![];
    for step in answer["steps"].as_array().into_iter().flatten() {
        for c in step["content"].as_array().into_iter().flatten().filter(|c| c["type"] == "video") {
            if let Some(data) = c["data"].as_str() {
                made.push(decoded(kind, data, c["mime_type"].as_str())?);
            } else if let Some(uri) = c["uri"].as_str() {
                made.push(fetch(u, kind, uri, true)?);
            }
        }
    }
    if made.is_empty() {
        return Err(format!("{} made no video", e.name));
    }
    Ok(Started::Done(made))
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

fn fal_make(u: &Use, ask: &Ask, kind: Kind, shape: (&str, bool)) -> Result<Started, String> {
    let e = &u.endpoint;
    let model = u.model.trim().trim_matches('/');
    // fal's video models mostly take their length as text, such as "5", but the exact Kling 4.0
    // reference endpoint takes an integer. Known reference endpoints use native first-frame fields.
    let (image_field, duration_text) = shape;
    let input = with_options(
        common_inputs(ask, image_field, duration_text && matches!(kind, Kind::TextToVideo | Kind::ImageToVideo))?,
        ask,
    );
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
pub(super) fn runway_ratio(aspect: Option<&str>, image: bool) -> String {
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
