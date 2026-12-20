//! Text to speech.

use super::*;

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
