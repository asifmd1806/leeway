//! What the Media panel says about a file beyond its length and size: the codec of its picture and of its sound, and
//! its frame rate, read from the container and the first packets without decoding a picture.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use cutlass_codec::{CodecId, StreamCodec};

/// Packets of the picture stream read to find its frame rate.
const RATE_PACKETS: usize = 120;
/// Packets read in all before giving up on the picture stream (sound packets sit between them).
const MOST_PACKETS: usize = 2_000;

/// A file's codecs and frame rate. A part the file doesn't have, or that couldn't be read, is `None`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Details {
    /// The picture's codec, as people name it: `H.264`, `HEVC`, `ProRes` …
    pub video: Option<String>,
    /// The sound's codec: `AAC`, `PCM`, `Opus` …
    pub audio: Option<String>,
    /// Frames a second, at its usual value when it is within a hair of one (29.97, 23.976 …).
    pub fps: Option<f64>,
}

/// The codecs and frame rate of the media file at `path`, kept while the file is unchanged.
pub fn details(path: &Path) -> Details {
    /// A file's length and modified time, and its details as they were then.
    type Kept = HashMap<PathBuf, (u64, Option<SystemTime>, Details)>;
    static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
    let stamp = std::fs::metadata(path).ok().map(|m| (m.len(), m.modified().ok()));
    if let Some((len, modified)) = stamp {
        if let Some((_, _, d)) = KEPT
            .lock()
            .ok()
            .and_then(|k| k.as_ref()?.get(path).filter(|(l, m, _)| *l == len && *m == modified).cloned())
        {
            return d;
        }
    }
    let found = read(path).unwrap_or_default();
    if let (Some((len, modified)), Ok(mut kept)) = (stamp, KEPT.lock()) {
        let kept = kept.get_or_insert_with(HashMap::new);
        if kept.len() > 4_000 {
            kept.clear();
        }
        kept.insert(path.to_path_buf(), (len, modified, found.clone()));
    }
    found
}

fn read(path: &Path) -> Result<Details, String> {
    let mut demux = crate::codecs::demux(path)?;
    let streams = demux.streams().to_vec();
    let picture = streams.iter().find(|s| s.params().size().is_some());
    let sound = streams.iter().find(|s| s.params().sample_rate().is_some_and(|r| r > 0));
    let mut out = Details {
        video: picture.map(|s| name(s.params().codec())),
        audio: sound.map(|s| name(s.params().codec())),
        fps: None,
    };
    // A still has one picture and no rate.
    let still = picture.is_some_and(|s| {
        matches!(s.params().codec(), StreamCodec::Known(CodecId::Jpeg | CodecId::Png | CodecId::Webp | CodecId::Gif))
    });
    if let (Some(stream), false) = (picture, still) {
        let track = stream.id().get();
        let ticks = stream.timescale().ticks_per_second();
        let mut times = Vec::new();
        let mut read = 0;
        while times.len() < RATE_PACKETS && read < MOST_PACKETS {
            let Ok(Some(packet)) = demux.read_packet() else { break };
            read += 1;
            if packet.stream() == track {
                if let Some(t) = packet.timestamp().presentation_or_decode() {
                    times.push(t);
                }
            }
        }
        out.fps = rate(&mut times, ticks);
    }
    Ok(out)
}

/// The frame rate of pictures shown at `times` (in any order) on a clock of `ticks` a second: the most common step
/// between neighbours.
pub(crate) fn rate(times: &mut [i64], ticks: u32) -> Option<f64> {
    if ticks == 0 || times.len() < 3 {
        return None;
    }
    times.sort_unstable();
    let mut steps: Vec<i64> = times.windows(2).map(|w| w[1] - w[0]).filter(|d| *d > 0).collect();
    if steps.len() < 2 {
        return None;
    }
    steps.sort_unstable();
    let step = steps[steps.len() / 2];
    let fps = f64::from(ticks) / step as f64;
    if !fps.is_finite() || fps <= 0.0 || fps > 1_000.0 {
        return None;
    }
    const USUAL: [f64; 12] = [
        24_000.0 / 1_001.0,
        24.0,
        25.0,
        30_000.0 / 1_001.0,
        30.0,
        48.0,
        50.0,
        60_000.0 / 1_001.0,
        60.0,
        100.0,
        120_000.0 / 1_001.0,
        120.0,
    ];
    let nearest = USUAL.iter().copied().min_by(|a, b| (fps - a).abs().total_cmp(&(fps - b).abs())).unwrap_or(fps);
    Some(if (fps - nearest).abs() / nearest < 0.0004 { nearest } else { fps })
}

/// A codec as people name it.
fn name(codec: &StreamCodec) -> String {
    let id = match codec {
        StreamCodec::Known(id) => *id,
        StreamCodec::Unknown(u) => {
            let tag = String::from_utf8_lossy(u.tag()).trim().trim_matches('\0').to_owned();
            return if !tag.is_empty() && tag.chars().all(|c| c.is_ascii_graphic() || c == ' ') {
                tag
            } else {
                "Unknown".into()
            };
        }
    };
    match id {
        CodecId::H264 => "H.264",
        CodecId::Hevc => "HEVC",
        CodecId::Av1 => "AV1",
        CodecId::Vp8 => "VP8",
        CodecId::Vp9 => "VP9",
        CodecId::Mpeg4 => "MPEG-4",
        CodecId::Mpeg2 => "MPEG-2",
        CodecId::Mjpeg => "Motion JPEG",
        CodecId::RawVideo => "Uncompressed",
        CodecId::Prores => "ProRes",
        CodecId::Aac => "AAC",
        CodecId::Opus => "Opus",
        CodecId::Mp3 => "MP3",
        CodecId::Flac => "FLAC",
        CodecId::Pcm => "PCM",
        CodecId::Vorbis => "Vorbis",
        CodecId::Alac => "ALAC",
        CodecId::Ac3 => "AC-3",
        CodecId::Eac3 => "E-AC-3",
        CodecId::Jpeg => "JPEG",
        CodecId::Png => "PNG",
        CodecId::Webp => "WebP",
        CodecId::Gif => "GIF",
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rate_is_the_usual_step_snapped_to_its_usual_value() {
        let mut ntsc: Vec<i64> = (0..30).map(|i| i * 1_001).collect();
        assert_eq!(rate(&mut ntsc, 30_000), Some(30_000.0 / 1_001.0));
        // Shown out of order (B-frames), one dropped frame.
        let mut film: Vec<i64> = [0, 2, 1, 4, 3, 6, 5, 9, 8, 10].iter().map(|i| i * 512).collect();
        assert_eq!(rate(&mut film, 12_288), Some(24.0));
        let mut odd: Vec<i64> = (0..10).map(|i| i * 1_000).collect();
        assert_eq!(rate(&mut odd, 15_000), Some(15.0));
        assert_eq!(rate(&mut [0, 1], 30), None);
    }

    #[test]
    fn a_wave_file_has_pcm_sound_and_no_picture() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("tone.wav");
        std::fs::write(&wav, crate::panel::wav(&vec![0.1; 4_800], 48_000)).unwrap();
        assert_eq!(details(&wav), Details { video: None, audio: Some("PCM".into()), fps: None });
    }
}
