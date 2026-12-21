//! Speech to text and text to speech for Studio, through the provider the person picked, with its key (see
//! [`crate::media`]). Leeway runs no models itself: a model on the person's own computer is reached through the
//! server they run it in, added as a provider.

use std::path::Path;

pub use crate::media::{Use, Word, HEARING_RATE};

/// The words as Cutlass's tools write them: one a line, `<start_us> <end_us> <word>`.
pub fn words_text(words: &[Word]) -> String {
    words.iter().map(|w| format!("{} {} {}", w.start_us, w.end_us, w.text)).collect::<Vec<_>>().join("\n")
}

// ---- Hearing ----

/// The words spoken in the edit in `edit` from `from_us` for `length_us` microseconds (the edit's mix, as it plays),
/// heard by `hearing`, on the timeline clock.
pub fn hear_edit(
    edit: &Path,
    from_us: i64,
    length_us: i64,
    options: crate::Options,
    hearing: &Use,
    language: Option<&str>,
) -> Result<Vec<Word>, String> {
    let samples = match crate::panel_ask(edit, crate::Ask::Mix { from: from_us, length: length_us }, options)? {
        crate::Reply::Mix(samples) => samples,
        _ => return Err("the edit's sound didn't come back".into()),
    };
    hear(samples, from_us.max(0), hearing, language)
}

/// The words in `samples` (mono, at [`HEARING_RATE`]), which start at `from_us` on the timeline, heard by `hearing`,
/// in `language` (a code such as `fr`) or the language the model tells.
pub fn hear(samples: Vec<f32>, from_us: i64, hearing: &Use, language: Option<&str>) -> Result<Vec<Word>, String> {
    if samples.is_empty() {
        return Ok(Vec::new());
    }
    crate::media::transcribe(hearing, &samples, from_us, language)
}

// ---- Speaking ----

/// Say `text` with `speaking`, at `speed` (1 the voice's own), into the WAV file `out`. Answers its length in
/// microseconds.
pub fn say(text: &str, speed: f32, speaking: &Use, out: &Path) -> Result<i64, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("there are no words to say".into());
    }
    let samples = crate::media::speak(speaking, text, speed)?;
    let rate = crate::media::VOICE_RATE;
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("making {}: {e}", dir.display()))?;
    }
    std::fs::write(out, wav(&samples, rate)).map_err(|e| format!("writing {}: {e}", out.display()))?;
    Ok(samples.len() as i64 * 1_000_000 / i64::from(rate))
}

/// `samples` (one channel, `f32` at `rate`) as a 16-bit WAV file.
fn wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // one channel
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    /// A server that answers each request with the next of `replies` (content type, body) and hands back what it was
    /// sent: the request line, its headers and its body.
    fn serve(replies: Vec<(&'static str, Vec<u8>)>) -> (String, std::sync::mpsc::Receiver<(String, Vec<u8>)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for (kind, body) in replies {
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
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        (base, rx)
    }

    #[test]
    fn a_said_file_is_a_mono_wav() {
        let bytes = wav(&[0.0, 0.5, -0.5], 24_000);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 1);
        assert_eq!(bytes.len(), 44 + 6);
    }

    #[test]
    fn an_edit_s_mix_is_heard() {
        let dir = tempfile::tempdir().unwrap();
        let edit = crate::edit::create(dir.path(), "Talk").unwrap();
        let options = crate::Options { settings: dir.path().join("settings.json"), ..crate::Options::default() };
        let read = crate::call(&edit, "draft.query", "project", options.clone()).text;
        let revision: u64 =
            read.strip_prefix("revision=").and_then(|r| r.split_whitespace().next()).unwrap().parse().unwrap();
        let red = json!({"expected_revision": revision, "requests": [
            {"op": "add_color", "track_id": "tint", "segment_id": "red", "material_id": "red-colour", "start": 0, "duration": 2_000_000, "color": "#FF0000"}]});
        assert!(!crate::call(&edit, "draft.apply", &red.to_string(), options.clone()).is_error);
        let reply = json!({"results": {"channels": [{"alternatives": [{"words": [{"word": "quiet", "start": 0.25, "end": 0.5}]}]}]}});
        let (base, sent) = serve(vec![("application/json", reply.to_string().into_bytes())]);
        let words = hear_edit(
            &edit,
            1_000_000,
            1_000_000,
            options,
            &Use {
                endpoint: crate::media::Endpoint {
                    protocol: crate::media::Protocol::Deepgram,
                    name: "Deepgram".into(),
                    base,
                    key: "k".into(),
                    extra: vec![],
                },
                model: "nova-3".into(),
                voice: String::new(),
            },
            Some("en"),
        )
        .unwrap();
        assert_eq!(words, vec![Word { start_us: 1_250_000, end_us: 1_500_000, text: "quiet".into() }]);
        let (head, body) = sent.recv().unwrap();
        assert!(head.contains("language=en"), "{head}");
        // One second, mono, 16-bit at 16 kHz.
        assert_eq!(body.len(), 44 + 32_000);
    }
}
