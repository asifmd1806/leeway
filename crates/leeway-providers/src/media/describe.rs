//! Video to text.

use super::*;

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
pub(super) fn gemini_upload_url(base: &str) -> String {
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
