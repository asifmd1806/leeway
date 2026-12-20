//! Speech to text.

use super::*;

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

pub(super) fn model_or<'a>(u: &'a Use, default: &'a str) -> &'a str {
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
