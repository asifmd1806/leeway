//! The codecs and containers Studio reads and writes with. On the CPU, all of them are Cutlass's own Rust code. On
//! the GPU, the platform's own codecs (VideoToolbox on a Mac, Media Foundation on Windows) come first, where they
//! take a file, and Cutlass's after them for the rest; elsewhere the platform adds none.

use std::fs::File;
use std::path::Path;

use cutlass_codec::ContainerId;
use cutlass_container::{Demux, Input, OpenError, ProbeResult};
use cutlass_decode::DecodeFactory;
use cutlass_encode::EncodeFactory;
use cutlass_eval::ReaderFactory;
use cutlass_isobmff::IsoBmffFile;
use cutlass_still::{still_limits, StillDemux};

/// Every decoder and encoder: with `hardware`, the platform's first (see the top of this file).
pub fn register(hardware: bool) -> (DecodeFactory, EncodeFactory) {
    let mut d = DecodeFactory::new();
    let mut e = EncodeFactory::new();
    if hardware {
        // A factory asks its openers in the order they were registered; one that can't take a file passes it on.
        #[cfg(target_vendor = "apple")]
        {
            cutlass_platform_apple::register_decoders(&mut d);
            cutlass_platform_apple::register_encoders(&mut e);
        }
        #[cfg(target_os = "windows")]
        {
            cutlass_platform_windows::register_decoders(&mut d);
            cutlass_platform_windows::register_encoders(&mut e);
        }
    }
    cutlass_flac::register_decoders(&mut d);
    cutlass_flac::register_encoders(&mut e);
    cutlass_alac::register_decoders(&mut d);
    cutlass_alac::register_encoders(&mut e);
    cutlass_mp3::register_decoders(&mut d);
    cutlass_mp3::register_encoders(&mut e);
    cutlass_ac3::register_decoders(&mut d);
    cutlass_ac3::register_encoders(&mut e);
    cutlass_opus::register_decoders(&mut d);
    cutlass_opus::register_encoders(&mut e);
    cutlass_vorbis::register_decoders(&mut d);
    cutlass_vorbis::register_encoders(&mut e);
    cutlass_webp::register_decoders(&mut d);
    cutlass_webp::register_encoders(&mut e);
    cutlass_mjpeg::register_decoders(&mut d);
    cutlass_mjpeg::register_encoders(&mut e);
    cutlass_png::register_decoders(&mut d);
    cutlass_png::register_encoders(&mut e);
    cutlass_gif::register_decoders(&mut d);
    cutlass_jpeg::register_decoders(&mut d);
    cutlass_jpeg::register_encoders(&mut e);
    cutlass_aac::register_decoders(&mut d);
    cutlass_aac::register_encoders(&mut e);
    cutlass_av1::register_decoders(&mut d);
    cutlass_av1::register_encoders(&mut e);
    cutlass_pcm::register_decoders(&mut d);
    cutlass_pcm::register_encoders(&mut e);
    cutlass_h264::register_decoders(&mut d);
    cutlass_h264::register_encoders(&mut e);
    cutlass_prores::register_decoders(&mut d);
    cutlass_prores::register_encoders(&mut e);
    cutlass_vp8::register_engine_decoders(&mut d);
    cutlass_vp8::register_engine_encoders(&mut e);
    cutlass_vp9::register_engine_decoders(&mut d);
    cutlass_vp9::register_engine_encoders(&mut e);
    cutlass_hevc::register_decoders(&mut d);
    cutlass_hevc::register_encoders(&mut e);
    cutlass_mpeg2::register_decoders(&mut d);
    cutlass_mpeg2::register_encoders(&mut e);
    cutlass_mpeg4::register_engine_decoders(&mut d);
    cutlass_mpeg4::register_engine_encoders(&mut e);
    (d, e)
}

/// The readers media files are opened with: every container, decoding with `decoders`.
pub fn readers(decoders: DecodeFactory) -> ReaderFactory {
    let mut r = ReaderFactory::new();
    r.register_container(probe_isobmff, open_isobmff);
    r.register_container(cutlass_avi::probe, open_avi);
    r.register_container(cutlass_riff::probe, open_wav);
    r.register_container(cutlass_aiff::probe, open_aiff);
    r.register_container(cutlass_caf::probe, open_caf);
    r.register_container(cutlass_flac_container::probe, open_flac);
    r.register_container(cutlass_ogg::probe, open_ogg);
    r.register_container(cutlass_mpegts::probe, open_ts);
    r.register_container(cutlass_matroska::probe, open_matroska);
    r.register_container(cutlass_still::probe, open_still);
    r.register_container(cutlass_adts::probe, open_adts);
    r.register_container(probe_mp3, open_mp3);
    *r.decoders_mut() = decoders;
    r
}

fn probe_isobmff(header: &[u8]) -> ProbeResult {
    if header.len() < 8 {
        return ProbeResult::NeedBytes { have: header.len(), need: 8 };
    }
    if header.get(4..8) == Some(b"ftyp") {
        ProbeResult::Accept { family: ContainerId::Isobmff, examined: 8 }
    } else {
        ProbeResult::Refuse { examined: 8 }
    }
}

fn probe_mp3(header: &[u8]) -> ProbeResult {
    let accept = ProbeResult::Accept { family: ContainerId::Mp3, examined: header.len() };
    match cutlass_mp3_container::probe(header) {
        cutlass_mp3_container::Probe::Matched => accept,
        cutlass_mp3_container::Probe::NeedMore { .. } if header.starts_with(b"ID3") => accept,
        cutlass_mp3_container::Probe::NeedMore { minimum } => {
            ProbeResult::NeedBytes { have: header.len(), need: usize::try_from(minimum).unwrap_or(usize::MAX) }
        }
        cutlass_mp3_container::Probe::Reject => ProbeResult::Refuse { examined: header.len() },
    }
}

fn source(error: std::io::Error) -> OpenError {
    OpenError::Source { message: error.to_string() }
}

/// The file at `path` and its length.
fn file(path: &Path) -> Result<(File, u64), OpenError> {
    let f = File::open(path).map_err(source)?;
    let len = f.metadata().map_err(source)?.len();
    Ok((f, len))
}

fn open_adts(path: &Path) -> Result<Box<dyn Demux>, OpenError> {
    let (f, len) = file(path)?;
    Ok(Box::new(cutlass_adts::AdtsSeekFile::open(f, len)?))
}

fn open_mp3(path: &Path) -> Result<Box<dyn Demux>, OpenError> {
    let (mut f, len) = file(path)?;
    if cutlass_flac_container::starts_with_flac(&mut f, len) {
        return open_flac(path);
    }
    std::io::Seek::rewind(&mut f).map_err(source)?;
    let demux = cutlass_mp3_container::Mp3Demux::open(std::io::BufReader::new(f))
        .map_err(|error| OpenError::Source { message: error.to_string() })?;
    Ok(Box::new(demux))
}

fn open_isobmff(path: &Path) -> Result<Box<dyn Demux>, OpenError> {
    let (f, _) = file(path)?;
    Ok(Box::new(IsoBmffFile::open(f)?))
}

fn open_avi(path: &Path) -> Result<Box<dyn Demux>, OpenError> {
    let (f, len) = file(path)?;
    Ok(Box::new(cutlass_avi::AviDemux::open(f, len)?))
}

fn open_wav(path: &Path) -> Result<Box<dyn Demux>, OpenError> {
    let (f, len) = file(path)?;
    Ok(Box::new(cutlass_riff::WavDemux::open(f, len)?))
}

fn open_aiff(path: &Path) -> Result<Box<dyn Demux>, OpenError> {
    let (f, len) = file(path)?;
    Ok(Box::new(cutlass_aiff::AiffDemux::open(f, len)?))
}

fn open_caf(path: &Path) -> Result<Box<dyn Demux>, OpenError> {
    let (f, len) = file(path)?;
    Ok(Box::new(cutlass_caf::CafDemux::open(f, len)?))
}

fn open_flac(path: &Path) -> Result<Box<dyn Demux>, OpenError> {
    let (f, len) = file(path)?;
    Ok(Box::new(cutlass_flac_container::FlacDemux::open(std::io::BufReader::new(f), len)?))
}

fn open_ogg(path: &Path) -> Result<Box<dyn Demux>, OpenError> {
    let (f, len) = file(path)?;
    Ok(Box::new(cutlass_ogg::OggDemux::open(std::io::BufReader::new(f), len)?))
}

fn open_ts(path: &Path) -> Result<Box<dyn Demux>, OpenError> {
    let (f, len) = file(path)?;
    Ok(Box::new(cutlass_mpegts::TsDemux::open(std::io::BufReader::new(f), len)?))
}

fn open_matroska(path: &Path) -> Result<Box<dyn Demux>, OpenError> {
    let (f, len) = file(path)?;
    Ok(Box::new(cutlass_matroska::MatroskaDemux::open(f, len)?))
}

fn open_still(path: &Path) -> Result<Box<dyn Demux>, OpenError> {
    let (f, len) = file(path)?;
    Ok(Box::new(StillDemux::open(Input::random(f, len, still_limits()))?))
}
